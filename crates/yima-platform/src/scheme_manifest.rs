//! 用户方案清单：`user/schemes/schemes.toml`（可选）。
//!
//! 通过 `[[scheme]]` 将稳定 `id` 映射到 `user/schemes/<path>`，统一指定中文显示名、类型、显隐与排序；
//! 未登记在清单中的目录/单文件仍由自动扫描兜底发现，兼顾零门槛与高可控。

use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use crate::code_schemes::is_valid_id;

/// 清单文件名，位于 `user/schemes/schemes.toml`。
pub const MANIFEST_FILE: &str = "schemes.toml";

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SchemeManifest {
    #[serde(default, rename = "scheme")]
    pub schemes: Vec<ManifestScheme>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ManifestScheme {
    /// 写入 `config.toml` 的稳定方案键。
    pub id: String,

    /// 相对 `user/schemes/` 的文件夹或单文件路径（留空默认等于 `id`）。
    #[serde(default)]
    pub path: String,

    /// 在设置页与状态栏显示的中文名（留空沿用方案自身名称）。
    #[serde(default)]
    pub name: String,

    /// 方案类型：`aux`（辅码）| `code`（形码）| `shuangpin`（双拼）| 留空自动识别。
    #[serde(default, rename = "type", alias = "kind")]
    pub kind: String,

    /// 是否在选择器中显示（缺省 `true`；设为 `false` 可隐藏对应方案）。
    #[serde(default = "default_true")]
    pub visible: bool,

    /// 排序权重（越小越靠前；未登记的方案排在登记项之后）。
    #[serde(default)]
    pub order: i32,

    /// 按优先级顺序复用的公共/分码表路径列表（相对 `user/schemes/` 或 `user/dicts/`，借鉴小小 `dicts=`）。
    #[serde(default)]
    pub dicts: Vec<String>,

    /// 按优先级顺序复用的共享反查库列表（对应 `user/reverse/<name>.ymrev`，不写则走全局自动加载池）。
    #[serde(default)]
    pub reverse: Vec<String>,

    /// 方案专属键位图路径（相对方案目录，借鉴小小 `keymap=`）。
    #[serde(default)]
    pub keymap: String,

    /// 方案级参数覆盖（借鉴小小 `overlay=`）：切到本方案时自动覆盖全局参数，切离时自动还原。
    #[serde(default)]
    pub overlay: Option<SchemeOverlay>,
}

/// 方案级局部参数覆盖（`[scheme.overlay]`）。
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct SchemeOverlay {
    pub page_size: Option<usize>,
    pub aux_code_key: Option<String>,
    pub aux_code_gather_key: Option<String>,
    pub aux_alphabet: Option<String>,
    pub select_second: Option<String>,
    pub select_third: Option<String>,
    pub auto_commit: Option<bool>,
    pub top: Option<bool>,
}

fn default_true() -> bool {
    true
}

impl ManifestScheme {
    /// 解析相对 `schemes_dir` 的安全路径，拒绝 `..` 或绝对路径穿越。
    pub fn resolve_path(&self, schemes_dir: &Path) -> Option<PathBuf> {
        let rel = match self.path.trim() {
            "" => self.id.trim(),
            p => p,
        };
        if rel.is_empty() {
            return None;
        }
        let rel_path = Path::new(rel);
        if rel_path.is_absolute()
            || rel_path.components().any(|c| {
                matches!(
                    c,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return None;
        }
        Some(schemes_dir.join(rel_path))
    }

    pub fn matches_kind(&self, expected: &str) -> bool {
        let k = self.kind.trim();
        k.is_empty() || k.eq_ignore_ascii_case(expected)
    }

    /// 按声明顺序解析 `dicts = [...]` 中的词库路径：优先相对当前方案目录，其次相对 `user/schemes/` 根目录（支持 `public/...` 公共词库复用）。
    pub fn resolve_dict_paths(&self, schemes_dir: &Path) -> Vec<PathBuf> {
        let scheme_dir = self
            .resolve_path(schemes_dir)
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| schemes_dir.join(self.id.trim()));
        let mut out = Vec::new();
        for raw in &self.dicts {
            let rel = raw.trim();
            if rel.is_empty() {
                continue;
            }
            let rel_path = Path::new(rel);
            if rel_path.is_absolute()
                || rel_path
                    .components()
                    .any(|c| matches!(c, Component::RootDir | Component::Prefix(_)))
            {
                continue;
            }
            // 允许单层 `../public/...` 指向 `schemes_dir` 同级公共目录，但禁止越出 `schemes_dir`
            let candidate = if let Some(stripped) =
                rel.strip_prefix("../").or_else(|| rel.strip_prefix("..\\"))
            {
                let sub = Path::new(stripped);
                if sub.components().any(|c| {
                    matches!(
                        c,
                        Component::ParentDir | Component::RootDir | Component::Prefix(_)
                    )
                }) {
                    continue;
                }
                schemes_dir.join(sub)
            } else if rel_path
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            {
                continue;
            } else {
                let in_scheme = scheme_dir.join(rel_path);
                if in_scheme.is_file() {
                    in_scheme
                } else {
                    schemes_dir.join(rel_path)
                }
            };
            if candidate.is_file() && !out.contains(&candidate) {
                out.push(candidate);
            }
        }
        out
    }
}

impl SchemeManifest {
    /// 读取 `schemes_dir/schemes.toml`；不存在或解析失败时返回空清单并记告警，不影响自动扫描。
    pub fn load(schemes_dir: &Path) -> Self {
        let path = schemes_dir.join(MANIFEST_FILE);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        match toml::from_str::<Self>(&text) {
            Ok(mut manifest) => {
                manifest.schemes.retain(|s| is_valid_id(s.id.trim()));
                manifest
            }
            Err(error) => {
                tracing::warn!(file = %path.display(), %error, "schemes.toml 解析失败，退回自动扫描");
                Self::default()
            }
        }
    }

    /// 查找针对指定 `id`（或 `kind` 匹配）的清单条目。
    pub fn find(&self, id: &str, kind: &str) -> Option<&ManifestScheme> {
        self.schemes
            .iter()
            .find(|s| s.id.trim() == id && s.matches_kind(kind))
    }

    /// 获取指定方案 `id` 的 `[scheme.overlay]` 参数覆盖。
    pub fn overlay_for(&self, id: &str) -> Option<&SchemeOverlay> {
        self.schemes
            .iter()
            .find(|s| s.id.trim() == id)
            .and_then(|s| s.overlay.as_ref())
    }

    /// 按清单的 `visible`、`name`、`order` 覆盖已扫描列表（稳定排序：清单项在前按 `order` 排，未登记项保持原序在后）。
    pub fn apply<T>(
        &self,
        entries: &mut Vec<T>,
        kind: &str,
        id_of: impl Fn(&T) -> &str,
        label_mut: impl Fn(&mut T) -> &mut String,
    ) {
        if self.schemes.is_empty() {
            return;
        }
        entries.retain(|entry| self.find(id_of(entry), kind).is_none_or(|m| m.visible));
        for entry in entries.iter_mut() {
            if let Some(m) = self.find(id_of(entry), kind) {
                let name = m.name.trim();
                if !name.is_empty() {
                    *label_mut(entry) = name.to_owned();
                }
            }
        }
        entries.sort_by_key(|entry| {
            self.find(id_of(entry), kind)
                .map_or((1u8, i32::MAX), |m| (0u8, m.order))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_maps_folder_overrides_chinese_name_order_and_visibility() {
        let dir = std::env::temp_dir().join(format!("yima-manifest-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let schemes_dir = dir.join("schemes");
        let p_dir = schemes_dir.join("pinyin_simp/dicts/pinyin_simp");
        std::fs::create_dir_all(&p_dir).unwrap();
        std::fs::write(
            p_dir.join("zi.dict.yaml"),
            "---\nname: zi\n...\n爱\tai;iv\t100\n",
        )
        .unwrap();
        std::fs::write(
            schemes_dir.join(MANIFEST_FILE),
            r#"
[[scheme]]
id = "my_aux"
path = "pinyin_simp"
name = "简体拼音 · 四角辅码"
kind = "aux"
order = 1
dicts = ["public/xiaonb.dict.yaml"]
keymap = "keymap.png"

[scheme.overlay]
page_size = 7
aux_code_key = ";"
aux_code_gather_key = "="
aux_alphabet = "aeiuvo"
select_second = ""

[[scheme]]
id = "pinyin_simp"
visible = false
kind = "aux"
"#,
        )
        .unwrap();

        let list = crate::aux_schemes::list(Some(&dir), None);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "my_aux");
        assert_eq!(list[0].label, "简体拼音 · 四角辅码");

        let manifest = SchemeManifest::load(&schemes_dir);
        let overlay = manifest
            .overlay_for("my_aux")
            .expect("应解析 scheme.overlay");
        assert_eq!(overlay.page_size, Some(7));
        assert_eq!(overlay.aux_code_key.as_deref(), Some(";"));
        assert_eq!(overlay.aux_code_gather_key.as_deref(), Some("="));
        assert_eq!(overlay.aux_alphabet.as_deref(), Some("aeiuvo"));
        assert_eq!(overlay.select_second.as_deref(), Some(""));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
