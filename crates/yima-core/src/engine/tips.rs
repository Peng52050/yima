//! 超级 Tips（Super Tips）：兼容万象 `tips_show.txt` / YAML / TSV 并编译为 `user/schemes/tips.ymtip`，
//! 在组句或候选展示时于独立提示条展示，并支持配置快捷键一键快捷上屏。

use std::collections::BTreeMap;
use std::path::Path;

use super::Engine;

/// Super Tips 编译后二进制文件名（存放在 `user/schemes/tips.ymtip`）。
pub const TIPS_BIN_FILE: &str = "tips.ymtip";
const TIPS_BIN_MAGIC: &[u8; 8] = b"YMTIP001";

/// 键值映射提示表。
#[derive(Debug, Clone, Default)]
pub struct TipsTable {
    entries: BTreeMap<String, String>,
}

impl TipsTable {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 解析万象 `tips_show.txt` / TSV / 扁平 YAML 提示文件。
    pub fn parse(source: &str) -> Self {
        let mut entries = BTreeMap::new();
        let text = source.strip_prefix('\u{feff}').unwrap_or(source);
        for raw_line in text.lines() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty()
                || trimmed.starts_with('#')
                || trimmed == "---"
                || trimmed == "..."
                || trimmed == "tips:"
            {
                continue;
            }
            let line = trimmed.strip_prefix("- ").unwrap_or(trimmed).trim_start();
            let parsed = if let Some((k, v)) = line.split_once('\t') {
                Some((k, v))
            } else if let Some((k, v)) = line.split_once(':') {
                let k_trim = k.trim();
                let v_trim = v.trim();
                (!k_trim.is_empty() && !v_trim.is_empty()).then_some((k_trim, v_trim))
            } else {
                None
            };
            let Some((raw_key, raw_val)) = parsed else {
                continue;
            };
            let key = unquote(raw_key).trim().to_owned();
            let val = unquote(raw_val).trim().replace("\\n", " | ");
            if !key.is_empty() && !val.is_empty() {
                entries.insert(key, val);
            }
        }
        Self { entries }
    }

    pub fn lookup(&self, key: &str) -> Option<&str> {
        let key = key.trim();
        (!key.is_empty())
            .then(|| self.entries.get(key).map(String::as_str))
            .flatten()
    }

    /// 返回 `schemes_dir`（含 `public/`）下 Tips 相关源文件的轻量元数据摘要，供部署与重载判重。
    pub fn dir_stamp(schemes_dir: &Path) -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let mut hasher = DefaultHasher::new();
        let public_dir = schemes_dir.join("public");
        for base in [&public_dir, schemes_dir] {
            for name in [TIPS_BIN_FILE, "tips_show.txt", "tips.yaml", "tips.yml", "tips.txt"] {
                if let Ok(meta) = std::fs::metadata(base.join(name)) {
                    base.hash(&mut hasher);
                    name.hash(&mut hasher);
                    meta.len().hash(&mut hasher);
                    meta.modified().ok().hash(&mut hasher);
                }
            }
        }
        hasher.finish()
    }

    pub fn load_dir(schemes_dir: &Path) -> Self {
        let public_dir = schemes_dir.join("public");
        for base in [&public_dir, schemes_dir] {
            let bin = base.join(TIPS_BIN_FILE);
            if let Some(table) = Self::load_bin(&bin) {
                return table;
            }
            for name in ["tips_show.txt", "tips.yaml", "tips.yml", "tips.txt"] {
                let candidate = base.join(name);
                if let Ok(text) = std::fs::read_to_string(&candidate) {
                    let parsed = Self::parse(&text);
                    if !parsed.is_empty() {
                        return parsed;
                    }
                }
            }
        }
        Self::default()
    }

    pub fn save_bin(&self, dst: &Path) -> Result<(), String> {
        let count =
            u32::try_from(self.entries.len()).map_err(|_| "Tips 条目数量超出上限".to_owned())?;
        let mut buf = Vec::with_capacity(12 + self.entries.len() * 32);
        buf.extend_from_slice(TIPS_BIN_MAGIC);
        buf.extend_from_slice(&count.to_le_bytes());
        for (k, v) in &self.entries {
            let kb = k.as_bytes();
            let vb = v.as_bytes();
            let klen = u16::try_from(kb.len()).map_err(|_| format!("Tips 键过长：{k}"))?;
            let vlen = u16::try_from(vb.len()).map_err(|_| format!("Tips 值过长（键 {k}）"))?;
            buf.extend_from_slice(&klen.to_le_bytes());
            buf.extend_from_slice(kb);
            buf.extend_from_slice(&vlen.to_le_bytes());
            buf.extend_from_slice(vb);
        }
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let tmp = dst.with_extension("ymtip.tmp");
        std::fs::write(&tmp, &buf).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, dst).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.to_string()
        })
    }

    pub fn load_bin(path: &Path) -> Option<Self> {
        const MAX_TIPS_BIN_BYTES: u64 = 16 * 1024 * 1024;
        if std::fs::metadata(path).ok()?.len() > MAX_TIPS_BIN_BYTES {
            return None;
        }
        let bytes = std::fs::read(path).ok()?;
        if bytes.len() < 12 || &bytes[..8] != TIPS_BIN_MAGIC {
            return None;
        }
        let mut pos = 8usize;
        let count = u32::from_le_bytes(bytes[pos..pos + 4].try_into().ok()?) as usize;
        pos += 4;
        let mut entries = BTreeMap::new();
        for _ in 0..count {
            if pos + 2 > bytes.len() {
                return None;
            }
            let klen = u16::from_le_bytes(bytes[pos..pos + 2].try_into().ok()?) as usize;
            pos += 2;
            if pos + klen + 2 > bytes.len() {
                return None;
            }
            let key = std::str::from_utf8(&bytes[pos..pos + klen])
                .ok()?
                .to_owned();
            pos += klen;
            let vlen = u16::from_le_bytes(bytes[pos..pos + 2].try_into().ok()?) as usize;
            pos += 2;
            if pos + vlen > bytes.len() {
                return None;
            }
            let val = std::str::from_utf8(&bytes[pos..pos + vlen])
                .ok()?
                .to_owned();
            pos += vlen;
            entries.insert(key, val);
        }
        Some(Self { entries })
    }
}

