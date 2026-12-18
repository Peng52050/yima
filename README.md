<p align="center"><b>简体中文</b> | <a href="docs/i18n/README.zh-Hant.md">繁體中文</a> | <a href="docs/i18n/README.en.md">English</a> | <a href="docs/i18n/README.ja.md">日本語</a> | <a href="docs/i18n/README.es.md">Español</a> | <a href="docs/i18n/README.vi.md">Tiếng Việt</a> | <a href="docs/i18n/README.de.md">Deutsch</a></p>

<p align="center">
  <img src="assets/icon/yima-mark.svg" alt="逸码图标" height="108">
</p>

<h1 align="center">逸码 Yima</h1>

<p align="center"><strong>本地智能，精准成句。</strong></p>

<p align="center">
  <a href="https://github.com/Peng52050/yima/releases"><img src="https://img.shields.io/github/v/release/Peng52050/yima?label=stable" alt="stable release"></a>
  <a href="https://github.com/Peng52050/yima/releases"><img src="https://img.shields.io/github/downloads/Peng52050/yima/total?label=downloads" alt="GitHub downloads"></a>
  <a href="https://github.com/Peng52050/yima/actions/workflows/ci.yml?query=branch%3Amain"><img src="https://img.shields.io/github/actions/workflow/status/Peng52050/yima/ci.yml?branch=main&amp;label=CI" alt="CI"></a>
  <a href="https://github.com/Peng52050/yima/stargazers"><img src="https://img.shields.io/github/stars/Peng52050/yima?style=flat&amp;label=Stars" alt="GitHub Stars"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue" alt="License: GPL-3.0-or-later"></a>
  <a href="docs/user/getting-started/install.md"><img src="https://img.shields.io/badge/macOS-13%2B-blue?logo=apple&amp;logoColor=white" alt="macOS 13+"></a>
  <a href="docs/user/getting-started/install.md"><img src="https://img.shields.io/badge/Windows-10%2F11-blue?logo=data:image/svg%2bxml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCI%2BPHBhdGggZmlsbD0id2hpdGUiIGQ9Ik0wIDBoMTEuNHYxMS40SDB6TTEyLjYgMEgyNHYxMS40SDEyLjZ6TTAgMTIuNmgxMS40VjI0SDB6TTEyLjYgMTIuNkgyNFYyNEgxMi42eiIvPjwvc3ZnPg==" alt="Windows 10/11"></a>
  <a href="docs/user/platforms/linux.md"><img src="https://img.shields.io/badge/Linux-Fcitx5%20%7C%20IBus%20%7C%20Fcitx4-blue?logo=linux&amp;logoColor=white" alt="Linux：Fcitx5、IBus、Fcitx4"></a>
  <a href="docs/user/platforms/android.md"><img src="https://img.shields.io/badge/Android-8.0%2B%20preview-lightgrey?logo=android&amp;logoColor=white" alt="Android 8.0+，预览版"></a>
</p>

<p align="center">
  <a href="https://trendshift.io/repositories/233641?utm_source=trendshift-badge&amp;utm_medium=badge&amp;utm_campaign=badge-trendshift-233641"><img src="https://trendshift.io/api/badge/trendshift/repositories/233641/daily?language=Rust" alt="yima/yima | Trendshift" width="250" height="55"></a>
  <a href="https://trendshift.io/repositories/233641?utm_source=trendshift-badge&amp;utm_medium=badge&amp;utm_campaign=badge-trendshift-233641"><img src="https://trendshift.io/api/badge/trendshift/repositories/233641/daily" alt="yima/yima | Trendshift" width="250" height="55"></a>
</p>

逸码是一款开源、跨平台的智能拼音输入法。整句、纠错与学习都在你的设备上完成，没有账号，不上传你的输入。

https://github.com/user-attachments/assets/d145fde9-a641-4543-8b15-dd7a2685de3d

视频演示了逸码在 macOS 上用本地整句模型输入长句。

