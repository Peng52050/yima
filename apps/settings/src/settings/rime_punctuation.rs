//! 设置页的 Rime 自定义符号粘贴、预览和显式保存。

use std::fs::File;
use std::io::Read;
use std::path::Path;

use bamboo_slip::{Edit, TextEdit};
use yima_core::punctuation::{MAX_RIME_PUNCTUATION_BYTES, RimePunctuation};

use crate::i18n::{tr, tr_args};

use super::Settings;

const NOTICE: &str = "rime-punctuation";

pub(super) fn read_rime_source(path: &Path) -> Option<String> {
    let mut source = String::new();
    File::open(path)
        .ok()?
        .take((MAX_RIME_PUNCTUATION_BYTES + 1) as u64)
        .read_to_string(&mut source)
        .ok()?;
    (source.len() <= MAX_RIME_PUNCTUATION_BYTES).then_some(source)
}

pub(super) fn read_rime_shapes_for_guide_import(path: &Path) -> Option<String> {
    if !path
        .extension()?
        .to_str()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("yaml") || ext.eq_ignore_ascii_case("yml"))
    {
        return None;
    }
    let source = read_rime_source(path)?;
    RimePunctuation::parse(&source).ok()?;
    Some(source)
}

impl Settings {
    pub(super) fn symbol_guide_conflicts(&self, schemes: &Path) -> Vec<String> {
        let general = &self.config.general;
        let Some(key) = general.symbol_guide_key() else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        let (_, semicolon) =
            yima_core::symbol_shortcut_conflicts(schemes, Some(key), general.word_making_key());
        if semicolon {
            lines.push(tr("input.symbol_semicolon_conflict").to_owned());
        }
        if general.scheme() == yima_platform::Scheme::Zhuyin
            && matches!(key, '-' | ';' | ',' | '.' | '/')
        {
            lines.push(tr_args("input.symbol_zhuyin_conflict", &[("key", &key)]));
        }
        if let Some(id) = general.code()
            && !(key == ';' && matches!(id.as_str(), "yima_easy" | "yima_easy_fixed3"))
            && let Some(entry) = self
                .library
                .code_schemes
                .iter()
                .find(|entry| entry.id == id)
            && entry.load().is_ok_and(|code| code.table.has_extra_key(key))
        {
            lines.push(tr_args(
                "input.symbol_shape_conflict",
                &[("key", &key), ("name", &entry.label)],
            ));
        }
        lines
    }

    fn symbol_guide_usage(&self, schemes: &Path) -> String {
        let Some(key) = self.config.general.symbol_guide_key() else {
            return tr("input.symbol_guide_disabled").to_owned();
        };
        let conflicts = self.symbol_guide_conflicts(schemes);
        if conflicts.is_empty() {
            tr_args("input.symbol_guide_active", &[("key", &key)])
        } else {
            conflicts.join("\n")
        }
    }

    pub(super) fn import_symbol_table(&mut self, source: &Path, schemes: &Path) {
        let shapes = read_rime_shapes_for_guide_import(source);
        let guide = yima_core::import_shared_symbols(source, schemes);
        let mut lines = Vec::new();
        match guide {
            Ok(0) => lines.push(tr("input.symbol_guide_unchanged").to_owned()),
            Ok(count) => {
                lines.push(tr_args("input.symbol_imported", &[("count", &count)]));
                lines.push(self.symbol_guide_usage(schemes));
            }
            Err(error) => {
                let target = schemes
                    .join(yima_core::SYMBOLS_SHARED_DIR)
                    .join(yima_core::SYMBOLS_BIN_FILE);
                lines.push(tr_args(
                    "input.symbol_import_failed",
                    &[
                        ("source", &source.display()),
                        ("target", &target.display()),
                        ("error", &error),
                    ],
                ));
            }
        }
        if let Some(shapes) = shapes {
            let table = RimePunctuation::parse(&shapes).expect("already validated");
            let saved = table
                .merge_source(&self.config.general.rime_punctuation)
                .is_ok_and(|merged| {
                    self.write_many([(
                        "general",
                        "rime_punctuation",
                        toml_edit::Value::from(merged),
                    )])
                });
            if saved {
                let (full, half, skipped) = table.counts();
                let width = tr(if self.config.general.full_width_punctuation {
                    "input.symbol_width_full"
                } else {
                    "input.symbol_width_half"
                });
                lines.push(tr_args(
                    "input.symbol_punctuation_imported",
                    &[
                        ("full", &full),
                        ("half", &half),
                        ("skipped", &skipped),
                        ("width", &width),
                    ],
                ));
            } else {
                lines.push(tr("language.rime_write_failed").to_owned());
            }
        } else {
            lines.push(tr("input.symbol_punctuation_unchanged").to_owned());
        }
        self.notice = Some(("symbol_guide", lines.join("\n")));
    }

