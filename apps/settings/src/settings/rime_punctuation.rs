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
}
