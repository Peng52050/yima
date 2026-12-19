# 文档归档

这个目录按**词库仓库的分发约定**管理逸码的版本化文档，让每一版的使用说明都有固定的归档位置、版本号和可下载的 URL。

约定与 `yima-dicts` / `yima-models` 词库、模型仓库一致：`index.json` 清单 + 每资源一个 Release 标签 + `releases/download/<tag>/<file>` 下载 + GitHub / Gitee 双镜像。

## 目录结构

```text
docs/archive/
├── README.md                       本说明
├── index.json                      文档清单（字段与词库 index.json 对齐）
├── yima-0.2.12-portable-guide.md    按版本归档的文档正文（文件名用 ASCII，便于 URL 编码）
└── （后续版本继续放这里，不覆盖旧版）
```

- 每个版本一份文档，**不覆盖旧版**，文件名带版本号。
- `index.json` 的 `format` 为 1；`docs[]` 每项字段：
  - `id` 稳定标识、`name` 显示名、`kind` 类型、`language` 语言；
  - `version` 版本号、`tag` 该版的 Release 标签、`file` 归档文件名；
  - `bytes` 字节数、`sha256` 校验值、`license`、`description`、`author`、`official`。

## 下载 URL 约定

每个文档按 `tag` 发一个 Release，资源放在该 Release 下。下载 URL 与词库一致：

```text
https://github.com/Peng52050/yima/releases/download/<tag>/<file>
```

例如本版使用说明：

```text
https://github.com/Peng52050/yima/releases/download/docs-v0.2.12/yima-0.2.12-portable-guide.md
```

- 下载后按 `index.json` 里的 `sha256` 校验，不一致视为损坏。
- 主仓库 Release 是唯一发布渠道；官网下载页与设置里的帮助链接指向仓库内 `docs/user/`，两者不冲突：一个是版本化归档下载，一是在线帮助。

## 与词库约定的对照

| 约定项 | 词库 / 模型仓库 | 文档归档 |
|---|---|---|
| 清单文件 | `index.json`（`format: 1`） | `index.json`（`format: 1`） |
| 单项标识 | `id` + `version` + `tag` | 同 |
| 版本标签 | `<id>-v<version>`，如 `domain-animals-v1.0.0` | `docs-v<version>`，如 `docs-v0.2.12` |
| 下载 URL | `releases/download/<tag>/<file>` | 同 |
| 双镜像 | GitHub + Gitee | GitHub（主仓库）；Gitee 镜像按需补充 |
| 校验 | `sha256` | 同 |

> 文档与词库的差别：文档是给人看的 Markdown，没有 `.qj` 二进制格式与 `qj_format` 字段；其余组织方式一致。

## 新增一个归档版本的步骤

1. 把该版文档放进本目录，文件名带版本号；
2. 计算 `bytes` 与 `sha256`，在 `index.json` 的 `docs[]` 加一条（或更新 `portable-guide` 的版本）；
3. 用 `docs-v<version>` 标签发一个 Release，把文档文件作为资产上传；
4. 校验下载 URL 返回 200 且 SHA-256 一致。
