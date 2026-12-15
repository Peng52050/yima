# 顶功方案的来源与发行门槛

## 可复核的试打资料

作者站点的源码修订 [`29545338b3cee98a85962d4cd19ee259bd988e4b`](https://github.com/yb6b/yima/tree/29545338b3cee98a85962d4cd19ee259bd988e4b/src/public) 提供逸码 V20、易码、奕码的试打数据。快照文件和 SHA-256 见 [`check_topup_source.py`](check_topup_source.py)；易码按作者站点的字根映射还原，不能直接把拆分 JSON 当码表。[站点 README](https://github.com/yb6b/yima/blob/29545338b3cee98a85962d4cd19ee259bd988e4b/README.md) 写明站点许可，不能据此选定正式码表版本。上述试打样本作为测试资料，不进安装包。

在本机准备和脚本相符的四个源码快照后，执行（无需将试打文件放入仓库）：

```sh
python3 tools/eval/check_topup_source.py "$SNAPSHOT_DIR"
YIMA_V20_TRIAL_JSON="$SNAPSHOT_DIR/v20.json" \
  cargo test --locked -p yima-platform --test ding_rules -- --ignored author_v20_trial
```

第一步校验摘要、映射与计数。第二步从同一份 V20 JSON 临时装载码表，验证 1,314 个存在后继的精确唯一四键串在启用叶节点自动上屏时仍然可继续、后继完整进入组合且能候选；临时目录测试结束删除，不写入用户或发布目录。

## 正式词表状态

项目方已确认逸码 V20、易码、奕码均为自有方案，三套方案资产不需另取许可。这一确认不选定正式表的文件或版本，也不延伸到旧下载包中一起提供的第三方输入方案与数据。

- **逸码 V20·26 键：** [作者发布 `v20`](https://github.com/yb6b/yima/releases/tag/v20) 指向 `61b79b362b5b8d37f4bcda6ba100a0940f604461`。发布包含两份 Rime 存档；其中的 `ymdz.dict.yaml` 都标为 `alpha`，但字库并不相同。两份都没有确认与作者[说明](https://yb6b.github.io/yima/graceful-code/v20/)所说的 21 个一简字相符的表，不能用发布日期替代正式表及规则版本的锁定。
- V20 同版 `sai-ma-biao.7z`（SHA-256 `d54e39f1d09c3fe045cc6aba1ad10af78519e5846cb6493c3d36985a7143d569`）是 UTF-16 赛码表，复核九个单字样例都在；21 个 `字母_` 编码全部对应两个字符，并非正式一简单字表。`division.7z` 的 8,224 条是字根拆分，不是可直接装载的键码表。
- **易码：** [作者说明](https://yb6b.github.io/yima/easy-code/) 描述单字四二顶及 `abc;d` 词组，但站点试打是单字数据；正式词表通过作者公布的下载渠道核对。没有锁定完整词表且实测词组边界前，不开放分号词组，即使手动覆盖输入模式。
- **奕码：** [作者说明](https://yb6b.github.io/yima/grand-code/) 描述二至三码单字编码。站点试打可核对单字与模式，不代表取得正式发布表。正式版待选择并锁定同一表作为四二顶与三定的基础，并核对一简是否适用。作者 GitHub 发布页没有易码、奕码的独立标签；作者链接的网盘入口当前要求密码，未验证其文件目录。

| 作者 V20 发行附件 | 附件 SHA-256 | `ymdz.dict.yaml` 原始 Tab 数据行 | 原始一码行 |
| --- | --- | ---: | ---: |
| `Rime-20220609.7z` | `a74b74e97c74e5004fc26e24ece08b95f6c8ef1f3a9784e8afac97a579463ad9` | 8,224 | 0 |
| `rime-single.7z` | `f8353ce05029fcec14bbb8484c58cc4bb68702141b8526d72822a0fffa20cddb` | 8,260 | 1 |

计数仅检查解压后第二列，不等于读入 Rime 语法后的生效条目；例如 `import_tables`、补充词表或配置另有处理。正式引入三套表中的任意一套前，须记录精确来源、版本、单/词表摘要及数据范围，不携入无关第三方附件，并单独验收发布包及 Windows TSF、Hook 的真实按键轨迹。
