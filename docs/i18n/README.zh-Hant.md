<p align="center"><a href="../../README.md">简体中文</a> | <b>繁體中文</b> | <a href="README.en.md">English</a> | <a href="README.ja.md">日本語</a> | <a href="README.es.md">Español</a> | <a href="README.vi.md">Tiếng Việt</a> | <a href="README.de.md">Deutsch</a></p>

<p align="center">
  <img src="../../assets/icon/yima-mark.svg" alt="逸碼圖示" height="108">
</p>

<h1 align="center">逸碼 Yima</h1>

<p align="center"><strong>本地智慧，精準成句。</strong></p>

<p align="center">
  <a href="https://github.com/Peng52050/yima/download"><img src="https://img.shields.io/github/v/release/Peng52050/yima?label=stable" alt="stable release"></a>
  <a href="https://github.com/Peng52050/yima/releases"><img src="https://img.shields.io/github/downloads/Peng52050/yima/total?label=downloads" alt="GitHub downloads"></a>
  <a href="https://github.com/Peng52050/yima/actions/workflows/ci.yml?query=branch%3Amain"><img src="https://img.shields.io/github/actions/workflow/status/Peng52050/yima/ci.yml?branch=main&amp;label=CI" alt="CI"></a>
  <a href="https://github.com/Peng52050/yima/stargazers"><img src="https://img.shields.io/github/stars/Peng52050/yima?style=flat&amp;label=Stars" alt="GitHub Stars"></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue" alt="License: GPL-3.0-or-later"></a>
  <a href="https://github.com/Peng52050/yima/blob/main/docs/user/getting-started/install.md"><img src="https://img.shields.io/badge/macOS-13%2B-blue?logo=apple&amp;logoColor=white" alt="macOS 13+"></a>
  <a href="https://github.com/Peng52050/yima/blob/main/docs/user/getting-started/install.md"><img src="https://img.shields.io/badge/Windows-10%2F11-blue?logo=data:image/svg%2bxml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCI%2BPHBhdGggZmlsbD0id2hpdGUiIGQ9Ik0wIDBoMTEuNHYxMS40SDB6TTEyLjYgMEgyNHYxMS40SDEyLjZ6TTAgMTIuNmgxMS40VjI0SDB6TTEyLjYgMTIuNkgyNFYyNEgxMi42eiIvPjwvc3ZnPg==" alt="Windows 10/11"></a>
  <a href="https://github.com/Peng52050/yima/blob/main/docs/user/platforms/linux.md"><img src="https://img.shields.io/badge/Linux-Fcitx5%20%7C%20IBus%20%7C%20Fcitx4-blue?logo=linux&amp;logoColor=white" alt="Linux：Fcitx5、IBus、Fcitx4"></a>
  <a href="https://github.com/Peng52050/yima/blob/main/docs/user/platforms/android.md"><img src="https://img.shields.io/badge/Android-8.0%2B%20preview-lightgrey?logo=android&amp;logoColor=white" alt="Android 8.0+，預覽版"></a>
</p>

<p align="center">
  <a href="https://trendshift.io/repositories/233641?utm_source=trendshift-badge&amp;utm_medium=badge&amp;utm_campaign=badge-trendshift-233641"><img src="https://trendshift.io/api/badge/trendshift/repositories/233641/daily?language=Rust" alt="yima/yima | Trendshift" width="250" height="55"></a>
  <a href="https://trendshift.io/repositories/233641?utm_source=trendshift-badge&amp;utm_medium=badge&amp;utm_campaign=badge-trendshift-233641"><img src="https://trendshift.io/api/badge/trendshift/repositories/233641/daily" alt="yima/yima | Trendshift" width="250" height="55"></a>
</p>

逸碼是一款開源、跨平台的智慧輸入法，支援拼音與注音。整句、糾錯與學習都在你的裝置上完成，沒有帳號，不上傳你的輸入。

https://github.com/user-attachments/assets/d145fde9-a641-4543-8b15-dd7a2685de3d

影片示範了逸碼在 macOS 上用本機整句模型輸入長句。

## 特色

