# 随包资源扩展名迁移预检（不发布）

当前生产锁、下载缓存、安装目录和发布工作流仍按原样保留。本预检不写入它们，不修改版本号，不删除旧资源，不会签名、安装或上传。它只从本地缓存中按锁文件的 SHA-256 重读目标平台的全部资源，把候选写到仓库以外一个**尚不存在**的目录。仅用于持久化审核和后续打包接入。

预先在可信构建环境准备正常的发布缓存。若缓存位于另一份已验证的检出中，两个命令均加 `--cache /path/to/target/release-data`；只读缓存，不复制也不改写。随后可离线运行：

    python3 tools/release/stage-asset-migration.py stage --platform windows --output ../asset-migration-windows
    python3 tools/release/stage-asset-migration.py verify --platform windows --output ../asset-migration-windows
    python3 tools/release/test_stage_asset_migration.py

预检只将受支持的 QINGJIAN 头换成 YIMA（已是 YIMA 时原样保留），且检查分节边界与模型/词库种类。容器第九字节及其后的全部内容保持不变；字典和码表改用 .ym，模型改用 .ymm。清单包含原压缩包、原容器、候选容器和来源锁 SHA-256；验证模式重新读取锁定压缩包，对候选逐字节比较，不能仅靠修改清单把不一致的资源伪装成可信资源。失败的 staging 不写完整清单，应新建候选目录重试。

候选清单标为 unsigned-review-only，不得当作受信更新索引。正式切换前须让真实加载器逐类打开资源、核对候选行为与旧版一致，接入各平台打包并更新摘要、许可和可信签名；还须在 Windows 10/11 实机确认升级、回退及不误删旧数据。不要把候选目录覆盖到用户目录或生产缓存。

Windows 服务器优先验证随包 dict.ym，不能打开（含错误容器类型）才试 dict.qj，两者都不可用才回退样例；日志记录实际打开的路径。不得删除其中任何一份。Windows QA 增量工具比较同相对路径的 SHA-256：旧包即使在 dict.qj 装了相同字节，仍须包含新路径 dict.ym，反向覆盖不会把已优先加载的 dict.ym 降回 dict.qj。增量只覆盖指定验收基线的副本，不替代正式安装、升级或回退验收。

Windows 静态章句按同档位 `.ymm` → `.qjm` 试读，完整版都不可用才尝试轻量版；显式 lite 不加载完整版。共用的扩展词库加载器按同名 `.ym` → `.qj` → TSV 验证后才占位，快照保留候选的各路径；损坏的新容器不会遮住旧版，损坏的随包通用词库也不会挡住仍可读的用户版。以上仍不自动删除数据。
