//! 设置页统一的「清除」动作与 3 秒二次点击确认 + 规则撤销。

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use yima_core::CustomPhrase;

use super::Settings;
use super::spelling::SpellingKind;
use crate::i18n::{tr, tr_args};
use crate::library::{Kind, Library};
use crate::message::{ClearTarget, FieldId};

const CONFIRM_WINDOW: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub(super) enum UndoSnapshot {
    FuzzyCustom(Vec<String>),
    TolerantSpelling(String),
    SpellingCorrection(String),
    RimePunctuation(String),
    RimeImported {
        fuzzy_custom: Vec<String>,
        tolerant: String,
        correction: String,
        rime_punctuation: String,
        pair_custom: Vec<String>,
        page_size: usize,
        page_keys: String,
    },
    CustomPhrases(Vec<CustomPhrase>),
}

impl UndoSnapshot {
    pub fn matches(&self, target: ClearTarget) -> bool {
        matches!(
            (self, target),
            (Self::FuzzyCustom(_), ClearTarget::FuzzyCustom)
                | (Self::TolerantSpelling(_), ClearTarget::TolerantSpelling)
                | (Self::SpellingCorrection(_), ClearTarget::SpellingCorrection)
                | (Self::RimePunctuation(_), ClearTarget::RimePunctuation)
                | (Self::RimeImported { .. }, ClearTarget::RimeImported)
                | (Self::CustomPhrases(_), ClearTarget::CustomPhrases)
        )
    }
}

impl Settings {
    pub fn is_clear_armed(&self, target: ClearTarget) -> bool {
        self.clear_armed
            .is_some_and(|(armed, at)| armed == target && at.elapsed() <= CONFIRM_WINDOW)
    }

    pub fn can_undo_clear(&self, target: ClearTarget) -> bool {
        self.undo_clear
            .as_ref()
            .is_some_and(|snap| snap.matches(target))
    }