    pub(super) fn import_current_scheme_symbols(
        &mut self,
        source: &Path,
        schemes: &Path,
        scope: &str,
    ) {
        let line = match yima_core::import_scheme_symbols(source, schemes, scope) {
            Ok(count) => {
                let mut text = tr_args(
                    "input.symbol_scheme_saved",
                    &[("scope", &scope), ("count", &count)],
                );
                text.push('\n');
                text.push_str(&self.symbol_guide_usage(schemes));
                text
            }
            Err(error) => tr_args(
                "input.symbol_scheme_failed",
                &[("scope", &scope), ("error", &error)],
            ),
        };
        self.notice = Some(("symbol_scheme", line));
    }

    pub(super) fn open_rime_punctuation(&mut self) {
        let saved = &self.config.general.rime_punctuation;
        let value = if saved.len() <= MAX_RIME_PUNCTUATION_BYTES {
            saved.as_str()
        } else {
            ""
        };
        self.rime_punctuation_editor = Some(TextEdit::multiline(value));
    }

    pub(super) fn edit_rime_punctuation(&mut self, edit: &Edit) {
        if let Some(draft) = &mut self.rime_punctuation_editor {
            let mut edited = draft.clone();
            let copied = edited.apply(edit);
            if edited.text().len() <= MAX_RIME_PUNCTUATION_BYTES {
                *draft = edited;
                if let Some(copied) = copied {
                    bamboo_slip::set_clipboard(&copied);
                }
            } else {
                self.notice = Some((NOTICE, tr("language.rime_unreadable").to_owned()));
            }
        }
    }

    pub(super) fn choose_rime_punctuation(&mut self) {
        let Some(file) = self
            .file_dialog()
            .add_filter("YAML", &["yaml", "yml"])
            .pick_file()
        else {
            return;
        };
        let Some(source) = read_rime_source(&file) else {
            self.notice = Some((NOTICE, tr("language.rime_unreadable").to_owned()));
            return;
        };
        match RimePunctuation::parse(&source) {
            Ok(table) => {
                let (full, half, skipped) = table.counts();
                self.rime_punctuation_editor = Some(TextEdit::multiline(source));
                self.notice = Some((
                    NOTICE,
                    tr_args(
                        "language.rime_loaded",
                        &[("full", &full), ("half", &half), ("skipped", &skipped)],
                    ),
                ));
            }
            Err(_) => self.notice = Some((NOTICE, tr("language.rime_invalid").to_owned())),
        }
    }

