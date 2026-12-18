<p align="center"><a href="../../README.md">简体中文</a> | <a href="README.zh-Hant.md">繁體中文</a> | <a href="README.en.md">English</a> | <b>日本語</b> | <a href="README.es.md">Español</a> | <a href="README.vi.md">Tiếng Việt</a> | <a href="README.de.md">Deutsch</a></p>

<p align="center">
  <img src="../../assets/icon/yima-mark.svg" alt="逸碼のアイコン" height="108">
</p>

<h1 align="center">逸碼 Yima</h1>

<p align="center"><strong>ローカルの知能で、正確な一文を。</strong></p>

<p align="center">
  <a href="https://github.com/Peng52050/yima/download"><img src="https://img.shields.io/github/v/release/Peng52050/yima?label=stable" alt="stable release"></a>
  <a href="https://github.com/Peng52050/yima/releases"><img src="https://img.shields.io/github/downloads/Peng52050/yima/total?label=downloads" alt="GitHub downloads"></a>
  <a href="https://github.com/Peng52050/yima/actions/workflows/ci.yml?query=branch%3Amain"><img src="https://img.shields.io/github/actions/workflow/status/Peng52050/yima/ci.yml?branch=main&amp;label=CI" alt="CI"></a>
  <a href="https://github.com/Peng52050/yima/stargazers"><img src="https://img.shields.io/github/stars/Peng52050/yima?style=flat&amp;label=Stars" alt="GitHub Stars"></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue" alt="License: GPL-3.0-or-later"></a>
  <a href="https://github.com/Peng52050/yima/blob/main/docs/user/getting-started/install.md"><img src="https://img.shields.io/badge/macOS-13%2B-blue?logo=apple&amp;logoColor=white" alt="macOS 13+"></a>
  <a href="https://github.com/Peng52050/yima/blob/main/docs/user/getting-started/install.md"><img src="https://img.shields.io/badge/Windows-10%2F11-blue?logo=data:image/svg%2bxml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCI%2BPHBhdGggZmlsbD0id2hpdGUiIGQ9Ik0wIDBoMTEuNHYxMS40SDB6TTEyLjYgMEgyNHYxMS40SDEyLjZ6TTAgMTIuNmgxMS40VjI0SDB6TTEyLjYgMTIuNkgyNFYyNEgxMi42eiIvPjwvc3ZnPg==" alt="Windows 10/11"></a>
  <a href="https://github.com/Peng52050/yima/blob/main/docs/user/platforms/linux.md"><img src="https://img.shields.io/badge/Linux-Fcitx5%20%7C%20IBus%20%7C%20Fcitx4-blue?logo=linux&amp;logoColor=white" alt="Linux：Fcitx5、IBus、Fcitx4"></a>
  <a href="https://github.com/Peng52050/yima/blob/main/docs/user/platforms/android.md"><img src="https://img.shields.io/badge/Android-8.0%2B%20preview-lightgrey?logo=android&amp;logoColor=white" alt="Android 8.0+：プレビュー版"></a>
</p>

<p align="center">
  <a href="https://trendshift.io/repositories/233641?utm_source=trendshift-badge&amp;utm_medium=badge&amp;utm_campaign=badge-trendshift-233641"><img src="https://trendshift.io/api/badge/trendshift/repositories/233641/daily?language=Rust" alt="yima/yima | Trendshift" width="250" height="55"></a>
  <a href="https://trendshift.io/repositories/233641?utm_source=trendshift-badge&amp;utm_medium=badge&amp;utm_campaign=badge-trendshift-233641"><img src="https://trendshift.io/api/badge/trendshift/repositories/233641/daily" alt="yima/yima | Trendshift" width="250" height="55"></a>
</p>

逸碼はオープンソースでクロスプラットフォームの、スマートなピンイン入力システムです。文の変換、修正、学習はすべてお使いのデバイス上で行われます。アカウントは不要で、入力内容がアップロードされることはありません。

https://github.com/user-attachments/assets/d145fde9-a641-4543-8b15-dd7a2685de3d

動画では、macOS でローカルの文変換モデルを使って長い文を入力する様子を紹介しています。

## 特長

