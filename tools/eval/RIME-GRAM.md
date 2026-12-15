# 万象/Rime .gram 完整键对拍（M02）

这是离线诊断。即使完整键全部通过，也**不等同于上下文得分**通过，不改变模型可用状态，不写入模型或用户配置。

1. 从同一模型的固定上游实现提取已知完整键、缺词或边界键的结果，保留许可与来源。参考实现固定为 lotem/librime-octagram 的 57d18b9f58e5284bd891d559f6bdd16cf60341e9。请勿用 Yima 自身输出来生成参考。
2. 把结果保存为 UTF-8 TSV。第一行为 '# librime-octagram 57d18b9f58e5284bd891d559f6bdd16cf60341e9'，第二行为 '# model_sha256 <同一 .gram 的 64 位小写 SHA-256>'。后续每行是原始 Unicode 键、一个 Tab、十进制原始整数或表示缺失的 '-'。同一个键不可重复。正式对拍至少有 100 个完整键命中、100 个缺词或边界键；覆盖标点、ASCII、扩展汉字及低字节为零的汉字。仅有少量抽样可加 '--diagnostic'，结果不会标为正式覆盖。
3. 编译实际 Yima 检查器，然后运行：

    cargo build --locked -p yima-lm --example inspect_rime_gram
    python3 tools/eval/check_rime_gram.py --inspector target/debug/examples/inspect_rime_gram --model <model.gram> --reference <trusted-exact.tsv>

Windows 的检查器路径加上 .exe。在设置构建输出目录时，相应调整路径。退出 0 表示全部完整键相同，1 表示对拍不符，2 表示输入或检查过程有误。JSON 只列原始结果的差异行号，不复制键或模型内容。行号从第一条 TSV 数据开始计数，两个表头不计入。

另行在同一参考版本对拍前缀长度、上下文搭配原始分和候选排序，核实打分替换不会破坏稳定模型，并在 Windows 实机验收。此前继续使用原有运行时回退。

## 上下文 Rust 诊断（仍不启用模型）

    cargo build --locked -p yima-lm --example inspect_rime_context
    target/debug/examples/inspect_rime_context --diagnostic <model.gram> < synthetic-context.tsv

每行输入 `0/1（是否考察句尾）	上下文	候选`；每行输出分数与按上下文后缀分隔的前缀命中记录（Rime 编码长度:原始分）。输入限 10,000 行、每行 4,096 字节。该探针按固定上游诊断配置，仅复用现有 trie 只读查询，不挂到引擎，也不读取隐私记录。

同一万象模型的 390 个手写诊断用例和 50 组候选排序与固定上游 C++ 一致；其中 141 个用例有前缀命中、38 组候选有真实分差。重复输入结果一致。仍须独立留出语料证明实际收益和耗时，再决定是否改正式评分；原有回退不变。