    pub(super) fn save_rime_punctuation(&mut self) {
        let Some(draft) = &self.rime_punctuation_editor else {
            return;
        };
        let value = draft.text().trim().to_owned();
        if !value.is_empty() && RimePunctuation::parse(&value).is_err() {
            self.notice = Some((NOTICE, tr("language.rime_invalid").to_owned()));
            return;
        }
        let saved =
            self.write_many([("general", "rime_punctuation", toml_edit::Value::from(value))]);
        if saved {
            self.rime_punctuation_editor = None;
        }
        self.notice = Some((
            NOTICE,
            tr(if saved {
                "language.rime_saved"
            } else {
                "language.rime_write_failed"
            })
            .to_owned(),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_file_import_recognizes_both_shapes_and_leaves_plain_tables_alone() {
        let dir = std::env::temp_dir().join(format!("yima-symbol-shapes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let full = dir.join("symbols.yaml");
        let plain = dir.join("guide.txt");
        let body = "punctuator:\n  full_shape:\n    ',' : { commit: ， }\n  half_shape:\n    ',' : ','\n  symbols:\n    '/a': [ α, β ]\n";
        std::fs::write(&full, body).unwrap();
        std::fs::write(&plain, body).unwrap();
        let imported = read_rime_shapes_for_guide_import(&full);
        let ignored = read_rime_shapes_for_guide_import(&plain);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(imported.as_deref(), Some(body));
        assert_eq!(
            RimePunctuation::parse(&imported.unwrap()).unwrap().counts(),
            (1, 1, 0)
        );
        assert!(ignored.is_none());
    }
    #[test]
    fn unified_import_applies_mixed_rules_and_preserves_absent_sections_and_trigger() {
        let dir = std::env::temp_dir().join(format!(
            "yima-symbol-unified-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("config.toml");
        std::fs::write(&config, "[general]\nsymbol_guide_key = \"\"\nrime_punctuation = '''\nhalf_shape:\n  ';': '旧'\n'''\n").unwrap();
        let mixed = dir.join("mixed.yaml");
        std::fs::write(&mixed, "punctuator:\n  full_shape:\n    ';': '新' # direct key\n  symbols:\n    '/aa': ['甲'] # lookup key\n").unwrap();
        let schemes = dir.join("schemes");
        let mut settings = Settings::load(config.clone());
        settings.import_symbol_table(&mixed, &schemes);
        let changed = yima_platform::Config::load(&config).unwrap();
        assert_eq!(changed.general.symbol_guide_key(), None);
        let dict = yima_dictionary::Dictionary::parse("你\tni\t100\n").unwrap();
        let mut engine = yima_core::Engine::new(dict).with_symbols_dir(&schemes);
        engine.set_rime_punctuation(&changed.general.rime_punctuation);
        use yima_core::punctuation::PairEdit;
        assert_eq!(
            engine.rime_punctuation(';', true, false, false),
            Some(PairEdit::Insert {
                text: "新".into(),
                back: 0
            })
        );
        assert_eq!(
            engine.rime_punctuation(';', false, false, false),
            Some(PairEdit::Insert {
                text: "旧".into(),
                back: 0
            })
        );
        engine.set_symbol_guide_key(Some('/'));
        for c in "/aa".chars() {
            engine.push(c);
        }
        assert_eq!(engine.query().unwrap().candidates.items[0].text, "甲");

        let guide = dir.join("guide.txt");
        std::fs::write(&guide, "乙\t/aa\n").unwrap();
        settings.import_symbol_table(&guide, &schemes);
        assert_eq!(
            settings.config.general.rime_punctuation,
            changed.general.rime_punctuation
        );
        let guide_bin = schemes
            .join(yima_core::SYMBOLS_SHARED_DIR)
            .join(yima_core::SYMBOLS_BIN_FILE);
        let guide_bytes = std::fs::read(&guide_bin).unwrap();

        let punctuation = dir.join("punctuation.yaml");
        std::fs::write(&punctuation, "half_shape:\n  ';': '换'\n").unwrap();
        settings.import_symbol_table(&punctuation, &schemes);
        assert_eq!(std::fs::read(&guide_bin).unwrap(), guide_bytes);
        engine.set_rime_punctuation(&settings.config.general.rime_punctuation);
        assert_eq!(
            engine.rime_punctuation(';', true, false, false),
            Some(PairEdit::Insert {
                text: "新".into(),
                back: 0
            })
        );
        assert_eq!(
            engine.rime_punctuation(';', false, false, false),
            Some(PairEdit::Insert {
                text: "换".into(),
                back: 0
            })
        );
        assert_eq!(settings.config.general.symbol_guide_key(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
