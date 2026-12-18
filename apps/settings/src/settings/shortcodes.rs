//! 简码导入与撤销只针对已确认的当前方案。
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, TryRecvError};

use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
use yima_core::{ImportPreview, ShortcodeColumns, ShortcodeStamp, ShortcodeTable};

use super::Settings;
use crate::i18n::{tr, tr_args};
use crate::message::ShortcodeImportChoice;

const MAX_SOURCE: u64 = 16 * 1024 * 1024;

pub(super) struct ShortcodeJob(mpsc::Receiver<Result<ImportStep, String>>);

pub(super) struct ImportTarget {
    root: PathBuf,
    scope: String,
    name: String,
    config: PathBuf,
}

pub(super) struct PreparedImport {
    target: ImportTarget,
    preview: ImportPreview,
    baseline: Option<ShortcodeStamp>,
    note: String,
}

enum ImportStep {
    Prompt(ImportPrompt),
    Saved(String),
}

pub(super) enum ImportPrompt {
    Columns(ImportTarget, String, String),
    Confirm(Box<PreparedImport>),
}

impl ImportTarget {
    fn prepare(self, text: String, columns: ShortcodeColumns) -> Result<ImportStep, String> {
        let preview = if columns == ShortcodeColumns::Auto {
            match ShortcodeTable::preview_import_auto(&text) {
                Ok(preview) => preview,
                Err(count) => {
                    let note = tr_args(
                        "shortcodes.choose_columns",
                        &[("count", &count), ("name", &self.name)],
                    );
                    return Ok(ImportStep::Prompt(ImportPrompt::Columns(self, text, note)));
                }
            }
        } else {
            ShortcodeTable::preview_import(&text, columns)
        };
        let split = yima_core::split_semicolon_and_shortcodes(&text);
        if preview.table.is_empty() {
            if split.semicolon_count > 0 {
                return Err(tr_args(
                    "shortcodes.only_semicolon_hint",
                    &[("n", &split.semicolon_count)],
                ));
            }
            return Err(tr("shortcodes.no_entries").to_owned());
        }
        let file_name = if self.scope.eq_ignore_ascii_case(yima_core::SYMBOLS_SHARED_DIR) {
            "public_simp.source".to_owned()
        } else {
            format!("{}_simp.source", self.scope)
        };
        let target = if self.scope.eq_ignore_ascii_case(yima_core::SYMBOLS_SHARED_DIR) {
            self.root.join(&self.scope).join(file_name)
        } else {
            self.root.join(&self.scope).join("build").join(file_name)
        };
        let examples = preview.table.preview(8);
        let baseline =
            ShortcodeTable::source_stamp(&self.root, &self.scope).map_err(|e| e.to_string())?;
        let current = ShortcodeTable::existing_count(&self.root, &self.scope);
        let mut note = tr_args(
            "shortcodes.preview",
            &[
                ("name", &self.name),
                ("id", &self.scope),
                ("path", &target.display()),
                ("current", &current),
                ("count", &preview.table.len()),
                ("duplicates", &preview.duplicates),
                ("invalid", &preview.invalid),
                ("examples", &examples),
            ],
        );
        if split.semicolon_count > 0 {
            note.push('\n');
            note.push_str(&tr_args(
                "shortcodes.mixed_semicolon_hint",
                &[("n", &split.semicolon_count)],
            ));
        }
        Ok(ImportStep::Prompt(ImportPrompt::Confirm(Box::new(
            PreparedImport {
                target: self,
                preview,
                baseline,
                note,
            },
        ))))
    }
}

impl PreparedImport {
    fn commit(self, merge: bool) -> Result<ImportStep, String> {
        let target = self.target;
        same_shortcode_target(&target.config, &target.scope)?;
        if self.baseline
            != ShortcodeTable::source_stamp(&target.root, &target.scope)
                .map_err(|e| e.to_string())?
        {
            return Err(tr("shortcodes.changed_source").to_owned());
        }
        let n = ShortcodeTable::import_previewed(
            &target.root,
            &target.scope,
            self.preview.table,
            merge,
        )
        .map_err(|e| e.to_string())?;
        Ok(ImportStep::Saved(tr_args(
            "shortcodes.saved",
            &[("name", &target.name), ("count", &n)],
        )))
    }
}

fn same_shortcode_target(path: &Path, scope: &str) -> Result<(), String> {
    if scope == yima_core::SYMBOLS_SHARED_DIR {
        return Ok(());
    }
    let current = yima_platform::Config::load(path).map_err(|e| e.to_string())?;
    if current.shortcode_scope() != scope {
        return Err(tr("shortcodes.changed_scope").to_owned());
    }
    Ok(())
}