    pub(super) fn clear_setting(&mut self, target: ClearTarget) {
        if target.needs_confirm() && !self.is_clear_armed(target) {
            self.clear_armed = Some((target, Instant::now()));
            self.notice = Some((target.slot(), tr("common.clear_confirm_hint").to_owned()));
            return;
        }
        self.clear_armed = None;

        match target {
            ClearTarget::FuzzyCustom => {
                if !self.config.fuzzy.custom.is_empty() {
                    self.undo_clear = Some(UndoSnapshot::FuzzyCustom(
                        self.config.fuzzy.custom.clone(),
                    ));
                    self.write_list("fuzzy", "custom", &[]);
                }
                self.reset_field(FieldId::FuzzyCustom);
                self.notice = Some((target.slot(), tr("common.cleared").to_owned()));
            }
            ClearTarget::TolerantSpelling => {
                let prev = self.config.tolerant_spelling_rules.rules.clone();
                if !prev.is_empty() {
                    self.undo_clear = Some(UndoSnapshot::TolerantSpelling(prev));
                }
                self.write("tolerant_spelling_rules", "rules", "");
                self.tolerant_spelling_editor =
                    super::spelling::SpellingEditor::new(SpellingKind::Tolerant, "");
                self.notice = Some((target.slot(), tr("common.cleared").to_owned()));
            }
            ClearTarget::SpellingCorrection => {
                let prev = self.config.spelling_rules.rules.clone();
                if !prev.is_empty() {
                    self.undo_clear = Some(UndoSnapshot::SpellingCorrection(prev));
                }
                self.write("spelling_rules", "rules", "");
                self.spelling_editor =
                    super::spelling::SpellingEditor::new(SpellingKind::Correction, "");
                self.notice = Some((target.slot(), tr("common.cleared").to_owned()));
            }
            ClearTarget::RimePunctuation => {
                let prev = self.config.general.rime_punctuation.clone();
                if !prev.is_empty() {
                    self.undo_clear = Some(UndoSnapshot::RimePunctuation(prev));
                }
                self.write("general", "rime_punctuation", "");
                if let Some(edit) = self.rime_punctuation_editor.as_mut() {
                    *edit = bamboo_slip::TextEdit::multiline("");
                }
                self.notify_server_reload();
                self.notice = Some((target.slot(), tr("common.cleared").to_owned()));
            }
            ClearTarget::RimeImported => {
                let prev = UndoSnapshot::RimeImported {
                    fuzzy_custom: self.config.fuzzy.custom.clone(),
                    tolerant: self.config.tolerant_spelling_rules.rules.clone(),
                    correction: self.config.spelling_rules.rules.clone(),
                    rime_punctuation: self.config.general.rime_punctuation.clone(),
                    pair_custom: self.config.general.pair_custom.clone(),
                    page_size: self.config.general.page_size,
                    page_keys: self.config.general.page_keys.clone(),
                };
                match yima_platform::rime_config::clear_rime_imported_config(&self.path) {
                    Ok(config) => {
                        self.undo_clear = Some(prev);
                        self.apply_loaded_config(config);
                        self.reset_field(FieldId::FuzzyCustom);
                        self.reset_field(FieldId::PairCustom);
                        if let Some(edit) = self.rime_punctuation_editor.as_mut() {
                            *edit = bamboo_slip::TextEdit::multiline("");
                        }
                        self.rime_import = None;
                        self.notify_server_reload();
                        self.notice = Some((target.slot(), tr("common.cleared").to_owned()));
                    }
                    Err(err) => {
                        self.notice = Some((target.slot(), err));
                    }
                }
            }
            ClearTarget::DownloadMirror => {
                self.write_many([
                    ("download", "custom_mirror_url", "".into()),
                    ("download", "mirror", "github".into()),
                ]);
                self.reset_field(FieldId::DownloadCustomMirror);
                self.notice = Some((target.slot(), tr("common.cleared").to_owned()));
            }
            ClearTarget::DownloadProxy => {
                self.write("download", "proxy", "");
                self.reset_field(FieldId::DownloadProxy);
                self.notice = Some((target.slot(), tr("common.cleared").to_owned()));
            }
            ClearTarget::WebDav => {
                self.write_many([
                    ("webdav", "url", "".into()),
                    ("webdav", "username", "".into()),
                    ("webdav", "auto_sync", false.into()),
                ]);
                if let Some(user_dir) = self.path.parent() {
                    let _ = yima_platform::save_webdav_password(user_dir, "");
                }
                self.refresh_webdav_password_status();
                self.reset_field(FieldId::WebDavUrl);
                self.reset_field(FieldId::WebDavUsername);
                self.reset_field(FieldId::WebDavPassword);
                self.notice = Some((target.slot(), tr("common.cleared").to_owned()));
            }
            ClearTarget::SymbolGuide => {
                let Some(schemes) = crate::system::paths::user_dir().map(|d| d.join("schemes"))
                else {
                    self.notice = Some((target.slot(), tr("common.no_data_dir").to_owned()));
                    return;
                };
                let mut removed = remove_symbol_dir(&schemes.join(yima_core::SYMBOLS_SHARED_DIR));
                let scope = self.config.shortcode_scope();
                if let Ok(scoped) = yima_core::scheme_symbol_directory(&schemes, &scope) {
                    removed += remove_symbol_dir(&scoped);
                }
                if !scope.eq_ignore_ascii_case(yima_core::SYMBOLS_SHARED_DIR) {
                    removed += remove_symbol_dir(&schemes.join(&scope));
                }
                removed += remove_symbol_dir(&schemes);
                if removed > 0 {
                    self.notify_server_reload();
                    self.refresh_symbol_statuses();
                }
                self.notice = Some((
                    "semicolon-guide",
                    if removed > 0 {
                        tr("common.cleared").to_owned()
                    } else {
                        tr("common.already_empty").to_owned()
                    },
                ));
            }
            ClearTarget::SemicolonGlobal | ClearTarget::SemicolonScheme => {
                let Some(schemes) = crate::system::paths::user_dir().map(|d| d.join("schemes"))
                else {
                    self.notice = Some((target.slot(), tr("common.no_data_dir").to_owned()));
                    return;
                };
                let scope = match target {
                    ClearTarget::SemicolonScheme => Some(self.config.shortcode_scope()),
                    _ => None,
                };
                let removed = yima_core::clear_semicolon_phrases(&schemes, scope.as_deref())
                    .unwrap_or(0);
                if matches!(target, ClearTarget::SemicolonGlobal) {
                    self.semicolon_split_shortcodes = None;
                }
                if removed > 0 {
                    self.notify_server_reload();
                    self.refresh_symbol_statuses();
                }
                self.notice = Some((
                    "semicolon-guide",
                    if removed > 0 {
                        tr("common.cleared").to_owned()
                    } else {
                        tr("common.already_empty").to_owned()
                    },
                ));
            }
            ClearTarget::Shortcodes => {
                let (root, scope) = match self.shortcode_target() {
                    Ok(v) => v,
                    Err(e) => {
                        self.notice = Some((target.slot(), e));
                        return;
                    }
                };
                let dir = root.join(&scope);
                let mut count = 0usize;
                let build_or_public = if scope.eq_ignore_ascii_case(yima_core::SYMBOLS_SHARED_DIR) {
                    dir.clone()
                } else {
                    dir.join("build")
                };
                let simp_prefix = if scope.eq_ignore_ascii_case(yima_core::SYMBOLS_SHARED_DIR) {
                    "public_simp".to_owned()
                } else {
                    format!("{scope}_simp")
                };
                for path in [
                    build_or_public.join(format!("{simp_prefix}.source")),
                    build_or_public.join(format!("{simp_prefix}.previous")),
                    build_or_public.join(format!("{simp_prefix}.ymsc")),
                    build_or_public.join("shortcodes.source"),
                    build_or_public.join("shortcodes.previous"),
                    build_or_public.join("shortcodes.ymsc"),
                    dir.join("shortcodes.source"),
                    dir.join("shortcodes.previous"),
                    dir.join("build").join("shortcodes.ymsc"),
                ] {
                    if path.is_file() && fs::remove_file(&path).is_ok() {
                        count += 1;
                    }
                }
                self.notice = Some((
                    target.slot(),
                    if count > 0 {
                        self.notify_server_reload();
                        tr("common.cleared").to_owned()
                    } else {
                        tr("common.already_empty").to_owned()
                    },
                ));
            }
            ClearTarget::CustomPhrases => {
                let prev = self.config.custom_phrases.clone();
                if prev.is_empty() {
                    self.notice = Some((target.slot(), tr("common.already_empty").to_owned()));
                    return;
                }
                if let Err(err) = self.write_phrases(&[]) {
                    self.notice = Some((target.slot(), err));
                } else {
                    self.undo_clear = Some(UndoSnapshot::CustomPhrases(prev));
                    self.phrase_page = 0;
                    self.notice = Some((target.slot(), tr("common.cleared").to_owned()));
                }
            }
            ClearTarget::ImportedDictionaries => {
                let items: Vec<(Kind, String)> = self
                    .library
                    .dictionaries
                    .iter()
                    .map(|e| (Kind::Dictionary, e.stem.clone()))
                    .chain(
                        self.library
                            .code_words
                            .iter()
                            .map(|e| (Kind::CodeWords, e.stem.clone())),
                    )
                    .collect();
                let mut count = 0usize;
                for (kind, stem) in items {
                    if crate::library::remove(kind, &stem).is_ok() {
                        count += 1;
                    }
                }
                self.library = Library::scan_for(&self.config);
                if count > 0 {
                    self.notify_server_reload();
                }
                self.notice = Some((
                    target.slot(),
                    tr_args("common.cleared_count", &[("n", &count)]),
                ));
            }
            ClearTarget::CustomCodeTables => {
                let stems: Vec<String> = self.library.codes.iter().map(|e| e.stem.clone()).collect();
                let mut count = 0usize;
                for stem in stems {
                    if crate::library::remove(Kind::CodeTable, &stem).is_ok() {
                        count += 1;
                    }
                }
                self.library = Library::scan_for(&self.config);
                if count > 0 {
                    self.notify_server_reload();
                }
                self.notice = Some((
                    target.slot(),
                    tr_args("common.cleared_count", &[("n", &count)]),
                ));
            }
        }
    }

