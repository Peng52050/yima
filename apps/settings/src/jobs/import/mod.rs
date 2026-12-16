//! 导入词库、码表：选文件在界面线程（系统的文件选择窗口要在主线程开），转换放后台线程（大的 Rime 词库要转好几秒），
//! 转完叫醒窗口。拼音词库是全局资源，形码词库只写入文件选择前已选定的方案。

mod report;
mod target;
#[cfg(test)]
mod tests;

pub use report::Report;
pub use target::CodeTarget;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use bamboo_slip::{ParentWindow, Waker};
use yima_dictionary::import::{ImportedDictionary, import_code_words_with_diagnostics};
use yima_dictionary::{
    CodeBoundaries, Dictionary, DictionaryError, import, import_character_aux_code_table,
};

use crate::i18n::{tr, tr_args};
use crate::library::Kind;

/// 导入结果里每类跳过的词最多列几个。
const MAX_SKIPPED_SHOWN: usize = 5;

#[derive(Default)]
pub struct ImportJob {
    result: Arc<Mutex<Option<Report>>>,

    running: Option<Kind>,
}

impl ImportJob {
    pub fn running(&self) -> Option<Kind> {
        self.running
    }

    /// 弹出文件选择窗口；没选就算了。
    pub fn start(
        &mut self,
        kind: Kind,
        code: Option<CodeTarget>,
        parent: Option<&ParentWindow>,
        waker: Option<Waker>,
    ) -> Result<bool, String> {
        let dir = kind.user_dir().ok_or(tr("common.no_data_dir"))?;
        if kind == Kind::CodeWords && code.is_none() {
            return Err(tr("dictionaries.shape_import_unavailable").to_owned());
        }
        let base = match parent {
            Some(parent) => rfd::FileDialog::new().set_parent(parent),
            None => rfd::FileDialog::new(),
        };
        let dialog = match kind {
            Kind::Dictionary => base
                .add_filter(
                    tr("import.dictionary_files"),
                    &["tsv", "txt", "yaml", "yml", "scel", "ym", "qj", "qjz"],
                )
                .set_title(tr("dictionaries.import")),
            Kind::CodeWords => base
                .add_filter(
                    tr("import.dictionary_files"),
                    &["tsv", "txt", "yaml", "yml"],
                )
                .set_title(tr("dictionaries.shape_import")),
            Kind::CodeTable => base
                .add_filter(
                    tr("import.code_table_files"),
                    &["yaml", "yml", "txt", "tsv", "ym", "qj"],
                )
                .set_title(tr("input.import_code_table")),
        };
        let Some(sources) = dialog
            .add_filter(tr("import.all_files"), &["*"])
            .pick_files()
        else {
            return Ok(false);
        };
        self.running = Some(kind);
        let result = Arc::clone(&self.result);
        std::thread::spawn(move || {
            let report = run(kind, &sources, &dir, code.as_ref());
            if let Ok(mut slot) = result.lock() {
                *slot = Some(report);
            }
            if let Some(waker) = waker {
                waker.wake();
            }
        });
        Ok(true)
    }

    pub fn finish(&mut self) -> Option<Report> {
        let report = self.result.lock().ok()?.take()?;
        self.running = None;
        Some(report)
    }
}

