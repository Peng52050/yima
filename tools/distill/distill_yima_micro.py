#!/usr/bin/env python3
"""MicroQwen 架构实验。只能产生测试夹具，不导出正式模型。"""

from __future__ import annotations

import argparse
import json
import struct
from dataclasses import asdict, dataclass
from pathlib import Path

def parse_args():
    parser = argparse.ArgumentParser(description="Create an untrained MicroQwen test fixture")
    parser.add_argument("--fixture-only", action="store_true",
                        help="Explicitly opt in to a seeded, non-installable fixture")
    parser.add_argument("--out-dir", type=Path, required=True, help="A new fixture directory")
    args = parser.parse_args()
    if not args.fixture_only:
        parser.error("production export and teacher distillation are not implemented")
    if args.out_dir.exists():
        parser.error("fixture directory already exists")
    return args


# 在导入 PyTorch 之前拒绝旧的“正式蒸馏”或无意运行。
_ARGS = parse_args() if __name__ == "__main__" else None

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


def export_fixture_q8(model: YimaMicroQwen, out_dir: Path) -> Path:
    out_dir.mkdir(parents=True, exist_ok=False)
    cfg_path = out_dir / "fixture-config.json"
    cfg_path.write_text(json.dumps(asdict(model.cfg), indent=2, ensure_ascii=False), encoding="utf-8")

    ymm_path = out_dir / "micro-q8.fixture"
    state = model.state_dict()
    with ymm_path.open("wb") as f:
        # 测试专用标识，不能被生产容器读取。
        f.write(b"YIMATEST")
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


def main() -> None:
    args = _ARGS if _ARGS is not None else parse_args()
    torch.manual_seed(0)
    cfg = MicroQwenConfig(vocab_size=32, n_layer=1, n_embd=24, n_head=3,
                          n_kv_head=1, context=16, intermediate_size=32)
    student = YimaMicroQwen(cfg).eval()
    with torch.no_grad():
        ids = torch.tensor([[1, 2, 3]])
        output = student(ids).tolist()
    path = export_fixture_q8(student, args.out_dir)
    (args.out_dir / "fixture-vector.json").write_text(
        json.dumps({"input": ids.tolist(), "logits": output}, allow_nan=False), encoding="utf-8")
    print(f"Untrained test fixture, not an installable or distilled model: {path}")


if __name__ == "__main__":
    main()
