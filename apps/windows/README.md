# 逸码 Windows 输入法

Windows 端是**一个产品、两个产物**，各自一个 package，同放本目录：

| 目录 | package | 产物 | 职责 |
| --- | --- | --- | --- |
| `server/` | `yima-windows-server` | `yima-server.exe` | 持有唯一的输入内核 `yima-core::Engine`，跑在所有应用进程之外 |
| `tsf/` | `yima-windows-tsf` | `yima_tsf.dll` | TSF 文本服务，被加载进每个应用进程，只做按键转发与文档写入（候选窗口由 Server 自绘） |

```
应用进程 A ── yima_tsf.dll ─┐
应用进程 B ── yima_tsf.dll ─┼─ 命名管道（按用户）─▶ yima-server（唯一的 Engine）
应用进程 C ── yima_tsf.dll ─┘
```

## 为什么核心逻辑要在进程外

Windows 的文本服务（TSF，Text Services Framework）是一个 COM DLL（`ITfTextInputProcessor`），
系统会把它加载进**每一个**接受文本输入的应用进程。因此输入内核不能待在 DLL 里（会被复制进几十个进程、
状态无法共享、崩溃会连累宿主应用）。逸码照 Weasel（WeaselServer + WeaselTSF）的做法：
Engine 只此一份，跑在独立的 Server 进程；每个应用进程里的 TSF DLL 只做两件事——把系统按键翻成协议消息发来、
把 Server 回的候选画到候选窗口。

## 为什么是两个 package 而不是一个

两个产物的依赖集合刻意不同：DLL 只依赖 `yima-core`、`yima-platform` 与官方 `windows` crate（COM
`implement` 宏），Server 才依赖词库 / 学习 / 翻译 / 云联想（含 tokio）整棵树。合成一个 package 后，DLL 的
编译单元会拉进 Server 的依赖；用 feature 区分也不行，workspace 一起构建时 feature 会统一。crate 边界就是
「DLL 不含 Engine」这条约束的强制手段。判断标准与 macOS 的 IMK 壳一致：换掉平台适配层，不应该需要改
Core 的任何一行。

## 三个部分

- **Server 进程**（`server/`）：装配并持有 Engine（词库 / 语言模型 / 翻译 / 学习），按 `SessionId` 为每个
  应用会话维护各自的组句状态，处理按键、产出候选与上屏文本，把云联想 / 本地整句模型的异步结果主动推给
  对应会话。
- **IPC 协议**（`yima-platform::protocol`，两端共用）：`ClientMessage`（DLL → Server：开 / 关会话（带宿主 exe 名，
  `[apps]` 按应用设置据此查）、按键、上屏、回上下文）与 `ServerMessage`（Server → DLL：按键结果、上屏结果、异步重绘、请求上下文），一次要绘制的状态是
  `Frame`（preedit 分段 + 候选页）。长度前缀 JSON 帧的编解码与缺省管道名也在这里，DLL 不必依赖整个 Server 库。
- **TSF DLL**（`tsf/`）：分「引擎层」`client`（平台无关的管道客户端 `EngineClient`，泛型在任意 `Read + Write`
  上，本机就能接真 Server 端到端测）与「COM 层」`com`（`cfg(windows)`：`DllGetClassObject` → `IClassFactory`
  → `#[implement(ITfTextInputProcessor, ITfKeyEventSink)]`，编辑会话上屏，把组句位置报给 Server 摆候选窗口，
  `DllRegisterServer` 注册文本服务）。

设计细节见 `docs/design/architecture.md`「Windows：TSF」。

## 构建

本机（macOS / Linux）只做交叉 `check`，产出不了可用二进制，但协议层的端到端测试能跑：

```bash
cargo check --target x86_64-pc-windows-gnu -p yima-windows-server -p yima-windows-tsf
cargo test -p yima-windows-server -p yima-windows-tsf
```

真正编译与试用都在 Windows 机器上（MSVC 工具链或配置了静态链接的 GNU 便携工具链，便携打包见 `scripts/build-portable.ps1` 与 `docs/notes/windows-portable.md`）。

