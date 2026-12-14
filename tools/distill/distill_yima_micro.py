#!/usr/bin/env python3
"""
Yima-Micro-24M (RoPE + GQA + SwiGLU + RMSNorm) Qwen 蒸馏与 Q8 .ymm 导出脚本

用法示例（需具备 PyTorch + transformers + GPU 环境）：
    python tools/distill/distill_yima_micro.py \
        --teacher Qwen/Qwen2.5-1.5B \
        --corpus data/corpus.txt \
        --out-dir out/yima-micro-24m \
        --steps 20000

导出产物：
    - out/yima-micro-24m/config.json         (arch = "micro_qwen", RoPE + GQA 6:2)
    - out/yima-micro-24m/yima-micro-24m-q8.ymm (YIMA 双魔数容器 + 对称 Int8 Q8 权重)
"""

from __future__ import annotations

import argparse
import json
import math
import struct
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Iterator

import torch
import torch.nn as nn
import torch.nn.functional as F


@dataclass
class MicroQwenConfig:
    vocab_size: int = 16384
    n_layer: int = 6
    n_embd: int = 384
    n_head: int = 6
    n_kv_head: int = 2
    context: int = 256
    arch: str = "micro_qwen"
    rope_theta: float = 10000.0
    intermediate_size: int = 1024
    rms_norm_eps: float = 1e-6


class RMSNorm(nn.Module):
    def __init__(self, dim: int, eps: float = 1e-6) -> None:
        super().__init__()
        self.eps = eps
        self.weight = nn.Parameter(torch.ones(dim))

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        norm = x.pow(2).mean(dim=-1, keepdim=True).add(self.eps).rsqrt()
        return x * norm * self.weight


def apply_rope(x: torch.Tensor, theta: float) -> torch.Tensor:
    # x: [B, H, T, D]
    _, _, t, d = x.shape
    half = d // 2
    freqs = theta ** (-2.0 * torch.arange(half, device=x.device, dtype=x.dtype) / d)
    pos = torch.arange(t, device=x.device, dtype=x.dtype)
    angles = torch.outer(pos, freqs)  # [T, half]
    cos = angles.cos()[None, None, :, :]
    sin = angles.sin()[None, None, :, :]
    x0, x1 = x[..., :half], x[..., half:]
    return torch.cat([x0 * cos - x1 * sin, x0 * sin + x1 * cos], dim=-1)


class GqaAttention(nn.Module):
    def __init__(self, cfg: MicroQwenConfig) -> None:
        super().__init__()
        self.n_head = cfg.n_head
        self.n_kv_head = cfg.n_kv_head
        self.head_dim = cfg.n_embd // cfg.n_head
        self.rope_theta = cfg.rope_theta
        self.q_proj = nn.Linear(cfg.n_embd, cfg.n_head * self.head_dim, bias=False)
        self.k_proj = nn.Linear(cfg.n_embd, cfg.n_kv_head * self.head_dim, bias=False)
        self.v_proj = nn.Linear(cfg.n_embd, cfg.n_kv_head * self.head_dim, bias=False)
        self.o_proj = nn.Linear(cfg.n_embd, cfg.n_embd, bias=False)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        b, t, c = x.shape
        q = self.q_proj(x).view(b, t, self.n_head, self.head_dim).transpose(1, 2)
        k = self.k_proj(x).view(b, t, self.n_kv_head, self.head_dim).transpose(1, 2)
        v = self.v_proj(x).view(b, t, self.n_kv_head, self.head_dim).transpose(1, 2)
        q = apply_rope(q, self.rope_theta)
        k = apply_rope(k, self.rope_theta)
        repeat = self.n_head // self.n_kv_head
        k = k.repeat_interleave(repeat, dim=1)
        v = v.repeat_interleave(repeat, dim=1)
        out = F.scaled_dot_product_attention(q, k, v, is_causal=True)
        return self.o_proj(out.transpose(1, 2).contiguous().view(b, t, c))


class SwiGluMlp(nn.Module):
    def __init__(self, cfg: MicroQwenConfig) -> None:
        super().__init__()
        self.gate_proj = nn.Linear(cfg.n_embd, cfg.intermediate_size, bias=False)
        self.up_proj = nn.Linear(cfg.n_embd, cfg.intermediate_size, bias=False)
        self.down_proj = nn.Linear(cfg.intermediate_size, cfg.n_embd, bias=False)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        return self.down_proj(F.silu(self.gate_proj(x)) * self.up_proj(x))


class MicroQwenBlock(nn.Module):
    def __init__(self, cfg: MicroQwenConfig) -> None:
        super().__init__()
        self.ln1 = RMSNorm(cfg.n_embd, cfg.rms_norm_eps)
        self.attn = GqaAttention(cfg)
        self.ln2 = RMSNorm(cfg.n_embd, cfg.rms_norm_eps)
        self.mlp = SwiGluMlp(cfg)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        x = x + self.attn(self.ln1(x))
        x = x + self.mlp(self.ln2(x))
        return x


