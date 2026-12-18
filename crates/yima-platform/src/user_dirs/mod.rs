//! 用户目录的分类布局，三个桌面平台的输入法与设置程序共用：东西按「谁产生的、从哪来的」放进各自的文件夹，根目录只留配置。
//!
//! ```text
//! <根>/config.toml        配置（Linux 按 XDG 放 ~/.config/yima/，不在这里）
//! <根>/learning/          输入法从打字里学到的：词频、造词、选词、降权、个人 n-gram、敲错表、英文词、个人释义表
//! <根>/records/           统计与记录：输入统计、生词本、面板用量、AI 用量、输入日志
//! <根>/custom/            用户自己导入、自己做的：dicts/ code_dicts/ codes/ schemes/ themes/
//! <本机>/clipboard/       逸码剪贴板（历史库与同步数据）
//! <本机>/downloads/       从逸码仓库下载的：dicts/ glossaries/ models/
//! <本机>/cache/           删了会自己重建的：词库列表缓存、更新状态
//! ```
//!
//! 「本机」在 Windows 上是 `%LOCALAPPDATA%\Yima`：`%APPDATA%` 跟着域账户漫游同步，几百 MB 的模型和缓存不该跟着跑；
//! mac 与 Linux 没有这个区分，和根是同一处。运行日志照各系统的惯例另放，不在这里。
//! 旧版本平铺在根目录的文件由 [`UserDirs::prepare`] 搬进来，见 `migrate.rs`。

mod migrate;

use std::path::{Path, PathBuf};

/// 一个用户的数据目录：`root` 放用户产生的，`local` 放下载与缓存。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserDirs {
    root: PathBuf,

    local: PathBuf,
}