fn read_import(path: &Path) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_SOURCE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_SOURCE {
        return Err(tr("shortcodes.too_large").to_owned());
    }
    String::from_utf8(bytes).map_err(|e| e.utf8_error().to_string())
}

impl Settings {
    pub(crate) fn shortcode_name(&self, scope: &str) -> String {
        if scope == yima_core::SYMBOLS_SHARED_DIR {
            return tr("common.scope_global").to_owned();
        }
        self.library
            .code_schemes
            .iter()
            .find(|entry| entry.id == scope)
            .map(|entry| entry.label.clone())
            .or_else(|| {
                self.library
                    .shuangpin_schemes
                    .iter()
                    .find(|entry| entry.id == scope)
                    .map(|entry| entry.label.clone())
            })
            .unwrap_or_else(|| {
                let scheme = self.config.general.scheme();
                if scheme.key() == scope {
                    scheme.label().to_owned()
                } else {
                    scope.to_owned()
                }
            })
    }

    pub(crate) fn shortcode_import_busy(&self) -> bool {
        self.shortcode_job.is_some()
    }

    pub(crate) fn shortcode_import_prompt(&self) -> Option<(&str, bool)> {
        match self.shortcode_prompt.as_ref()? {
            ImportPrompt::Columns(_, _, note) => Some((note, true)),
            ImportPrompt::Confirm(preview) => Some((&preview.note, false)),
        }
    }

    pub(super) fn import_shortcodes(&mut self) {
        if self.shortcode_import_busy() || self.shortcode_prompt.is_some() {
            return;
        }
        let (root, scope) = match self.shortcode_target() {
            Ok(target) => target,
            Err(error) => {
                self.show_shortcode_result(Err(error));
                return;
            }
        };
        let target = ImportTarget {
            name: self.shortcode_name(&scope),
            config: self.path.clone(),
            root,
            scope,
        };
        let Some(path) = self
            .file_dialog()
            .set_title(tr("shortcodes.import"))
            .add_filter(
                tr("shortcodes.files"),
                &["txt", "tsv", "yaml", "yml", "source", "previous"],
            )
            .pick_file()
        else {
            return;
        };
        self.run_shortcode_job(move || target.prepare(read_import(&path)?, ShortcodeColumns::Auto));
    }

    fn run_shortcode_job(
        &mut self,
        work: impl FnOnce() -> Result<ImportStep, String> + Send + 'static,
    ) {
        let waker = self.waker.clone();
        let (send, receive) = mpsc::channel();
        match std::thread::Builder::new()
            .name("yima-shortcodes-import".to_owned())
            .spawn(move || {
                // 先关闭发送端再唤醒；worker 异常时设置页也能离开忙碌态。
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                    .unwrap_or_else(|_| Err(tr("shortcodes.import_failed").to_owned()));
                let _ = send.send(result);
                drop(send);
                if let Some(waker) = waker {
                    waker.wake();
                }
            }) {
            Ok(_) => self.shortcode_job = Some(ShortcodeJob(receive)),
            Err(error) => self.show_shortcode_result(Err(error.to_string())),
        }
    }