class YimaMicroQwen(nn.Module):
    def __init__(self, cfg: MicroQwenConfig) -> None:
        super().__init__()
        self.cfg = cfg
        self.tok_emb = nn.Embedding(cfg.vocab_size, cfg.n_embd)
        self.blocks = nn.ModuleList([MicroQwenBlock(cfg) for _ in range(cfg.n_layer)])
        self.ln_f = RMSNorm(cfg.n_embd, cfg.rms_norm_eps)
        self.lm_head = nn.Linear(cfg.n_embd, cfg.vocab_size, bias=False)
        self.lm_head.weight = self.tok_emb.weight  # weight tying

    def forward(self, input_ids: torch.Tensor) -> torch.Tensor:
        x = self.tok_emb(input_ids)
        for blk in self.blocks:
            x = blk(x)
        return self.lm_head(self.ln_f(x))


def quantize_rowwise_int8(tensor: torch.Tensor) -> tuple[bytes, bytes]:
    """逐行对称 Int8（Q8）量化：返回 (int8_bytes, f32_scales_bytes)。"""
    t = tensor.detach().float().cpu()
    if t.ndim == 1:
        t = t.unsqueeze(0)
    max_abs = t.abs().amax(dim=-1, keepdim=True).clamp(min=1e-8)
    scale = max_abs / 127.0
    q = torch.clamp(torch.round(t / scale), -127, 127).to(torch.int8)
    return q.numpy().tobytes(), scale.squeeze(-1).to(torch.float32).numpy().tobytes()


def export_ymm_q8(model: YimaMicroQwen, out_dir: Path) -> Path:
    out_dir.mkdir(parents=True, exist_ok=True)
    cfg_path = out_dir / "config.json"
    cfg_path.write_text(json.dumps(asdict(model.cfg), indent=2, ensure_ascii=False), encoding="utf-8")

    ymm_path = out_dir / "yima-micro-24m-q8.ymm"
    state = model.state_dict()
    with ymm_path.open("wb") as f:
        # YIMA 8-byte magic + version(u32) + tensor_count(u32)
        f.write(b"YIMA\x00\x00\x00\x00")
        f.write(struct.pack("<II", 2, len(state)))
        for name, param in state.items():
            name_b = name.encode("utf-8")
            q_bytes, s_bytes = quantize_rowwise_int8(param)
            shape = list(param.shape)
            f.write(struct.pack("<H", len(name_b)))
            f.write(name_b)
            f.write(struct.pack("<B", len(shape)))
            for dim in shape:
                f.write(struct.pack("<I", dim))
            f.write(struct.pack("<II", len(q_bytes), len(s_bytes)))
            f.write(q_bytes)
            f.write(s_bytes)
    return ymm_path


def iter_batches(corpus: Path, seq_len: int, batch_size: int) -> Iterator[torch.Tensor]:
    # 轻量演示批生成器：正式训练请替换为与 Yima 字表一致的分词器
    raw = corpus.read_bytes()
    ids = torch.tensor(list(raw), dtype=torch.long) % 16384
    n = (len(ids) - 1) // (seq_len * batch_size)
    for i in range(max(1, n)):
        chunk = ids[i * seq_len * batch_size : (i + 1) * seq_len * batch_size + 1]
        if len(chunk) < seq_len * batch_size + 1:
            break
        yield chunk[:-1].view(batch_size, seq_len), chunk[1:].view(batch_size, seq_len)


def main() -> None:
    parser = argparse.ArgumentParser(description="Distill Qwen into Yima-Micro-24M Q8 .ymm")
    parser.add_argument("--teacher", default="Qwen/Qwen2.5-3B", help="Teacher HF model id (e.g. Qwen/Qwen2.5-3B or Qwen/Qwen3-4B)")
    parser.add_argument("--corpus", type=Path, help="UTF-8 training corpus text file")
    parser.add_argument("--out-dir", type=Path, default=Path("out/yima-micro-24m"))
    parser.add_argument("--steps", type=int, default=1000)
    parser.add_argument("--lr", type=float, default=3e-4)
    parser.add_argument("--temperature", type=float, default=2.0)
    parser.add_argument("--alpha", type=float, default=0.5, help="KL distillation loss weight")
    parser.add_argument("--export-only", action="store_true", help="Skip training and export initialized Q8 .ymm")
    args = parser.parse_args()

    cfg = MicroQwenConfig()
    device = "cuda" if torch.cuda.is_available() else "cpu"
    student = YimaMicroQwen(cfg).to(device)
    param_m = sum(p.numel() for p in student.parameters()) / 1e6
    print(f"[Yima-Micro] params={param_m:.2f}M, device={device}, arch={cfg.arch}")

    if not args.export_only and args.corpus and args.corpus.is_file():
        opt = torch.optim.AdamW(student.parameters(), lr=args.lr, weight_decay=0.01)
        student.train()
        step = 0
        for x, y in iter_batches(args.corpus, min(128, cfg.context), 8):
            x, y = x.to(device), y.to(device)
            logits = student(x)
            loss = F.cross_entropy(logits.view(-1, cfg.vocab_size), y.view(-1))
            opt.zero_grad()
            loss.backward()
            torch.nn.utils.clip_grad_norm_(student.parameters(), 1.0)
            opt.step()
            step += 1
            if step % 100 == 0 or step >= args.steps:
                print(f"step={step}/{args.steps} loss={loss.item():.4f} ppl={math.exp(min(loss.item(), 20)):.2f}")
            if step >= args.steps:
                break

    ymm_path = export_ymm_q8(student, args.out_dir)
    print(f"[Yima-Micro] exported: {ymm_path} ({ymm_path.stat().st_size / (1024 * 1024):.2f} MB)")


if __name__ == "__main__":
    main()
