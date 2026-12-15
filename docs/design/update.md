# 检查更新

2026-09-17 定。0.1.3 只做「检查 + 提示 + 打开下载页」，下载与安装留给后面的版本。

## 目标与边界

- 用户不用再从群里拿包：发了新版，已装的逸码一天内自己知道。测试者把渠道切到「测试版」就能收到 beta / rc。
- 输入法不替换自己：只提示，点了打开 [下载页](https://github.com/Peng52050/yima/releases/latest)，安装仍由系统安装程序完成。
- 更新通道等于远程代码执行通道，所以索引从第一版起就签名；客户端只认签过名的索引。
- 隐私：请求是对静态文件的 GET，不带账号、设备标识或输入内容；`[update] check = false` 关掉后不联网。

## 数据流

```
发版（release.yml）
  releases_json.py → releases.json
  yima-release-sign sign → releases.json.sig      私钥：CI 密钥 YIMA_INDEX_SIGNING_KEY
  两个文件挂到本次 Release 与 GitHub latest
固定入口：GitHub /releases/latest/download/releases.json 与 .sig
客户端（crates/yima-update）
  下载两者 → ed25519 验签 → 解析 → 按平台 / CPU / 渠道挑比当前新的最新版 → 写 update.json
```

索引必须是 HTTP 200 的 JSON 或静态附件，而不是 GitHub 仓库或发布列表页面。签名是对文件字节的分离签名，镜像必须原样传输。正文和签名有独立的读取上限。

## 渠道与版本

- 索引里每个版本的 `channel` 是更新渠道：定期发的版本 `stable`，中间放给测试者的 `alpha` / `beta` / `rc`（版本号带同名预发布后缀）。
- 客户端两档：`stable` 只看 `stable`；`beta` 看全部，取版本号最大的，所以测试版用户在正式版出来后会升到正式版。
- 版本按语义化版本比较（`0.1.4-beta.2 < 0.1.4-rc.1 < 0.1.4`）。
- 本地开发包（`0.1.3-dev-<哈希>`）不检查。调试用环境变量：`YIMA_UPDATE_VERSION` 顶替当前版本，`YIMA_UPDATE_INDEX` 换索引地址（签名照验）；
  `cargo run -p yima-update --example check -- 0.1.2 beta` 手动走一遍。
- 只有带本机安装包（`platform` + `cpu`）的版本才算数：只发了 macOS 的版本不会提示 Windows 用户。

## 调度

壳在已有的每秒定时器里调 `Checker::poll`：开关开着、上次成功超过 24 小时（或换了渠道）、上次尝试超过 1 小时、没有正在查的，才起一个一次性线程去查。
上次可信索引和签名一并保存在 `update.index.signed`。断网或超时时可重新验签读取缓存，但不前移在线成功时间。无效签名、错误响应或不支持的格式不能覆盖缓存。显示结果落在 `update.json`，装上新版后旧结果因为「不比当前新」自然失效。

- macOS 菜单的坑（2026-09-17）：「有新版本」这一行是可点的条目，必须放在「打开日志目录」那一组里。第一版把它放在最后一条分隔线之后、
  夹在「配置文件有错误」与「逸码 x.y.z」两个纯展示条目之间，结果 IMK 每次按键后都 `deactivateServer` 再新建控制器，
  第二个字母盖掉第一个、候选框闪；与条目是否隐藏、标题、tag 都无关，挪个位置或去掉 action 就好（对照构建逐个验过）。
- macOS：IMK 进程自己查；菜单里「有新版本 x.y.z…」一行与「关于」页的状态行，状态变了才刷界面。
- Windows：Server 查并写 `update.json`（DLL 不联网）；设置程序的「关于」页读这个文件，「立即检查」在设置程序自己的后台线程里查。
  任务栏「中 / 英」图标的右键菜单在查到新版本时多一项「有新版本，前往下载…」：Server 随 `ModeSync` 下发 `IndicatorState.update_available`，
  点了发 `IndicatorCommand::OpenDownload`，由 Server 打开下载页（DLL 可能在 UWP 沙箱里起不了进程）。

## 签名密钥

`tools/release-sign`：`keygen --out <文件>` 生成密钥对（私钥只写文件），`sign <文件>` 按环境变量里的私钥写 `.sig`，`verify <文件>` 按内置公钥验。
公钥在 `crates/yima-update/src/index/signature.rs` 的 `PUBLIC_KEYS`，是个列表：换钥时新旧并列发一两个版本，等旧版本用户都升上来再去掉旧的。
`sign` 会先核对私钥与内置公钥对得上，对不上当场失败；`release.yml` 的门禁在没配私钥时直接失败——签不了名的索引等于所有用户收不到更新。

## 以后

- 下载 + 校验 sha256（索引里已有）+ 调起安装程序（macOS 打开 pkg，Windows 静默跑安装包）。
- 系统通知里的提示。
- SignPath 要求「向非用户指定的系统发数据」的功能在安装时可关：安装向导里加一个「自动检查更新」勾选项。

## 发布前门禁

签名索引按指定草稿的实际附件生成。合并校验和、生成索引、签名、用内置公钥验签、上传签名和索引，全都成功后才转正草稿。预发布版本转正后，才可将同一份已验证的索引同步到稳定版入口。Windows 发布作业要求系统级 Authenticode 校验通过；当前安装脚本不能替代代码签名服务。

Windows 便携包正式打包也检查四个 EXE/DLL 的 Authenticode。Linux 交叉编译可使用打包器的 `--unsigned-qa`，生成名称含 `UNSIGNED-QA`、附验收声明且关闭更新检查的本地测试包。它只用于隔离账户或虚拟机，不进入公开更新索引。ZIP 内的 SHA-256 校验与二进制数字签名分别记录，不能互相替代。

已锁定的随包词库与模型可从青简上游等价回源，前提是所有锁定哈希均相同。不会从上游索引自动重写分支的资源锁。