fn run(kind: Kind, sources: &[PathBuf], dir: &Path, code: Option<&CodeTarget>) -> Report {
    let mut imported = Vec::new();
    let mut lines = Vec::new();
    // 无读音词表按随包词库派生读音：只在词库这一路用得上，也只在这一路读一次
    let references = (kind == Kind::Dictionary).then(crate::library::reference_dictionaries);
    let borrowed: Vec<&Dictionary> = references.iter().flatten().collect();
    for source in sources {
        let file = source.file_name().map_or_else(
            || source.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let outcome = match kind {
            Kind::Dictionary => import::import_dictionary(source, dir, &borrowed).map(|done| {
                let line = dictionary_line(&done);
                (done.imported.path, line)
            }),
            Kind::CodeWords => {
                let Some(code) = code else {
                    lines.push(tr("dictionaries.shape_import_unavailable").to_owned());
                    break;
                };
                import_shape_words(source, dir, code)
            }
            Kind::CodeTable => import_character_aux_code_table(source, dir).map(|done| {
                let report = done.report;
                (
                    done.path,
                    tr_args(
                        "import.code_table_report",
                        &[
                            ("name", &done.name),
                            ("read", &report.read),
                            ("with_code", &report.with_code),
                            ("no_code", &report.no_code),
                            ("skipped", &report.skipped),
                            ("characters", &report.characters),
                            ("character_codes", &report.character_codes),
                            ("non_character", &report.non_character_entries),
                            ("duplicates", &report.duplicate_entries),
                        ],
                    ),
                )
            }),
        };
        match outcome {
            Ok((path, line)) => {
                if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
                    imported.push(stem.to_owned());
                }
                lines.push(line);
            }
            Err(DictionaryError::CodeWords) => {
                lines.push(tr_args("import.choose_shape", &[("file", &file)]));
            }
            Err(DictionaryError::SpacedShapeCode) => {
                lines.push(tr_args("import.choose_pinyin", &[("file", &file)]));
            }
            Err(DictionaryError::ShapeDictionaryScopeConflict) => {
                lines.push(tr_args("import.other_shape", &[("file", &file)]));
            }
            Err(DictionaryError::NoCodeEntries) => {
                lines.push(tr_args("import.no_codes", &[("file", &file)]));
            }
            Err(DictionaryError::NoWordEntries) => {
                lines.push(tr_args("import.no_words", &[("file", &file)]));
            }
            Err(DictionaryError::Corrupt(_) | DictionaryError::Line { .. })
                if kind != Kind::CodeTable =>
            {
                tracing::warn!(source = %source.display(), "dictionary import rejected: invalid format");
                lines.push(tr_args("import.bad_format", &[("file", &file)]));
            }
            Err(error) => {
                tracing::warn!(source = %source.display(), %error, "dictionary import failed");
                lines.push(tr_args(
                    "import.failed",
                    &[("file", &file), ("error", &error)],
                ));
            }
        }
    }
    Report {
        kind,
        imported,
        lines,
    }
}

fn import_shape_words(
    source: &Path,
    words_dir: &Path,
    code: &CodeTarget,
) -> Result<(PathBuf, String), DictionaryError> {
    let (done, report) = import_code_words_with_diagnostics(source, words_dir, &code.id)?;
    let mut line = tr_args(
        "import.merged",
        &[
            ("name", &done.name),
            ("n", &done.entries),
            ("code", &code.label),
        ],
    );
    line.push('\n');
    line.push_str(&tr_args(
        "import.shape_mnemonic_hint",
        &[("code", &code.label)],
    ));
    let grouping = tr_args("import.code_homographs", &[("n", &report.same_code_groups)]);
    let boundaries = match report.boundaries {
        CodeBoundaries::Unique => tr("import.code_boundary_unique").to_owned(),
        CodeBoundaries::Unverified => tr("import.code_boundary_unverified").to_owned(),
        CodeBoundaries::Ambiguous { keys, left, right } => tr_args(
            "import.code_boundary_ambiguous",
            &[
                ("keys", &keys),
                ("left", &left.join("｜")),
                ("right", &right.join("｜")),
            ],
        ),
    };
    line.push_str(&format!("\n{grouping}\n{boundaries}"));
    if let Some(backup) = report.backup {
        line.push('\n');
        line.push_str(&tr_args(
            "import.code_words_backup",
            &[("path", &backup.display())],
        ));
    }
    Ok((done.path, line))
}

/// 词库导入的结果行：无读音词表附上跳过的条数与几个词，普通词库只写条数。
fn dictionary_line(done: &ImportedDictionary) -> String {
    let imported = &done.imported;
    let mut line = tr_args(
        "import.imported",
        &[("name", &imported.name), ("n", &imported.entries)],
    );
    let Some(report) = &done.report else {
        return line;
    };
    if report.unknown.is_empty() {
        return line;
    }
    let shown: Vec<&str> = report
        .unknown
        .iter()
        .take(MAX_SKIPPED_SHOWN)
        .map(String::as_str)
        .collect();
    line.push_str(&tr_args(
        "import.skipped",
        &[
            ("n", &report.unknown.len()),
            ("words", &shown.join(tr("common.list_separator"))),
            (
                "more",
                &if report.unknown.len() > MAX_SKIPPED_SHOWN {
                    "…"
                } else {
                    ""
                },
            ),
        ],
    ));
    line
}