    pub(super) fn finish_shortcode_job(&mut self) -> bool {
        let Some(job) = &self.shortcode_job else {
            return false;
        };
        let result = match job.0.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(tr("shortcodes.import_failed").to_owned()),
        };
        self.shortcode_job = None;
        match result {
            Err(error) => self.show_shortcode_result(Err(error)),
            Ok(ImportStep::Saved(text)) => self.show_shortcode_result(Ok(Some(text))),
            Ok(ImportStep::Prompt(prompt)) => self.shortcode_prompt = Some(prompt),
        }
        true
    }

    pub(super) fn choose_shortcode_import(&mut self, choice: ShortcodeImportChoice) {
        use ShortcodeImportChoice::{Cancel, CodeFirst, Merge, Replace, WordFirst};

        if self.shortcode_import_busy() {
            return;
        }
        match (self.shortcode_prompt.take(), choice) {
            (Some(ImportPrompt::Columns(target, text, _)), CodeFirst | WordFirst) => {
                let columns = match choice {
                    CodeFirst => ShortcodeColumns::CodeFirst,
                    _ => ShortcodeColumns::WordFirst,
                };
                self.run_shortcode_job(move || target.prepare(text, columns));
            }
            (Some(ImportPrompt::Confirm(preview)), Merge | Replace) => {
                self.run_shortcode_job(move || preview.commit(matches!(choice, Merge)));
            }
            (_, Cancel) => {}
            (prompt, _) => self.shortcode_prompt = prompt,
        }
    }

    pub(super) fn shortcode_target(&self) -> Result<(PathBuf, String), String> {
        let scope = if self.shortcode_global {
            yima_core::SYMBOLS_SHARED_DIR.to_owned()
        } else {
            self.config.shortcode_scope()
        };
        if !ShortcodeTable::valid_scope(&scope) {
            return Err(tr("shortcodes.invalid_scope").to_owned());
        }
        let user =
            crate::system::paths::user_dir().ok_or_else(|| tr("common.no_data_dir").to_owned())?;
        Ok((user.join("schemes"), scope))
    }

    pub(super) fn undo_shortcodes(&mut self) {
        if self.shortcode_import_busy() || self.shortcode_prompt.is_some() {
            return;
        }
        let result = (|| -> Result<Option<String>, String> {
            let (root, scope) = self.shortcode_target()?;
            let name = self.shortcode_name(&scope);
            let Some(generation) =
                ShortcodeTable::undo_generation(&root, &scope).map_err(|e| e.to_string())?
            else {
                return Err(tr("shortcodes.no_backup").to_owned());
            };
            let note = tr_args(
                "shortcodes.undo_confirm",
                &[("name", &name), ("id", &scope)],
            );
            if MessageDialog::new()
                .set_title(tr("shortcodes.undo"))
                .set_description(note)
                .set_buttons(MessageButtons::OkCancel)
                .show()
                != MessageDialogResult::Ok
            {
                return Ok(None);
            }
            same_shortcode_target(&self.path, &scope)?;
            let Some(n) = ShortcodeTable::undo_if_unchanged(&root, &scope, &generation)
                .map_err(|e| e.to_string())?
            else {
                return Err(tr("shortcodes.changed_undo").to_owned());
            };
            Ok(Some(tr_args(
                "shortcodes.saved",
                &[("name", &name), ("count", &n)],
            )))
        })();
        self.show_shortcode_result(result);
    }

    fn show_shortcode_result(&mut self, result: Result<Option<String>, String>) {
        match result {
            Ok(None) => {}
            Ok(Some(text)) => {
                self.notify_server_reload();
                self.notice = Some(("shortcodes", text));
            }
            Err(text) => self.notice = Some(("shortcodes", text)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn import_target(name: &str) -> ImportTarget {
        let root =
            std::env::temp_dir().join(format!("yima-shortcode-job-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let config = root.join("config.toml");
        std::fs::write(&config, "").unwrap();
        let scope = yima_platform::Config::load(&config)
            .unwrap()
            .shortcode_scope();
        ImportTarget {
            root,
            scope,
            config,
            name: "测试".into(),
        }
    }

    #[test]
    fn import_prepares_without_writing_then_commits_the_same_preview() {
        let target = import_target("commit");
        let root = target.root.clone();
        let scope = target.scope.clone();
        let ImportStep::Prompt(ImportPrompt::Columns(target, raw, _)) = target
            .prepare("en\tEnglish\n".into(), ShortcodeColumns::Auto)
            .unwrap()
        else {
            panic!("ASCII columns require a choice");
        };
        let ImportStep::Prompt(ImportPrompt::Confirm(preview)) =
            target.prepare(raw, ShortcodeColumns::CodeFirst).unwrap()
        else {
            panic!("an explicit column choice should produce a preview");
        };
        assert!(
            ShortcodeTable::source_stamp(&root, &scope)
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            preview.commit(false).unwrap(),
            ImportStep::Saved(_)
        ));
        assert_eq!(
            ShortcodeTable::for_scheme(&root, &scope).lookup("en"),
            ["English"]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn shortcode_worker_does_not_block_settings_while_work_is_pending() {
        let target = import_target("worker");
        let mut settings = Settings::load(target.config.clone());
        let (release, wait) = mpsc::channel();
        settings.run_shortcode_job(move || {
            wait.recv().unwrap();
            Ok(ImportStep::Saved("done".into()))
        });
        assert!(settings.shortcode_import_busy());
        assert!(!settings.finish_shortcode_job());
        assert!(settings.shortcode_import_busy());

        release.send(()).unwrap();
        let start = std::time::Instant::now();
        while !settings.finish_shortcode_job() {
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(!settings.shortcode_import_busy());
        assert_eq!(settings.notice, Some(("shortcodes", "done".into())));
        std::fs::remove_dir_all(target.root).unwrap();
    }

    #[test]
    fn import_prompt_is_inline_and_cancel_never_writes() {
        let target = import_target("inline");
        let root = target.root.clone();
        let scope = target.scope.clone();
        let mut settings = Settings::load(target.config.clone());
        let sample = root.join("pinyin_phrase.txt");
        std::fs::write(&sample, "# sample\r\n中文\tzhongwen\t1\r\nRime\trm\t1\r\n").unwrap();
        settings.run_shortcode_job(move || {
            target.prepare(read_import(&sample)?, ShortcodeColumns::Auto)
        });
        let finish = |settings: &mut Settings| {
            let start = std::time::Instant::now();
            while !settings.finish_shortcode_job() {
                assert!(start.elapsed() < std::time::Duration::from_secs(5));
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        finish(&mut settings);
        assert!(matches!(
            settings.shortcode_import_prompt(),
            Some((_, true))
        ));
        settings.choose_shortcode_import(ShortcodeImportChoice::Replace);
        assert!(matches!(
            settings.shortcode_import_prompt(),
            Some((_, true))
        ));
        settings.choose_shortcode_import(ShortcodeImportChoice::WordFirst);
        finish(&mut settings);
        assert!(matches!(
            settings.shortcode_import_prompt(),
            Some((_, false))
        ));
        settings.choose_shortcode_import(ShortcodeImportChoice::Cancel);
        assert!(settings.shortcode_import_prompt().is_none());
        assert!(
            ShortcodeTable::source_stamp(&root, &scope)
                .unwrap()
                .is_none()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires a private local UTF-8 shortcode sample"]
    fn replay_private_shortcode_import() {
        let target = import_target("replay");
        let path = PathBuf::from(std::env::var_os("YIMA_SHORTCODE_SAMPLE").unwrap());
        let raw = read_import(&path).unwrap();
        let expected = ShortcodeTable::preview_import(&raw, ShortcodeColumns::Auto).ambiguous;
        assert!(expected > 0);
        let mut old_times = Vec::new();
        let mut new_times = Vec::new();
        for _ in 0..21 {
            let start = std::time::Instant::now();
            assert_eq!(
                ShortcodeTable::preview_import(std::hint::black_box(&raw), ShortcodeColumns::Auto)
                    .ambiguous,
                expected
            );
            old_times.push(start.elapsed());
            let start = std::time::Instant::now();
            assert_eq!(
                ShortcodeTable::preview_import_auto(std::hint::black_box(&raw)).unwrap_err(),
                expected
            );
            new_times.push(start.elapsed());
        }
        old_times.sort_unstable();
        new_times.sort_unstable();
        println!(
            "{expected} ambiguous; median first pass: {:?} → {:?}",
            old_times[10], new_times[10]
        );
        let root = target.root.clone();
        let scope = target.scope.clone();
        let mut settings = Settings::load(target.config.clone());
        let start = std::time::Instant::now();
        settings
            .run_shortcode_job(move || target.prepare(read_import(&path)?, ShortcodeColumns::Auto));
        let finish = |settings: &mut Settings| {
            let start = std::time::Instant::now();
            while !settings.finish_shortcode_job() {
                assert!(start.elapsed() < std::time::Duration::from_secs(5));
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        finish(&mut settings);
        let columns = start.elapsed();
        assert!(matches!(
            settings.shortcode_import_prompt(),
            Some((_, true))
        ));
        let start = std::time::Instant::now();
        settings.choose_shortcode_import(ShortcodeImportChoice::WordFirst);
        finish(&mut settings);
        let preview = start.elapsed();
        let Some(ImportPrompt::Confirm(confirmed)) = &settings.shortcode_prompt else {
            panic!("expected inline preview");
        };
        let (entries, duplicates, invalid) = (
            confirmed.preview.table.len(),
            confirmed.preview.duplicates,
            confirmed.preview.invalid,
        );
        assert!(
            ShortcodeTable::source_stamp(&root, &scope)
                .unwrap()
                .is_none()
        );
        let start = std::time::Instant::now();
        settings.choose_shortcode_import(ShortcodeImportChoice::Replace);
        finish(&mut settings);
        let save = start.elapsed();
        assert_eq!(ShortcodeTable::for_scheme(&root, &scope).len(), entries);
        assert!(settings.shortcode_import_prompt().is_none());
        println!(
            "{entries} entries; {duplicates} duplicates; {invalid} invalid; column check {columns:?}; preview {preview:?}; save {save:?}"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn import_does_not_replace_a_source_changed_after_preview() {
        let target = import_target("stale");
        let root = target.root.clone();
        let scope = target.scope.clone();
        let ImportStep::Prompt(ImportPrompt::Confirm(preview)) = target
            .prepare("ab\t新詞\n".into(), ShortcodeColumns::Auto)
            .unwrap()
        else {
            panic!("expected a preview");
        };
        ShortcodeTable::import_for_scheme(&root, &scope, "ab\t其他詞\n").unwrap();
        assert_eq!(
            preview
                .commit(false)
                .err()
                .expect("changed source is rejected"),
            tr("shortcodes.changed_source")
        );
        assert_eq!(
            ShortcodeTable::for_scheme(&root, &scope).lookup("ab"),
            ["其他詞"]
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
