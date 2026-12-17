//! 从词库仓库下载的释义表：设置页装进用户目录的 `glossaries/`，各平台壳先找这里、再找随包的，
//! 所以下载的新版能盖过随包的旧版。

use std::path::{Path, PathBuf};

use yima_core::Language;

/// 用户目录下放下载释义表的子目录。
pub const DOWNLOADED_DIR: &str = "glossaries";

/// 某语言下载释义表的位置。优先 `.ym`；若只有旧 `.qj` 则就地转写为 `.ym` 并删除 `.qj`。
pub fn downloaded_glossary(user_dir: &Path, language: Language) -> PathBuf {
    let dir = user_dir.join(DOWNLOADED_DIR);
    let ym = dir.join(format!("glossary-{}.ym", language.code()));
    let qj = dir.join(format!("glossary-{}.qj", language.code()));
    if !ym.is_file() && qj.is_file() {
        return yima_format::upgrade_legacy_container(&qj, yima_format::Kind::Glossary);
    }
    let found = yima_format::find_compatible_file(&ym).unwrap_or(ym);
    if found == qj {
        yima_format::upgrade_legacy_container(&qj, yima_format::Kind::Glossary)
    } else {
        found
    }
}