- **端末上で動く文変換モデル**：完全にオフラインで動く 2 つのモデルを、設定の「実験的機能」からダウンロードできます。知意は[知意输入法](https://github.com/dd1000001000/zhiyi_ime)の作者が学習させ、提供を許諾したモデルで、カーソル前の文字を読んで第一候補を選びます。含章·通変は逸碼が独自に学習させたモデルで、ピンインから直接文を組み立てます。詳しくは[文の入力・略拼・修正](https://github.com/Peng52050/yima/blob/main/docs/user/input/sentence.md)を参照してください。
- **文の入力と修正**：文単位の入力、略拼、スペル修正、あいまいピンイン。
- **多彩な入力方式**：全拼、9 種類の双拼、大千式注音、五筆、補助コード。[ピンイン方式とあいまい入力](https://github.com/Peng52050/yima/blob/main/docs/user/input/fuzzy-and-shuangpin.md)、[五筆と混在入力](https://github.com/Peng52050/yima/blob/main/docs/user/input/wubi.md)を参照してください。
- **使うほど手になじむ**：選んだ語、自分で作った語、よく使う組み合わせが上位に来ます。[入力の癖](https://github.com/Peng52050/yima/blob/main/docs/user/personalize/habits.md)を参照してください。
- **パソコンとスマホでやり取り**：同じネットワーク上のデバイス間で、コピーした文字や画像を同期します。サーバーは経由しません。[LAN でのクリップボード同期](https://github.com/Peng52050/yima/blob/main/docs/user/personalize/clipboard-sync.md)を参照してください。
- **候補の横の訳語**：候補の右側に英語・日本語・スペイン語・ベトナム語・ドイツ語のいずれかの訳語を 1 つ添えます。表示しないこともできます。[候補の横の訳語](https://github.com/Peng52050/yima/blob/main/docs/user/learning/translation.md)を参照してください。

## ダウンロードと使い始め

| プラットフォーム | インストール |
|---|---|
| macOS 13+、Windows 10 / 11 | [インストーラーをダウンロード](https://github.com/Peng52050/yima/download)。手順は[インストール](https://github.com/Peng52050/yima/blob/main/docs/user/getting-started/install.md)を参照 |
| Linux | deb / rpm パッケージ、AppImage、またはソースからインストール。候補は Fcitx5、IBus、Fcitx4 の候補パネルを使います。[Linux](https://github.com/Peng52050/yima/blob/main/docs/user/platforms/linux.md)を参照 |
| Android 8.0+ | プレビュー版。arm64 の APK は [GitHub Releases](https://github.com/Peng52050/yima/releases/latest) からダウンロード。有効にする手順は [Android](https://github.com/Peng52050/yima/blob/main/docs/user/platforms/android.md)、ソースからのビルドは [apps/android](../../apps/android/README.md) を参照 |

各プラットフォームの対応機能は[プラットフォームごとの違い](https://github.com/Peng52050/yima/blob/main/docs/user/platforms/differences.md)を参照してください。インストール後、システムの入力ソースで逸碼を選べばすぐに入力できます。初めての方は[はじめての入力](https://github.com/Peng52050/yima/blob/main/docs/user/getting-started/first-input.md)からどうぞ。

**公式の配布元**：現時点では次のものだけです。それ以外の場所で配布されている「逸碼」は公式のものではありません。

- [公式サイトのダウンロードページ](https://github.com/Peng52050/yima/download)
- [GitHub Releases](https://github.com/Peng52050/yima/releases)
- 各バージョンの更新履歴に記載された Quark ドライブのリンク

逸碼は現在、どのパッケージマネージャーでも公開していません。

## データとプライバシー

- **アカウント不要、利用統計の送信なし、自社サーバーなし。**
- ピンイン変換、辞書、ローカルモデル、入力の癖の学習はすべて端末上で行われ、入力量と語彙の記録も端末にだけ保存されます。入力ログは設定でオフにしたり消去したりできます。
- 更新の確認では公式サイトにバージョン一覧を問い合わせます。設定でオフにできます。
- **AI サービスは既定でオフ**です。オンにすると、逸碼は現在の入力と周辺の文字を、ご自身で設定したサービス事業者に直接送信します。逸碼を経由することはなく、パスワード欄からは決して送信しません。

ネットワークで何をしているか、端末に何を記録しているかは[プライバシー](https://github.com/Peng52050/yima/blob/main/docs/user/help/privacy.md)を参照してください。

## ドキュメント、フィードバック、開発への参加

- [ユーザードキュメント](https://github.com/Peng52050/yima/blob/main/docs/user/index.md)：インストール、設定、入力、アンインストール、よくある質問。
- [不具合の報告や提案](https://github.com/Peng52050/yima/issues/new/choose)。[QQ のベータ交流グループ](https://qm.qq.com/q/jBvn2gGTxm)にも参加できます。
- 開発に参加したい方は、[開発ドキュメント](../)と[開発の約束事](../contributing.md)から始めてください。

逸碼は[公式チャネル](https://github.com/Peng52050/yima/download)で無料で提供しています。コードは [GPL-3.0-or-later](../../LICENSE) ライセンスです。プロジェクト名とロゴはコードのライセンスに含まれません。同梱データにはそれぞれの出典とライセンスがあります。[データ出典一覧](../design/landscape.md)を参照してください。

## Star History

<p align="center">
  <a href="https://www.star-history.com/#yima/yima&Date">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=yima/yima&type=Date&theme=dark">
      <img src="https://api.star-history.com/svg?repos=yima/yima&type=Date" alt="逸碼の GitHub スター推移" width="600">
    </picture>
  </a>
</p>