impl UserDirs {
    pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
        normalize_for_compare(a) == normalize_for_compare(b)
    }

    pub fn new(root: PathBuf, local: PathBuf) -> Self {
        Self { root, local }
    }

    /// 下载与缓存也放在根下（mac、Linux）。
    pub fn at(root: PathBuf) -> Self {
        Self {
            local: root.clone(),
            root,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 学习数据：`FrequencyLearner`、个人释义表等都在这一层里写各自的文件。
    pub fn learning(&self) -> PathBuf {
        self.root.join("learning")
    }

    /// 统计与记录：输入统计、生词本、面板用量、AI 用量。
    pub fn records(&self) -> PathBuf {
        self.root.join("records")
    }

    /// 输入日志（开了才写，每次上屏一行）。
    pub fn input_log(&self) -> PathBuf {
        self.records().join("input-log.jsonl")
    }

    /// 从逸码仓库下载的东西的根：下面是 `dicts/`、`glossaries/`、`models/`，设置程序的下载按这个相对位置装。
    /// 便携模式下收敛到 `<portable>\data\`，使本地神经模型统一存放在 `<portable>\data\models\`。
    pub fn downloads(&self) -> PathBuf {
        if let Some(portable) = crate::dirs::portable_root()
            && self.root == portable.join("user")
        {
            return portable.join("data");
        }
        self.local.join("downloads")
    }

    /// 下载的附加词库。
    pub fn downloaded_dicts(&self) -> PathBuf {
        self.downloads().join("dicts")
    }

    /// 下载的本地模型，一个模型一个子目录。
    pub fn models(&self) -> PathBuf {
        self.downloads().join("models")
    }

    /// 用户自己导入、自己做的东西直接扁平放在用户根目录下（`schemes/`、`dicts/`、`themes/`、`codes/`）。
    pub fn custom(&self) -> PathBuf {
        self.root.clone()
    }

    /// 导入的拼音词库；移除的挪进它下面的 `removed/`。
    pub fn custom_dicts(&self) -> PathBuf {
        self.custom().join("dicts")
    }

    /// 附加词库从哪两处加载：导入的与下载的，同一组开关。
    pub fn extra_dict_dirs(&self) -> [PathBuf; 2] {
        [self.custom_dicts(), self.downloaded_dicts()]
    }

    /// 导入的辅码码表。
    pub fn code_tables(&self) -> PathBuf {
        self.custom().join("codes")
    }

    /// 自定义字体，放入 `.ttf`/`.otf`/`.ttc` 免系统安装直接生效。
    pub fn fonts(&self) -> PathBuf {
        self.custom().join("fonts")
    }

    /// 自定义主题，一个主题一个子目录。
    pub fn themes(&self) -> PathBuf {
        self.custom().join("themes")
    }

    /// 升级后要补下的词库（词库仓库的 id，一行一个）：老版本随包的领域词库、通用扩展词库和几张释义表新版改成下载，
    /// 老用户开着的由设置程序依次下回来、下好一个划掉一个。新装的在 [`Self::prepare`] 里写成空文件；
    /// 文件不在说明是从老版本升上来、还没算过要下哪些。
    pub fn restore_list(&self) -> PathBuf {
        self.downloads().join("restore.txt")
    }

    /// 删了会自己重建的文件。
    pub fn cache(&self) -> PathBuf {
        self.local.join("cache")
    }

    /// 逸码剪贴板的历史与同步数据：放本机目录，SQLite 库与单机记录不跟着漫游账户同步。
    pub fn clipboard(&self) -> PathBuf {
        self.local.join("clipboard")
    }

    /// 反查专用共享二进制池目录（`user/reverse/`，供各输入方案直接复用 `.ymrev`）。
    pub fn reverse(&self) -> PathBuf {
        self.custom().join("reverse")
    }

    /// 解析当前生效的自定义方案目录：
    /// `override_dir` 为空时返回本地 `user/schemes/`；非空时支持绝对路径或相对便携根目录的路径。
    /// 注：`public/`（全局符号/短语/简码/反查）与 `user/schemes/scheme.toml` 模板始终留在本地 `user/schemes/`。
    pub fn schemes_dir(&self, override_dir: &str) -> PathBuf {
        let trimmed = override_dir.trim();
        if trimmed.is_empty() {
            return self.custom().join("schemes");
        }
        let path = PathBuf::from(trimmed);
        if path.is_absolute() {
            path
        } else if let Some(portable) = crate::dirs::portable_root() {
            portable.join(path)
        } else {
            self.root.parent().unwrap_or(&self.root).join(path)
        }
    }

    /// 判断某方案目录是否位于本地 `user/schemes/` 之外（即外部只读方案源）。
    pub fn is_external_scheme_dir(&self, scheme_dir: &Path) -> bool {
        let local_schemes = normalize_for_compare(&self.custom().join("schemes"));
        let target = normalize_for_compare(scheme_dir);
        !target.starts_with(&local_schemes)
    }

    /// 返回某方案的 `build/` 编译缓存目录：
    /// 若方案位于外部目录，统一归口到本地 `user/schemes/<scheme_id>/build/`，保证外部源码目录零污染。
    pub fn scheme_build_dir(&self, scheme_id: &str, scheme_dir: &Path) -> PathBuf {
        if self.is_external_scheme_dir(scheme_dir) {
            self.custom().join("schemes").join(scheme_id).join("build")
        } else {
            scheme_dir.join("build")
        }
    }

    /// 返回保存方案 `scheme.toml` 局部覆写（如勾选词库、`independent_dict`）的目标目录：
    /// 若方案位于外部目录，局部配置同样写回本地 `user/schemes/<scheme_id>/scheme.toml`，避免改动外部文件夹。
    pub fn scheme_override_toml_dir(&self, scheme_id: &str, scheme_dir: &Path) -> PathBuf {
        if self.is_external_scheme_dir(scheme_dir) {
            self.custom().join("schemes").join(scheme_id)
        } else {
            scheme_dir.to_path_buf()
        }
    }

    /// 建好各分类目录，把旧版本平铺在根目录的文件搬进来。输入法与设置程序启动时各调一次；
    /// 两边同时跑也没事，搬过的不会再搬，出错只记日志。
    pub fn prepare(&self) {
        let fresh =
            std::fs::read_dir(&self.root).map_or(true, |mut entries| entries.next().is_none());
        for dir in [
            self.learning(),
            self.records(),
            self.custom(),
            self.custom().join("schemes"),
            self.reverse(),
            self.custom_dicts(),
            self.fonts(),
            self.themes(),
            self.downloads(),
            self.cache(),
        ] {
            if let Err(error) = std::fs::create_dir_all(&dir) {
                tracing::warn!(dir = %dir.display(), %error, "user data folder not created");
            }
        }
        migrate::run(self);
        migrate::rename_models(self);
        let sample_scheme = self.custom().join("schemes").join("scheme.toml");
        if !sample_scheme.exists() {
            let content = crate::scheme_dict_cache::rime_tree::YONG_SCHEME_TOML_TEMPLATE
                .replace("{id}", "custom")
                .replace("{name}", "自定义方案范例");
            if let Err(error) = std::fs::write(&sample_scheme, content) {
                tracing::warn!(%error, path = %sample_scheme.display(), "scheme.toml guide template not written");
            }
        }
        if fresh && let Err(error) = std::fs::write(self.restore_list(), "") {
            tracing::warn!(%error, "restore list not written");
        }
    }
}

#[cfg(test)]
mod tests;

fn normalize_for_compare(path: &Path) -> PathBuf {
    let mut existing = path.to_path_buf();
    let mut tail = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        tail.push(name.to_os_string());
        if !existing.pop() {
            break;
        }
    }
    let mut base = std::fs::canonicalize(&existing).unwrap_or(existing);
    for seg in tail.into_iter().rev() {
        base.push(seg);
    }
    #[cfg(windows)]
    {
        let s = base.to_string_lossy();
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped.to_ascii_lowercase());
        }
        return PathBuf::from(s.to_ascii_lowercase());
    }
    #[cfg(not(windows))]
    base
}