## 特色

- **端侧整句与多级语言模型**：支持离线 N-gram（L1 置信度短路门控）、知意神经重排（直接链接知意官方模型源）、含章整句与本地 Ollama / `llama-server` 环回免 Key 续写。独立词库与自研模型仓库：[yima-dicts](https://github.com/Peng52050/yima-dicts) / [yima-models](https://github.com/Peng52050/yima-models)（默认 Yima 优先 + 上游兜底）。
- **整句与温和纠错**：整句输入、简拼、温和拼写纠错、模糊音、中英混输自动补空格（密码框防误补）与万象带调词库去调归一导入。
- **全方案与顶功生态**：全拼、九套双拼、大千注音、五笔、双拼×辅码正交组合、通用简码最高优，以及完整《顶功·集萃》7 大分类支持（默认内置逸码 / 奕码 / 易码方案配置）。
- **轻量 Windows 便携版**：无需 `portable` 标记文件即自动便携运行，`yima_tsf.dll` 经 `yima-ipc` 拆分瘦身至 `< 2 MB`，支持「键入字母」内嵌/盲打模式、21 种来源标记与轻液态高光玻璃态主题。
- **记住你的习惯**：选过的词、自己造的词与常用的搭配会排到前面，见[输入习惯](https://github.com/Peng52050/yima/blob/main/docs/user/personalize/habits.md)。
- **电脑与手机互传**：同一网络的设备之间同步复制的文字和图片，不经过服务器，见[局域网同步剪贴板](https://github.com/Peng52050/yima/blob/main/docs/user/personalize/clipboard-sync.md)。
- **候选旁的译词**：候选右侧附一条英语、日语、西班牙语、越南语或德语的译词，也可以选不显示，见[候选旁的译词](https://github.com/Peng52050/yima/blob/main/docs/user/learning/translation.md)。

## 下载与开始使用

| 平台 | 安装 |
|---|---|
| macOS 13+、Windows 10 / 11 | [下载安装包](https://github.com/Peng52050/yima/download)，安装步骤见[安装](https://github.com/Peng52050/yima/blob/main/docs/user/getting-started/install.md) |
| Linux | deb / rpm 包、AppImage 或源码安装，候选使用 Fcitx5、IBus 或 Fcitx4 的候选面板，见 [Linux](https://github.com/Peng52050/yima/blob/main/docs/user/platforms/linux.md) |
| Android 8.0+ | 预览版，arm64 的 APK 在 [GitHub Releases](https://github.com/Peng52050/yima/releases/latest) 下载，启用步骤见 [Android](https://github.com/Peng52050/yima/blob/main/docs/user/platforms/android.md)，从源码构建见 [apps/android](apps/android/README.md) |

各平台有哪些功能见[平台差异](https://github.com/Peng52050/yima/blob/main/docs/user/platforms/differences.md)。装好后在系统的输入法里选中逸码就能打字，第一次使用可从[第一次输入](https://github.com/Peng52050/yima/blob/main/docs/user/getting-started/first-input.md)读起。不想安装的话，Windows 还有[免安装便携版](docs/user/getting-started/portable.md)，解压即用、数据自包含。

**官方发布渠道**：目前只有以下几个，其他地方的「逸码」都不是官方发布的。

- [官网下载页](https://github.com/Peng52050/yima/download)
- [GitHub Releases](https://github.com/Peng52050/yima/releases)
- 每版更新日志里给出的夸克网盘链接

逸码目前没有上架任何包管理器。

## 本地模型

整句转换全部在本机完成，无需账号、不联网、不发送任何输入内容。随包自带自研三元语言模型**含章·章句**（零额外下载与内存开销）；想进一步提高长句与上下文准确度，可在「设置 → 实验功能」按需下载本地神经模型，全部在本机 CPU 上离线运行，无需独立显卡：

| 模型 | 特点 | 体积 / 额外内存 | 适合 |
|---|---|---|---|
| 含章·章句（随包） | 三元统计，速度最快、零负担 | 随包 / +0 MB | 老设备、纯五笔用户 |
| 知意·轻量 | 上下文选词重排，响应最快 | ~41 MB / +55–65 MB | 轻薄本、在意续航 |
| 知意·均衡（推荐） | 速度与准确度均衡 | ~167 MB / +167–233 MB | 16 GB+ 日常主力机 |
| 知意·高精 | 长上下文首选率最高 | ~194 MB / +214–265 MB | 硬件充裕、追求首句上屏率 |
| 含章·通变 | P2C 拼音直出，不依赖词库造句 | ~40 MB / +50–60 MB | 词库外新词、中英混输、双拼 |

知意三档由[知意输入法](https://github.com/dd1000001000/zhiyi_ime)的作者训练并授权逸码分发；含章·章句与含章·通变由逸码自主训练。同一时间只用一个模型，全部关掉时回到内置含章·章句。怎么选、实测数据与评测方法见[整句输入](docs/user/input/sentence.md)与[本地模型评测方法](docs/user/input/model-benchmark.md)。

## 数据与隐私

- **无需账号，无统计上报，没有自己的服务器。**
- 拼音转换、词库、本地模型与输入习惯的学习都在本机完成，输入量与词汇记录也只存在本机。输入日志可以在设置中关闭或清空。
- 检查更新会向官网请求版本列表，可以在设置中关闭。
- **AI 服务缺省关闭**。开启后，逸码把当前输入和附近的文字直接发给你自行填写的服务商，不经过逸码；密码框中从不发送。

联网做什么、在本机记了什么，见[隐私](https://github.com/Peng52050/yima/blob/main/docs/user/help/privacy.md)。

## 文档、反馈与参与开发

- [使用文档](https://github.com/Peng52050/yima/blob/main/docs/user/index.md)：安装、设置、输入、卸载与常见问题。
- [帮助中心](https://github.com/Peng52050/yima/blob/main/docs/user/help/index.md)：遇到问题时的快速自查、隐私与数据、反馈与卸载。
- [反馈问题或建议](https://github.com/Peng52050/yima/issues/new/choose)；也可以加入 [QQ 内测交流群](https://qm.qq.com/q/jBvn2gGTxm)。
- 想参与开发？从[开发文档](docs/)和[开发约定](docs/contributing.md)开始。

逸码在[官方渠道](https://github.com/Peng52050/yima/download)免费提供。代码采用 [GPL-3.0-or-later](LICENSE) 许可；项目名称与 logo 不包含在代码授权中。随包数据有各自的来源与许可，见[数据来源清单](docs/design/landscape.md)。

## 引用说明与致谢

- **核心框架源自青简输入法**：逸码（Yima）以开源项目 [青简输入法（Qingjian）](https://gitee.com/qingjian-team/qingjian) 为核心架构基础开发与适配，遵循 GPL-3.0-or-later 开源协议。**衷心感谢青简输入法团队**提供优秀的跨平台 Rust 输入法引擎、自绘渲染框架（`bamboo-slip` / `yima-render`）与无私开源贡献。
- **生态与方案参考**：同时感谢 [知意输入法](https://github.com/dd1000001000/zhiyi_ime)、[水杉输入法](https://github.com/metasequoiaime/msime-windows)、[万象拼音](https://github.com/amzxyz/rime-wanxiang)、[《顶功·集萃》](https://github.com/tansongchen/ding) 以及 [Rime](https://github.com/rime) 社区的开源贡献。

## Star History

<p align="center">
  <a href="https://www.star-history.com/#Peng52050/yima&Date">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=Peng52050/yima&type=Date&theme=dark">
      <img src="https://api.star-history.com/svg?repos=Peng52050/yima&type=Date" alt="逸码的 GitHub Star 增长曲线" width="600">
    </picture>
  </a>
</p>