fn unquote(s: &str) -> &str {
    let s = s.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

/// 将用户选择的万象 `tips_show.txt` / YAML / TSV 编译为二进制 `.ymtip` 文件。
pub fn compile_tips_to_bin(src: &Path, dst: &Path) -> Result<usize, String> {
    let text = std::fs::read_to_string(src).map_err(|e| format!("读取失败：{e}"))?;
    let table = TipsTable::parse(&text);
    if table.is_empty() {
        return Err("文件中未解析到任何有效 Tips 条目".to_owned());
    }
    let count = table.len();
    table.save_bin(dst)?;
    Ok(count)
}

impl Engine {
    /// 从 `user/schemes/` 加载 `tips.ymtip`（回退 `tips_show.txt` / `tips.yaml`）。
    pub fn with_tips_dir(mut self, schemes_dir: &Path) -> Self {
        self.tips = TipsTable::load_dir(schemes_dir);
        self
    }

    pub fn reload_tips_dir(&mut self, schemes_dir: &Path) {
        self.tips = TipsTable::load_dir(schemes_dir);
    }

    pub fn set_tips_table(&mut self, table: TipsTable) {
        self.tips = table;
    }

    pub fn set_tips_enabled(&mut self, enabled: bool) {
        self.tips_enabled = enabled;
    }

    pub fn tips_enabled(&self) -> bool {
        self.tips_enabled
    }

    pub fn toggle_tips(&mut self) -> bool {
        self.tips_enabled = !self.tips_enabled;
        self.tips_enabled
    }

    /// 按当前输入编码或首选候选查找激活的 Super Tips 文本。
    pub fn current_tip(&self, lead_candidate: Option<&str>) -> Option<&str> {
        if !self.tips_enabled || self.tips.is_empty() {
            return None;
        }
        let scope = self.composition.scope();
        if let Some(tip) = self.tips.lookup(scope) {
            return Some(tip);
        }
        lead_candidate.and_then(|cand| self.tips.lookup(cand))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wanxiang_tips_formats_and_roundtrips_ymtip_bin() {
        let sample = "\
# Wanxiang super tips
---
tips:
sj\t{时间}
rq: \"今天：{日期}\"
\"你好\": '👋 Hi'
- help\t帮助文档\\n第二行
";
        let table = TipsTable::parse(sample);
        assert_eq!(table.len(), 4);
        assert_eq!(table.lookup("sj"), Some("{时间}"));
        assert_eq!(table.lookup("rq"), Some("今天：{日期}"));
        assert_eq!(table.lookup("你好"), Some("👋 Hi"));
        assert_eq!(table.lookup("help"), Some("帮助文档 | 第二行"));

        let temp =
            std::env::temp_dir().join(format!("yima_tips_test_{}.ymtip", std::process::id()));
        table.save_bin(&temp).unwrap();
        let loaded = TipsTable::load_bin(&temp).unwrap();
        assert_eq!(loaded.lookup("sj"), Some("{时间}"));
        assert_eq!(loaded.lookup("你好"), Some("👋 Hi"));
        let _ = std::fs::remove_file(&temp);
    }
}
