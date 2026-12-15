# MicroQwen 实验夹具

此目录现在只生成小型可重复的 PyTorch 骨架夹具，不提供可安装的模型。旧脚本用字节和学生交叉熵，没有调用教师网络；旧的逐张量 `.ymm` 流也不是运行时的 `CONF / VOCB / SAFT` 容器。不要把旧导出文件放进随包模型或签名索引。

```sh
python3 tools/distill/distill_yima_micro.py --fixture-only --out-dir /tmp/yima-micro-fixture
```

需要 PyTorch，CPU 即可。脚本拒绝已有输出目录，生成测试专用的 Q8 数据、配置、固定输入及浮点参考输出。不使用语料或网络。真实模型开放前，需要共享同一分词和容器、核对 Rust 与 Python 在同一检查点上的张量形状和推理输出、最后用独立语料与真机验证。模型开关默认关闭；旧的 `yima-micro` 配置保留读取，Windows 使用既有的通变回退（有已安装模型时）或继续离线输入。
