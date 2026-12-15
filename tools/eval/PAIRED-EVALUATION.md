# 留出集验收入口（M04.4、M04.5、A08）

这里只读取已冻结的数据和已经实际跑出的对照结果，不替代采集授权、去标识复核、真实引擎回放或 Windows 延迟测量。CI 仅运行临时合成用例，不读取语料、日志、模型密钥或 GitHub/Drive 数据；合成样本绝不返回正式验收通过。

## 模型 A/B/C/D

准备一个**仓库之外**的受限本地目录，不上传原始输入、明细或授权凭证。由数据维护者在采集前获得可复核授权并独立去标识，把用户 ID、设备、真实时间和路径换成不透明分组 ID 与最小必要的日期粒度。独立维护者复核来源、授权范围、模型训练数据未碰留出集，以及下面的合成案例没有被混入；脚本校验声明与文件一致性，不验证人是否真正已授权。

- `manifest.json`：`version: 1`；`kind: "authorized"`（流程测试只能用 `"synthetic"`）；`review` 含不透明的 `approval` 引用、`deidentified: true`、`independent_holdout: true`，以及将每个来源 ID 映射到独立授权凭证引用的 `sources`。不要放姓名、密钥或证件。 `files` 是以下文件**原字节**的 SHA-256 映射。
- `cases.jsonl`：每行 `id,source,session,split,day,scheme,input,context,target,fingerprint,keys,ambiguous,protection`。三个真实切分用 `train,dev,holdout`，规则集用 `rules`；训练、调参和留出必须依序跨完整日期区间，且不能共用来源和会话。将相同来源（用户或文档等）的所有输入绑定同一个不透明来源分组。方案枚举是 `full_pinyin,shuangpin,wubi,ding,mixed`。 `input` 稳定序列化完整按键轨迹，`context` 必须显式给出（可以为空），`keys` 只记实际物理按键总数；`fingerprint` 为 SHA-256，冻结时用约定的规范化输入、上下文、目标、方案与引擎应看到的元数据组成，同一规则用于所有回放。 `ambiguous` 在比较前标注，不由 C/D 结果决定。 `protection` 普通项为 `null`，受保护项用 `pinned,explicit_selection,private,frozen_page,short_code,unique,rule_behavior` 之一，并提供独立标注的 `expected_state` SHA-256。该摘要覆盖候选身份/位置、上屏文本、消费的物理键及剩余缓冲等**该规则保护的状态投影**；不得用某个模型实际结果生成黄金值，或把允许变化的候选也算作受保护。
- 正式留出集至少 10,000 条不同输入，五类各 ≥1,000 条；单独的规则集每类 ≥100 条且覆盖置顶、显式选词、私密和冻结页。脚本拒绝大小写/兼容 Unicode 等规范化后相同的完整样本跨分割，也拒绝正式集合内部所列同方案重复样本。语义近似、相同文档切片及授权范围仍需人工复核。
- `A.jsonl`–`D.jsonl` 每个包含全部且仅含留出+规则 ID，对缺行、重复、未知 ID、摘要不一致一律拒绝。A=词库+章句；B=知意原档案；C=同一知意模型加单独调参后冻结的档案；D=冻结 C 并只加按需扩窗。
- `A.setup.json`–`D.setup.json` 是必需文件（仅在 `manifest.json` 填写四个摘要不会通过）。每份记录 `arm`、对应的 `cases_sha256` 和 `result_sha256`、`shared`、`neural_model_sha256`、`profile_sha256`、`expansion`。将每份清单原字节摘要按 A/B/C/D 存入 `manifest.json` 的 `setup_sha256`。`shared` 固定五个 SHA-256：`engine`（实际构建）、`dictionary`（有效词库清单）、`trigram`（章句）、`base_config`（不包含实验开关的基础配置）、`replay_protocol`（同一回放程序、上下文、重置与计时口径，断开云端与个人学习）。A 的两个神经模型字段填 `null`；B/C/D 的模型摘要相同；C/D 的档案摘要相同但区别于 B；只有 D 的 `expansion` 是 `true`。工具会重新计算清单摘要，并拒绝用不同输入或结果清单混配；但这些字段仍是声明，不证明底层模型或配置文件真被回放程序使用。审阅者还要在本地核对实际产物与回放记录。
- 每个结果行含 `id,fingerprint,before,visible,final,tasks,status`：三份有序候选列表分别是重排前、实际首屏、实际提交时（不是事后出现）；`tasks` 是此轨迹发出的真实后台任务数。只接收实际完整回放 `status: "ok"`；保护样本必须有实际 `state` 摘要。引擎查询/超时错误不能伪装为空候选或零任务；先按冻结实验约定处理并记录再导入。可用现有 CLI 的明细协助桥接，但其句子明细与实验系数模拟不能直接冒充这些逐键轨迹和四次实跑。

```sh
python3 tools/eval/freeze_replay.py /private/replay-evidence /private/frozen-bundle
python3 tools/eval/paired_quality.py /private/frozen-bundle --require-quality
python3 -m unittest discover -s tools/eval -p 'test_*.py'
```

`freeze_replay.py` 把实际回放产物校验成评测可读的目录，不运行引擎，也不生成回执或替结果补字段。`replay-evidence` 下放 `case-manifest.json`（`version,kind,review,cases_sha256`，其中摘要是回放前冻结的 `cases.jsonl` 的原始字节）、原始 `cases.jsonl`、四份 `*.jsonl` 结果和四份回放程序输出的 `*.setup.json`。在 `artifacts/` 下用固定文件名保存 `engine, dictionary, trigram, base_config, replay_protocol, neural_model, original_profile, calibrated_profile`；二进制使用实物，多个文件则使用下游可复核、含各实际文件摘要的清单。工具按本地原始字节重新核对回执，复用评测入口的样本、配对和保护规则检查，不复制大模型或许可凭证，不覆盖已有交付目录。失败时不发布部分目录。请把输入及输出留在私有本地目录；成功仅表示证据文件自洽，不代表用了真实引擎、达到收益目标或可以上线。

退出 1 表示输入被拒绝，退出 2 表示已输出报告但没有达到正式 C 对 B 的质量门槛。报告分别列出 A→B、B→C、C→D，首选、重排前与最终 Recall@10、首屏、MRR@10、改对与改错、每百键后台任务数。歧义集首选净增 ≥1 个百分点、按会话整体配对 bootstrap 的 95% 区间下限 >0、总体 MRR@10 不下降、各主要方案首选下降 ≤0.2 个百分点、改错率（分母是原本首选正确的样本）≤0.5%、受保护项错误 0；缺少可比样本不视为通过。D 相对 C 单独报保护与非退化，不因 C 通过就自动通过。没有 Windows 真机延迟实测与独立复核，本工具永不出具生产就绪结论。

## 辅码 A08

见 [辅码复评](AUX-TAIL.md)。`paired_aux.py` 的输入是另外一个冻结目录，不能拿以词频筛出的旧抽查当独立留出集。