### 本地联调：`scripts/test-local.ps1`

改了 Server 或 DLL 之后要试手，用这个脚本，别手敲：

```powershell
pwsh -File apps\windows\scripts\test-local.ps1            # 编译 + 换 Server + 起，DLL 那步要管理员
pwsh -File apps\windows\scripts\test-local.ps1 -SkipBuild -SkipRegister
```

它做四件事：编 Server 与 TSF DLL（带 `YIMA_UIACCESS=0`，没签名的 exe 带 uiAccess 起不来）、
停掉在跑的 Server、把**已安装目录整份拷到 `~\yima-devtest`** 再换上新的 Server 与随包数据、
起 Server 并打印剩下要手动做的事（注册 DLL、设方案、敲哪几组键）。

> **脚本存成带 BOM 的 UTF-8**（`sign-local.ps1` 也是）。Windows PowerShell 5.1 对没有 BOM 的 `.ps1`
> 按系统 ANSI 码页解析，中文会变成乱码、引号配对跟着崩，报出来的却是「字符串缺少终止符」这种语法错。
> 编辑时别把 BOM 去掉。PS7 两种都读得对，所以只用 `pwsh` 验会漏掉这个问题。

**为什么不在仓库里直接跑**：`bundled_root()` 按 exe 位置找数据，`target\debug\` 下会落到仓库根，
而 `data\generated\` 是 gitignore 的、本机多半没有，于是退回 `assets\sample\` 样例——形码候选照样出得来
（码表独立），但译文几乎全空，会让人误以为释义那条设计没生效。

**为什么两边要一起换**：`yima_core::Candidate` 是线上格式的一部分（见 `protocol/mod.rs`）。
Core 加一个 `CandidateKind` 变体，老 DLL 就解不出整条帧、把按键原样放行——表现是「输入法突然只出英文」，
日志里只有一句 `unknown variant`。所以 Server 与 DLL 必须同一份源码编出来的；协议版本号对不上时
Server 会记警告，但**它只警告、不拒绝**，别指望它兜住。

### 手工步骤（脚本里也在做，供对照）

```bat
:: 1) 编译出 DLL 与 Server
cargo build -p yima-windows-tsf -p yima-windows-server

:: 2) 注册文本服务（改 HKEY_CLASSES_ROOT，图标写到 %ProgramData%\Yima\yima.ico，要管理员）
regsvr32 target\debug\yima_tsf.dll

:: 3) 起 Server（引擎在这里；没起时 DLL 吃掉字母键但没有候选，起来后下一键 / 下次聚焦自动重连）
cargo run -p yima-windows-server

:: 4) 在系统「语言 / 输入法」里应能看到「逸码」，切到它，在任意输入框敲字
::    日志都在 %LOCALAPPDATA%\Yima\logs\：server.<日期>.log / tsf.<日期>.log / settings.<日期>.log（按天，留 7 天）