- **端側整句模型**：兩款模型全程離線執行，可在設定的「實驗功能」裡下載。知意由[知意輸入法](https://github.com/dd1000001000/zhiyi_ime)的作者訓練並授權，結合游標前的文字挑選首選；含章·通變由逸碼自己訓練，依拼音直接生成整句。見[整句、簡拼與糾錯](https://github.com/Peng52050/yima/blob/main/docs/user/input/sentence.md)。
- **整句與糾錯**：整句輸入、簡拼、拼字糾錯與模糊音。
- **多種打法**：全拼、九套雙拼、大千注音、五筆與輔碼，也可以[輸出繁體字](https://github.com/Peng52050/yima/blob/main/docs/user/input/traditional.md)（台灣、香港或通用字形），見[拼音方案與模糊音](https://github.com/Peng52050/yima/blob/main/docs/user/input/fuzzy-and-shuangpin.md)、[五筆與混輸](https://github.com/Peng52050/yima/blob/main/docs/user/input/wubi.md)。
- **記住你的習慣**：選過的詞、自己造的詞與常用的搭配會排到前面，見[輸入習慣](https://github.com/Peng52050/yima/blob/main/docs/user/personalize/habits.md)。
- **電腦與手機互傳**：同一網路的裝置之間同步複製的文字和圖片，不經過伺服器，見[區域網路同步剪貼簿](https://github.com/Peng52050/yima/blob/main/docs/user/personalize/clipboard-sync.md)。
- **候選旁的譯詞**：候選字右側附一條英語、日語、西班牙語、越南語或德語的譯詞，也可以選擇不顯示，見[候選旁的譯詞](https://github.com/Peng52050/yima/blob/main/docs/user/learning/translation.md)。

## 下載與開始使用

| 平台 | 安裝 |
|---|---|
| macOS 13+、Windows 10 / 11 | [下載安裝檔](https://github.com/Peng52050/yima/download)，安裝步驟見[安裝](https://github.com/Peng52050/yima/blob/main/docs/user/getting-started/install.md) |
| Linux | deb / rpm 套件、AppImage 或原始碼安裝，候選使用 Fcitx5、IBus 或 Fcitx4 的候選面板，見 [Linux](https://github.com/Peng52050/yima/blob/main/docs/user/platforms/linux.md) |
| Android 8.0+ | 預覽版，arm64 的 APK 在 [GitHub Releases](https://github.com/Peng52050/yima/releases/latest) 下載，啟用步驟見 [Android](https://github.com/Peng52050/yima/blob/main/docs/user/platforms/android.md)，從原始碼建置見 [apps/android](../../apps/android/README.md) |

各平台有哪些功能見[平台差異](https://github.com/Peng52050/yima/blob/main/docs/user/platforms/differences.md)。裝好後在系統的輸入法裡選取逸碼就能打字，第一次使用可以從[第一次輸入](https://github.com/Peng52050/yima/blob/main/docs/user/getting-started/first-input.md)讀起。

**官方發布管道**：目前只有以下幾個，其他地方的「逸碼」都不是官方發布的。

- [官網下載頁](https://github.com/Peng52050/yima/download)
- [GitHub Releases](https://github.com/Peng52050/yima/releases)
- 每版更新日誌裡提供的夸克網盤連結

逸碼目前沒有上架任何套件管理器。

## 資料與隱私

- **無需帳號，無統計回報，沒有自有伺服器。**
- 拼音轉換、詞庫、本機模型與輸入習慣的學習都在本機完成，輸入量與詞彙紀錄也只存在本機。輸入日誌可以在設定中關閉或清除。
- 檢查更新會向官網請求版本清單，可以在設定中關閉。
- **AI 服務預設關閉**。開啟後，逸碼把目前的輸入與附近的文字直接傳給你自行設定的服務供應商，不經過逸碼；密碼欄中從不傳送。

連網做什麼、在本機記了什麼，見[隱私](https://github.com/Peng52050/yima/blob/main/docs/user/help/privacy.md)。

## 文件、回饋與參與開發

- [使用說明](https://github.com/Peng52050/yima/blob/main/docs/user/index.md)：安裝、設定、輸入、解除安裝與常見問題。
- [回報問題或建議](https://github.com/Peng52050/yima/issues/new/choose)；也可以加入 [QQ 內測交流群](https://qm.qq.com/q/jBvn2gGTxm)。
- 想參與開發？從[開發文件](../)與[開發約定](../contributing.md)開始。

逸碼透過[官方管道](https://github.com/Peng52050/yima/download)免費提供。程式碼採用 [GPL-3.0-or-later](../../LICENSE) 授權；專案名稱與標誌不在程式碼授權範圍內。隨附資料各有其來源與授權，請見[資料來源清單](../design/landscape.md)。

## Star History

<p align="center">
  <a href="https://www.star-history.com/#yima/yima&Date">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=yima/yima&type=Date&theme=dark">
      <img src="https://api.star-history.com/svg?repos=yima/yima&type=Date" alt="逸碼的 GitHub Star 成長曲線" width="600">
    </picture>
  </a>
</p>
