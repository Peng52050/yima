# Yima-Micro-24M 蒸馏与 Q8 `.ymm` 导出工具

本目录提供将 Qwen 系列教师模型蒸馏至 **Yima-Micro-24M**（`arch = "micro_qwen"`：`RoPE + GQA 6:2 + SwiGLU + RMSNorm`，约 24 MB Int8 Q8）的训练与导出脚本。

## 运行环境
- Python 3.10+
- `torch >= 2.2`（建议带 CUDA GPU 的机器上训练）
- 导出后的 `config.json` 与 `yima-micro-24m-q8.ymm` 可直接放入 `yima-models` 仓库发布或本地 `user/models/` 加载。

## 快速命令
```bash
# 1. 仅校验结构并导出 Q8 .ymm 骨架
python tools/distill/distill_yima_micro.py --export-only --out-dir out/yima-micro-24m

# 2. 在 GPU 上基于中文语料执行蒸馏训练并导出
python tools/distill/distill_yima_micro.py \
  --teacher Qwen/Qwen2.5-1.5B \
  --corpus /path/to/zh_corpus.txt \
  --steps 20000 \
  --out-dir out/yima-micro-24m
```