    pub(super) fn undo_clear(&mut self) {
        let Some(snap) = self.undo_clear.take() else {
            return;
        };
        match snap {
            UndoSnapshot::FuzzyCustom(rules) => {
                self.write_list("fuzzy", "custom", &rules);
                self.reset_field(FieldId::FuzzyCustom);
                self.notice = Some((ClearTarget::FuzzyCustom.slot(), tr("common.restored").to_owned()));
            }
            UndoSnapshot::TolerantSpelling(rules) => {
                self.write("tolerant_spelling_rules", "rules", rules.as_str());
                self.tolerant_spelling_editor =
                    super::spelling::SpellingEditor::new(SpellingKind::Tolerant, &rules);
                self.notice = Some((ClearTarget::TolerantSpelling.slot(), tr("common.restored").to_owned()));
            }
            UndoSnapshot::SpellingCorrection(rules) => {
                self.write("spelling_rules", "rules", rules.as_str());
                self.spelling_editor =
                    super::spelling::SpellingEditor::new(SpellingKind::Correction, &rules);
                self.notice = Some((ClearTarget::SpellingCorrection.slot(), tr("common.restored").to_owned()));
            }
            UndoSnapshot::RimePunctuation(rules) => {
                self.write("general", "rime_punctuation", rules.as_str());
                if let Some(edit) = self.rime_punctuation_editor.as_mut() {
                    *edit = bamboo_slip::TextEdit::multiline(&rules);
                }
                self.notify_server_reload();
                self.notice = Some((ClearTarget::RimePunctuation.slot(), tr("common.restored").to_owned()));
            }
            UndoSnapshot::RimeImported {
                fuzzy_custom,
                tolerant,
                correction,
                rime_punctuation,
                pair_custom,
                page_size,
                page_keys,
            } => {
                let mut fuzzy_arr = toml_edit::Array::new();
                for s in &fuzzy_custom {
                    fuzzy_arr.push(s.as_str());
                }
                let mut pair_arr = toml_edit::Array::new();
                for s in &pair_custom {
                    pair_arr.push(s.as_str());
                }
                if let Ok(config) = yima_platform::Config::edit_and_load(
                    &self.path,
                    [
                        ("fuzzy", "custom", toml_edit::Value::Array(fuzzy_arr)),
                        (
                            "tolerant_spelling_rules",
                            "rules",
                            toml_edit::Value::from(tolerant.as_str()),
                        ),
                        (
                            "spelling_rules",
                            "rules",
                            toml_edit::Value::from(correction.as_str()),
                        ),
                        (
                            "general",
                            "rime_punctuation",
                            toml_edit::Value::from(rime_punctuation.as_str()),
                        ),
                        ("general", "pair_custom", toml_edit::Value::Array(pair_arr)),
                        ("general", "page_size", toml_edit::Value::from(page_size as i64)),
                        ("general", "page_keys", toml_edit::Value::from(page_keys.as_str())),
                    ],
                ) {
                    self.apply_loaded_config(config);
                    self.reset_field(FieldId::FuzzyCustom);
                    self.reset_field(FieldId::PairCustom);
                    if let Some(edit) = self.rime_punctuation_editor.as_mut() {
                        *edit = bamboo_slip::TextEdit::multiline(&rime_punctuation);
                    }
                    self.notify_server_reload();
                    self.notice =
                        Some((ClearTarget::RimeImported.slot(), tr("common.restored").to_owned()));
                }
            }
            UndoSnapshot::CustomPhrases(phrases) => {
                if self.write_phrases(&phrases).is_ok() {
                    self.notice = Some((ClearTarget::CustomPhrases.slot(), tr("common.restored").to_owned()));
                }
            }
        }
    }
}

fn remove_symbol_dir(dir: &Path) -> usize {
    let mut removed = 0usize;
    for name in [
        yima_core::SYMBOLS_BIN_FILE,
        "symbols.yaml",
        "symbols.ymsym.previous",
        "symbols.yaml.previous",
    ] {
        let path = dir.join(name);
        if path.is_file() && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}
