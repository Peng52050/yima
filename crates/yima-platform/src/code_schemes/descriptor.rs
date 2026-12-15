//! `scheme.toml`：一套形码方案的名字、码表文件与按键规则。

use serde::Deserialize;

use crate::{CodeRules, SchemeMeta};

/// 码表文件的缺省名，与 `scheme.toml` 同目录。
const DEFAULT_TABLE: &str = "table.tsv";

/// `scheme.toml` 的内容。没写的项取缺省：码表 `table.tsv`，自动上屏与顶字都开（与内置五笔一致）。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(super) struct Descriptor {
    /// 方案种类：空着或 [`super::KIND`] 是形码；`shuangpin` 与 `aux` 是双拼与辅码方案（见 [`crate::shuangpin_schemes`]、[`crate::aux_schemes`]），形码这边跳过。
    #[serde(rename = "type", alias = "kind")]
    pub kind: String,

    /// 界面与状态条上的名字；空着时用目录名。
    pub name: String,

    #[serde(flatten)]
    pub meta: SchemeMeta,

    /// 码表文件，相对方案目录。
    pub table: String,

    pub fixed3_table: Option<String>,

    pub auto_commit: bool,

    pub top: bool,

    /// 是否显式允许混合顶功与三码定长切换。
    pub toggle_ding_mode: bool,

    pub ding_42: bool,

    #[serde(flatten)]
    pub rules: CodeRules,

    /// 满码几个字母；没写按码表里最常见的编码长度算。
    pub code_length: Option<usize>,

    /// 方案声明的组词规则，目前只识别 `wubi86`；省略时不自动生成词码。
    pub phrase_rule: String,
}

impl Default for Descriptor {
    fn default() -> Self {
        Self {
            kind: String::new(),
            name: String::new(),
            meta: SchemeMeta::default(),
            table: DEFAULT_TABLE.to_owned(),
            fixed3_table: None,
            auto_commit: true,
            top: true,
            toggle_ding_mode: false,
            ding_42: false,
            rules: CodeRules::default(),
            code_length: None,
            phrase_rule: String::new(),
        }
    }
}

/// 随包单文件码表没有独立 scheme.toml，按已知 ID 读取项目声明的默认规则。
pub(super) fn packed_defaults(id: &str, bundled: bool) -> Descriptor {
    let raw = match (id, bundled) {
        ("yima", true) => include_str!("../../../../data/schemes/yima/scheme.toml"),
        ("yima_yi", true) => include_str!("../../../../data/schemes/yima_yi/scheme.toml"),
        ("yima_easy_fixed3", true) => {
            include_str!("../../../../data/schemes/yima_easy_fixed3/scheme.toml")
        }
        ("yima_easy", true) => include_str!("../../../../data/schemes/yima_easy/scheme.toml"),
        _ => return Descriptor::default(),
    };
    toml::from_str(raw).expect("随包方案描述应为有效 TOML")
}
