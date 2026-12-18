//! 主题库：内置主题加用户主题目录里的主题，设置界面列出的就是它。
//!
//! 用户主题放在 `<主题目录>/<id>/theme.json`（主题目录由壳给，在配置目录下的 `themes/`）。目录名必须等于 `meta.id`；
//! 不能与内置主题重名（想改内置主题就 `extends` 它、换个 id），外观词 `system` / `light` / `dark` 也不能当 id。
//! 读不进来的主题跳过并记警告，不影响其他主题。
//!
//! 热加载：壳在已有的每秒检查里调 [`ThemeLibrary::refresh`]，目录里 `theme.json` 与显示面文件的增删改（按修改时间与大小）会重读。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use super::Theme;
use super::skin_toml::SKIN_FILE;
use super::surface_files::{SURFACE_FILES, THEME_FILE};

/// 外观的写法，不能当主题 id（旧配置里 `theme` 写的是它们）。
const RESERVED_IDS: [&str; 3] = ["system", "light", "dark"];

/// 轻量主题索引项（只读主题 ID/名称与明暗元数据，不预先加载各视图层的 SVG 资源）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeMeta {
    pub id: String,
    pub name: String,
    pub locked_dark: Option<bool>,
    pub is_user: bool,
}

/// 轻量主题元数据清单：避免启动设置时一次性长期驻留 148+ 套外部皮肤的完整像素/矢量资产。
#[derive(Debug, Clone, Default)]
pub struct ThemeIndex {
    entries: Vec<ThemeMeta>,
}