:: 反注册
regsvr32 /u target\debug\yima_tsf.dll
```

## 旧版设置程序与 Windows App Runtime

设置程序是三平台共用的 `apps/settings`（`yima-settings.exe`），状态条的齿轮打开它。
`settings/`（`yima-settings-legacy.exe`，开始菜单「逸码旧版设置」）是旧版，留一个版本作回退；它用 Windows Reactor（WinUI 3）画界面，是唯一依赖 Windows App Runtime 的产物。
它的部署方式是**自包含**：`build.rs` 让 `windows-reactor-setup` 把 `Microsoft.WindowsAppSDK.Runtime` 的 MSIX 解到
`target\release\` 并按自包含标记嵌清单，安装包把这些文件装到 exe 同级——不依赖机器上装没装框架包。
Windows 10 上框架依赖的引导走不通（它要先调 Windows 11 才有的 `TryCreatePackageDependency`），
同一个 `build.rs` 还把这两个 API 改成延迟加载：否则它们会进 exe 的导入表，Windows 10 在加载期就起不来。
定位过程、上游 issue / PR 与取舍见 `docs/notes/windows-win10.md`；打包侧见 `apps/windows/installer/README.md`。

## 版本与发布

各平台壳版本号独立（见 `docs/notes/release.md`）：两个 package 的 `version` 各自写在自己的 `Cargo.toml`，
不跟 workspace 走；发布标签用 `windows-v<版本>`。

### 构建 Windows x86-64 便携 ZIP

在 Windows 上安装 `rustup toolchain install 1.100.0-x86_64-pc-windows-gnu`、兼容的 MinGW 工具和 Python 3.11+，确保它们可从 PATH 调用。执行：

```powershell
.\apps\windows\scripts\build-portable.ps1
```

如链接器找不到 MinGW 导入库或 GCC 运行时库，可用 `-MingwLibDirs` 指定这两类库所在的目录（不改系统 PATH）。

脚本使用系统临时目录（可传 `-TempDir`），按锁文件获取并核验词库和模型，编译后将新 ZIP 写到 `target\portable`（可传 `-OutputDir`）。`-Offline` 只使用已校验的缓存与本地依赖。脚本不会结束进程、删除旧包或修改已安装版本的 `user` 目录。基础词库、模型或二进制校验未通过时不会生成 ZIP。输出含 ZIP 的 SHA-256，包内含文件级 `SHA256SUMS`；本地 ZIP 不等同于签名发布。升级时解压到新目录，先备份旧版用户数据，并在 Windows 10/11 验收输入后再切换。

如需使用现有的可信 HTTPS 镜像，可设置 `YIMA_DICTS_RELEASE_BASE` 和 `YIMA_MODELS_RELEASE_BASE`（指向包含各标签附件的目录）。镜像文件仍须匹配仓库锁定的 SHA-256；可完全离线复核。

已有同版本未签名验收基线时，可只带发生变化的运行组件和基础全拼词库：

```powershell
python apps/windows/scripts/package-qa-delta.py <基线ZIP> <基线ZIP的SHA-256> <编译产物目录> data/generated/dict.qj <输出ZIP>
```

先用锁文件核对基础词库，再生成增量。若四个运行组件及词库均未变化，ZIP 只含目录；否则包内说明列出基线和合并后的文件摘要。增量包不能单独启动，只在基线的副本中合并。正式发布包继续走完整签名流程。

没有同版本基线、只需本机验证启动、全拼与控制中心时，可从已有的四个 Windows x64 编译产物生成独立最小验收包：

```powershell
python apps/windows/scripts/package-portable.py <版本> <编译产物目录> <输出目录> --unsigned-qa --minimal-qa
```

该命令不编译、不联网，也不会读取既有用户目录。需要 `data/generated/dict.qj`，以及 `target/release-data/dicts/` 中与 `tools/release/dicts.lock` 对应的基础词库 `.qjz` 缓存；打包时核验锁定压缩包的 SHA-256，并逐字节核对实际封包内容。输出 `*-UNSIGNED-QA-MINIMAL.zip` 只含四个运行组件、基础词库、干净配置和必要的许可证与目录。模型和更新检查关闭，不包括附加词库、方案或可选素材，不能代替完整发布包或相关功能验收。只在隔离测试账号或虚拟机的新目录使用，不覆盖现有安装。

使用已迁移的基础词库时，可仅对 `--unsigned-qa --minimal-qa` 附加 `--migrated-base <dict.ym>`。工具核对旧锁定缓存及包括容器类型在内的全部正文，只允许将已知文件头规范化为 YIMA；输出含 `dict.ym`、不重复装旧词库，文件名加 `-YIMA` 以区别旧布局。此选项不可用于正式包。

### 两份便携版的控制中心

同一 Windows 会话中，注册、启停和修改自启不会并发执行。注册助手回读当前 DLL 路径，成功后控制中心才请求启动服务；“已提交启动”不等同输入法已经可用。重启仅对路径属于当前便携目录的服务执行，并等待退出，不会因为另一份同名程序在运行就将它停止。开机自启属于另一份便携版时，当前副本既不替换也不删除该启动项。
