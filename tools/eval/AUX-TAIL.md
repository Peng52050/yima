# 末字辅码复评（A08）

使用仓库的 `data/generated/dict.qj` 与 `data/generated/codes/stroke.qj`：

```sh
YIMA_AUX_EVAL_DATA="$PWD/data/generated" YIMA_AUX_EVAL_GROUPS=25 \
  cargo test --locked -p yima-platform --test aux_tail real_table_recall_comparison -- --ignored --nocapture
```

按键串汇总至少两个有末字码的目标，单字、双字、三字以上分别取词频和较高的 25 组；每组取前 10 个不同目标。
默认引擎语言模型，不加载外部 N-gram；无上下文学习或神经重排。全拼与小鹤独立分组。
前九候选为首页；净省键只统计筛选前后均找到的项目，每翻一页一键。对每个目标都补一个末字码；
全拼另计一次 `;`，小鹤不计。已经在首页时继续补码也计成本，因此净省键可为负。
不能将这种等权、高频重码目标样本当作真实使用分布，也不是历史大样本的同条件复现。

| 模式 | 词长 | 目标 | 首选 | 首页 | 漏召回 | 净省键 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 全拼 | 1 | 244 | 25 → 110 | 219 → 244 | 0 → 0 | -462 |
| 全拼 | 2 | 122 | 25 → 61 | 100 → 122 | 0 → 0 | -215 |
| 全拼 | 3+ | 52 | 25 → 36 | 52 → 52 | 0 → 0 | -104 |
| 小鹤 | 1 | 244 | 25 → 99 | 216 → 228 | 0 → 0 | -251 |
| 小鹤 | 2 | 122 | 25 → 53 | 100 → 108 | 0 → 0 | -121 |
| 小鹤 | 3+ | 52 | 25 → 36 | 52 → 52 | 0 → 0 | -52 |

本次 25 组抽查未复现历史小鹤双字的 8 个漏召回；不能据此判定已消除。可增大 `YIMA_AUX_EVAL_GROUPS` 并使用历史同版词库、模型与逐词样本继续定位。

## 独立逐键对照入口

`python3 tools/eval/paired_aux.py /private/frozen-aux-bundle` 接收单独的本机受限目录。沿用 [冻结清单、人工授权及保护约定](PAIRED-EVALUATION.md) 的 `version/kind/review/files/setup_sha256` 声明，`setup_sha256` 为 `before/after` 两臂的清单摘要：锁定同一版本的引擎、词库、末字码表、模型、布局、候选页大小与设置，唯一实验差别是末字补一笔。不要把上面的内置抽查、诊断样本或个人日志当成独立数据。

- `cases.jsonl` 每行 `id,source,fingerprint,mode,target,input,context,base_keys,guide_keys,aux_keys,page_size,historical`；`mode` 为 `full_pinyin` 或 `xiaohe`，目标为没有标点或空格的汉字词。全拼单计 1 个引导键，小鹤直接模式计 0，两者均计 1 笔。目标与基础输入、上下文及 UI 设置保持一致。
- `before.jsonl` 与 `after.jsonl` 每行 `id,fingerprint,candidates,first_page,selection_keys,status`，只接收实际完整回放 `status: "ok"`。候选列表是冻结窗口，首页是实际可见词（允许嵌入预编辑影响行数）；能够选到目标就记录翻页、导航和上屏的实测物理键次数，否则记录 `null`。脚本分方案、分 1/2/3+ 字计算首选、首页、新增漏召回、找回及两侧均可找到样本的净省键；不以假定分页成本填补漏召回。
- 历史八例仅在拿到确切小鹤双字词、原按键/末字笔画、词库/码表/模型与配置版本后标记 `historical: true`，并各给唯一 `history_ref` 对照历史记录。没有这些证据会报告缺少多少条历史重放输入；找不到当年八例的原因或本轮未重现均不等于问题已消除。