impl ThemeIndex {
    pub fn load(dir: Option<&Path>) -> Self {
        let mut entries: Vec<ThemeMeta> = Theme::builtins()
            .iter()
            .map(|t| ThemeMeta {
                id: t.id().to_owned(),
                name: t.name().to_owned(),
                locked_dark: t.locked_dark(),
                is_user: false,
            })
            .collect();
        if let Some(dir) = dir {
            let mut user_entries = Vec::new();
            for (name, path) in theme_dirs(dir) {
                let theme = if path.join(THEME_FILE).is_file() {
                    Theme::from_dir(&path, false)
                } else if path.join(SKIN_FILE).is_file() {
                    Theme::from_skin_toml_dir(&path, &name, false)
                } else {
                    continue;
                };
                if let Ok(t) = theme
                    && t.id() == name
                    && ThemeLibrary::validate_user_id(t.id()).is_ok()
                {
                    user_entries.push(ThemeMeta {
                        id: t.id().to_owned(),
                        name: t.name().to_owned(),
                        locked_dark: t.locked_dark(),
                        is_user: true,
                    });
                }
            }
            user_entries.sort_by(|a, b| natural_cmp(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
            entries.extend(user_entries);
        }
        Self { entries }
    }

    pub fn entries(&self) -> &[ThemeMeta] {
        &self.entries
    }
}

pub struct ThemeLibrary {
    /// 内置主题在前、用户主题按 id 排在后，都是浅色那一份。
    themes: Vec<Theme>,

    /// 用户主题目录；`None` 只有内置主题。
    dir: Option<PathBuf>,

    /// 上次读目录时的戳，见 [`Self::stamp`]。
    stamp: u64,
}

impl ThemeLibrary {
    /// 读内置主题与 `dir` 里的用户主题（用户主题按显示名自然序排列）。目录不存在就只有内置主题。
    pub fn load(dir: Option<&Path>) -> Self {
        let stamp = dir.map_or(0, Self::stamp);
        let mut themes = Theme::builtins().to_vec();
        if let Some(dir) = dir {
            let mut user = read_user_themes(dir);
            user.sort_by(|a, b| natural_cmp(a.name(), b.name()).then_with(|| a.id().cmp(b.id())));
            themes.extend(user);
        }
        Self {
            themes,
            dir: dir.map(Path::to_path_buf),
            stamp,
        }
    }

    /// 按 id 取单个主题并换成对应外观：内置主题零磁盘扫描，用户主题只读目标子目录；找不到时退回缺省主题。
    pub fn resolve_one(dir: Option<&Path>, id: &str, dark: bool) -> Theme {
        if let Some(builtin) = Theme::builtin(id, dark) {
            return builtin;
        }
        if let Some(dir) = dir
            && Self::validate_user_id(id).is_ok()
        {
            let path = dir.join(id);
            if path.is_dir() {
                let theme_file = path.join(THEME_FILE);
                let skin_file = path.join(SKIN_FILE);
                let loaded = if theme_file.is_file() {
                    Some(Theme::from_dir(&path, dark))
                } else if skin_file.is_file() {
                    Some(Theme::from_skin_toml_dir(&path, id, dark))
                } else {
                    None
                };
                if let Some(Ok(theme)) = loaded
                    && theme.id() == id
                {
                    return theme;
                }
            }
        }
        tracing::warn!(id, "没有这个主题，用缺省主题");
        Theme::light().with_dark(dark)
    }

    /// 全部主题（浅色），内置在前。
    pub fn themes(&self) -> &[Theme] {
        &self.themes
    }

    /// 按 id 取主题并换成对应外观；没有这个 id 时退回缺省主题并记警告。
    pub fn resolve(&self, id: &str, dark: bool) -> Theme {
        match self.themes.iter().find(|theme| theme.id() == id) {
            Some(theme) => theme.with_dark(dark),
            None => {
                tracing::warn!(id, "没有这个主题，用缺省主题");
                Theme::light().with_dark(dark)
            }
        }
    }

    /// 用户主题目录有变化就重读，返回是否重读了。
    pub fn refresh(&mut self) -> bool {
        let Some(dir) = &self.dir else {
            return false;
        };
        let stamp = Self::stamp(dir);
        if stamp == self.stamp {
            return false;
        }
        *self = Self::load(Some(&dir.clone()));
        true
    }

    /// 校验用户主题 id 是否合法：非空、仅含小写字母/数字/连字符/下划线、不与外观词或内置主题冲突。
    pub fn validate_user_id(id: &str) -> Result<(), &'static str> {
        if id.is_empty()
            || id.len() > 64
            || !id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        {
            return Err("主题 id 只能包含小写字母、数字、连字符或下划线");
        }
        let windows_device = matches!(id, "con" | "prn" | "aux" | "nul")
            || id
                .strip_prefix("com")
                .or_else(|| id.strip_prefix("lpt"))
                .is_some_and(|suffix| matches!(suffix.as_bytes(), [b'1'..=b'9']));
        if windows_device {
            return Err("保留的设备名不能当主题 id");
        }
        if RESERVED_IDS.contains(&id) {
            return Err("外观词不能当主题 id");
        }
        if Theme::builtin(id, false).is_some() {
            return Err("与内置主题重名");
        }
        Ok(())
    }

    /// 目录戳：各主题子目录名与 `theme.json` 的修改时间、大小合成一个数，任何一个变了它就变。
    /// 只 `stat` 不读内容，每秒查一次的开销可以忽略。
    pub fn stamp(dir: &Path) -> u64 {
        let mut hasher = DefaultHasher::new();
        for (name, path) in theme_dirs(dir) {
            name.hash(&mut hasher);
            let surfaces = SURFACE_FILES.iter().map(|(file, _)| *file);
            for file in [THEME_FILE, SKIN_FILE].into_iter().chain(surfaces) {
                if let Ok(meta) = std::fs::metadata(path.join(file)) {
                    file.hash(&mut hasher);
                    meta.len().hash(&mut hasher);
                    meta.modified().ok().hash(&mut hasher);
                }
            }
        }
        hasher.finish()
    }
}

/// 主题目录下的子目录（名字、路径），按名字排序。
fn theme_dirs(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        .collect();
    dirs.sort();
    dirs
}

/// 读用户主题，读不进来或不合规矩的跳过并记警告。
fn read_user_themes(dir: &Path) -> Vec<Theme> {
    let mut themes = Vec::new();
    for (name, path) in theme_dirs(dir) {
        let file = path.join(THEME_FILE);
        let skin = path.join(SKIN_FILE);
        let (loaded, source_path) = if file.is_file() {
            (Theme::from_dir(&path, false), file)
        } else if skin.is_file() {
            (Theme::from_skin_toml_dir(&path, &name, false), skin)
        } else {
            continue;
        };
        let theme = match loaded {
            Ok(theme) => theme,
            Err(error) => {
                tracing::warn!(path = %source_path.display(), %error, "用户主题读不进来，跳过");
                continue;
            }
        };
        let problem = if theme.id() != name {
            Some("meta.id 与目录名不一致")
        } else {
            ThemeLibrary::validate_user_id(theme.id()).err()
        };
        match problem {
            Some(problem) => {
                tracing::warn!(path = %source_path.display(), id = theme.id(), "用户主题{problem}，跳过");
            }
            None => themes.push(theme),
        }
    }
    themes
}

/// 按显示名自然序比较（数字段按数值比较，其余忽略 ASCII 大小写，使 148+ 套主题有序排列）。
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut ia, mut ib) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ia.peek().copied(), ib.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(ca), Some(cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let mut na = 0u64;
                while let Some(d) = ia.peek().and_then(|c| c.to_digit(10)) {
                    na = na.saturating_mul(10).saturating_add(u64::from(d));
                    ia.next();
                }
                let mut nb = 0u64;
                while let Some(d) = ib.peek().and_then(|c| c.to_digit(10)) {
                    nb = nb.saturating_mul(10).saturating_add(u64::from(d));
                    ib.next();
                }
                let ord = na.cmp(&nb);
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            (Some(ca), Some(cb)) => {
                let ord = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
                ia.next();
                ib.next();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_theme(dir: &Path, name: &str, id: &str) {
        let path = dir.join(name);
        std::fs::create_dir_all(&path).unwrap();
        let json = format!(
            r##"{{ "extends": "yima", "meta": {{ "id": "{id}", "name": "{id} 主题" }},
                "variables": {{ "accent": "#ff0000" }} }}"##
        );
        std::fs::write(path.join(THEME_FILE), json).unwrap();
    }

    #[test]
    fn loads_user_themes_after_builtins_and_skips_bad_ones() {
        let dir = std::env::temp_dir().join("yima-theme-library-test");
        let _ = std::fs::remove_dir_all(&dir);
        write_theme(&dir, "peach", "peach");
        write_theme(&dir, "mismatch", "other");
        write_theme(&dir, "wechat", "wechat");
        write_theme(&dir, "dark", "dark");
        std::fs::create_dir_all(dir.join("broken")).unwrap();
        std::fs::write(dir.join("broken").join(THEME_FILE), "{").unwrap();

        let mut library = ThemeLibrary::load(Some(&dir));
        let ids: Vec<&str> = library.themes().iter().map(Theme::id).collect();
        let builtin = Theme::builtins().len();
        assert_eq!(ids.len(), builtin + 1);
        assert_eq!(ids[builtin], "peach");
        assert_eq!(library.resolve("peach", true).id(), "peach");
        assert_eq!(library.resolve("nope", false).id(), "zhiyi");
        assert!(!library.refresh());

        std::fs::write(dir.join("peach").join("status.json"), r#"{ "radius": 2 }"#).unwrap();
        assert!(library.refresh());

        write_theme(&dir, "maple", "maple");
        assert!(library.refresh());
        assert!(library.themes().iter().any(|theme| theme.id() == "maple"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
