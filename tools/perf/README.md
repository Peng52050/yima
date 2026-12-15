# 本机性能对照

基线与改后需要使用同一份锁定基础词库、工具链、Cargo profile 和同一台机器。先保留每次编出的 Rust 示例；不要用 debug 逐键耗时与 release 比。示例只加载词库和合成短语，不读用户输入、不启用语言模型。

```sh
cargo build --locked --release -p yima-core --example typing_perf
python3 tools/perf/compare_typing.py /tmp/typing-before /tmp/typing-after /path/to/dict.ym
```

两版按交替次序分别运行 0、1 万、10 万条合成短语，每个进程先暖机再采样。报告逐键 P50/P95/P99/最大值、词库装载、短语安装时间、整个进程耗时。前十候选、格式解析错误数与样本数有任何差异时拒绝比较。样本包括短串、长句、命中短语、普通未命中输入，不是语料效果评测。这里的装载不清缓存，不叫冷启动测量。

设置页离屏基线：用 `cargo test --locked -p yima-settings --bin YimaConfig settings_index_perf_probe -- --ignored --nocapture` 对照 0、1,000、10,000 条短语，记录构建设置搜索索引的耗时；每版须同一 profile，第一次不计。分页相关单测还覆盖第二页修改、删除末页后回退、所有原始索引不变。离屏耗时不是正式 Windows 窗口延迟。

Windows 实机另按 [验收说明](../../docs/windows-native-acceptance.md) 分开记录冷启动、热键入、候选首屏、设置翻页和导入、快速切方案及内存峰值；使用相同词库、系统版本、宿主程序与磁盘条件。记录 SSD／移动盘的三轮冷启动、每轮至少 1,000 次真实键入的 P95/P99，以及是否影响原候选顺序。单纯交叉检查不计作原生运行。
