//! 接上 bamboo-slip：建界面、处理消息、后台任务完成时叫醒。

use std::sync::Arc;
use std::time::Instant;

use bamboo_slip::taffy::NodeId;
use bamboo_slip::{
    App, FamilyList, FamilyTable, Key, Look, ParentWindow, RenderError, TextPainter, Ui, Waker,
};

use yima_download::Item;
use yima_download::dicts::is_safe_link;

use super::{SIZES, Settings};

use crate::i18n::{tr, tr_args};
use crate::jobs::download::{describe, notify};
use crate::library::{self, Library};
use crate::message::{FieldId, Message, Popup, SizeKind};
use crate::system::action::{self, Action};
use crate::system::fonts;
use crate::view;

impl App for Settings {
    type Message = Message;

    fn view(
        &self,
        ui: &mut Ui<Message>,
        scale: f32,
        size: (u32, u32),
    ) -> Result<NodeId, RenderError> {
        view::view(ui, self, scale, size)
    }

    fn update(&mut self, message: Message) -> bool {
        let armed = self.armed.take();
        let remove_armed = self.remove_armed.take();
        let dict_remove_armed = self.dict_remove_armed.take();
        if !matches!(
            message,
            Message::Run(_)
                | Message::ImportTheme
                | Message::ImportConfig
                | Message::ExportConfig
                | Message::ToggleBackupLayer(_)
                | Message::CreateBackupSnapshot
                | Message::SelectBackupSnapshot(_)
                | Message::RestoreBackupSnapshot
                | Message::MigrateLegacySchemes
                | Message::TestCloud
                | Message::CancelCloudTest
                | Message::ApplyLlmPreset(_, _)
                | Message::CheckUpdate
                | Message::DownloadModel(_)
                | Message::DownloadDict(_)
                | Message::Import(_)
                | Message::ExportDict(_)
                | Message::RebuildSchemeDictionary(_)
                | Message::VocabularyExport(_)
                | Message::ImportPhrases
                | Message::ImportSymbols
                | Message::ImportSchemeSymbols
                | Message::CheckSymbols
                | Message::RestoreSymbols
                | Message::ImportSemicolon { .. }
                | Message::RestoreSemicolon { .. }
                | Message::ImportSemicolonShortcodesSplit
                | Message::ImportRimeConfig
                | Message::RestoreRimeBackup
                | Message::ToggleSchemeDictItem(_)
                | Message::MoveSchemeDictUp(_)
                | Message::ToggleSchemeIndependentDict
                | Message::SaveAndDeploySchemeDicts
                | Message::ResetSchemeDictsDefault
                | Message::WriteYongSampleSchemeToml
                | Message::DeployAllBinaries
                | Message::Clear(_)
                | Message::UndoClear
                | Message::ImportShortcodes
                | Message::ManageSingleCodes(..)
                | Message::ExportSystemWords { .. }
                | Message::ImportTips
                | Message::ImportReverse { .. }
                | Message::WebDav(_)
                | Message::ExportPhrases
                | Message::ImportOfflineModel
                | Message::ImportOfflineModelDir
                | Message::OpenModelsDir
                | Message::OpenSchemesDir
                | Message::PickSchemesDir
                | Message::ClearSchemesDir
        ) {
            self.notice = None;
        }
        // 几选一的下拉菜单点了一项发的是那一项自己的消息，这里统一收起
        if matches!(self.menu, Some(Popup::Choice(_))) && !matches!(message, Message::OpenMenu(_)) {
            self.menu = None;
        }
        match message {
            Message::Page(page) => {
                if page != self.page {
                    self.back.push(self.page);
                    self.forward.clear();
                }
                self.open_page(page);
            }
            Message::PageAtRow(page, title) => {
                self.update(Message::Page(page));
                self.spotlight(Some(bamboo_slip::Key::ROOT.child(("row", tr(title)))));
            }
            Message::Back => {
                if let Some(page) = self.back.pop() {
                    self.forward.push(self.page);
                    self.open_page(page);
                }
            }
            Message::Forward => {
                if let Some(page) = self.forward.pop() {
                    self.back.push(self.page);
                    self.open_page(page);
                }
            }
            Message::SystemCtrlSpace(on) => self.set_ctrl_space(on),
            Message::Record(shortcut) => self.recording = Some(shortcut),
            Message::StopRecording => self.recording = None,
            Message::Recorded(shortcut, press) => match shortcut.accept(&press, &self.config) {
                Ok(value) if shortcut.taken(&value, &self.config) => {
                    self.notice = Some((shortcut.title(), tr("shortcut.hotkey_taken").to_owned()));
                }
                Ok(value) => {
                    let (section, key) = shortcut.config_key();
                    self.write(section, key, value);
                    self.recording = None;
                    if let Some(conflict_key) =
                        yima_platform::gather_symbol_guide_conflict(&self.config)
                    {
                        self.notice = Some((
                            shortcut.title(),
                            tr_args("input.gather_symbol_conflict", &[("key", &conflict_key)]),
                        ));
                    }
                }
                Err(reason) => self.notice = Some((shortcut.title(), reason)),
            },
            Message::ResetShortcuts => self.reset_shortcuts(),
            Message::OpenPhrase(index) => self.open_phrase(index),
            Message::PhrasePage(index) => self.set_phrase_page(index),
            Message::SavePhrase => self.save_phrase(false),
            Message::DeletePhrase => {
                let confirmed = self
                    .phrase
                    .as_ref()
                    .is_some_and(|editor| editor.confirm_delete);
                if confirmed {
                    self.save_phrase(true);
                } else if let Some(editor) = self.phrase.as_mut() {
                    editor.confirm_delete = true;
                }
            }
            Message::ClosePhrase => self.close_phrase(),
            Message::TogglePhrase(index) => {
                let mut list = self.config.custom_phrases.clone();
                if let Some(phrase) = list.get_mut(index) {
                    phrase.enabled = !phrase.enabled;
                    self.write_phrases(&list).unwrap_or_else(|error| {
                        self.notice = Some(("phrases", error));
                    });
                }
            }
            Message::TogglePhraseScope => {
                if let Some(editor) = self.phrase.as_mut() {
                    editor.scheme = if editor.scheme.is_some() {
                        None
                    } else {
                        Some(self.config.shortcode_scope())
                    };
                }
            }
            Message::ShortcodeScope(global) => {
                self.shortcode_global = global;
            }
            Message::DictImportScope(shape) => {
                self.dict_import_shape = shape;
            }
            Message::ImportPhrases => self.import_phrases(),
            Message::ShortcodePriority(enabled) => {
                let scope = self.config.shortcode_scope();
                if yima_core::ShortcodeTable::valid_scope(&scope) {
                    self.write("shortcode_priority", &scope, enabled);
                }
            }
            Message::ImportRimeConfig => self.import_rime_config(),
            Message::RestoreRimeBackup => self.restore_rime_backup(),
            Message::ToggleSchemeDictItem(rel) => {
                if let Some(plan) = self.scheme_dict_plan.as_mut()
                    && let Some(item) = plan.items.iter_mut().find(|item| item.rel_path == rel)
                {
                    item.enabled = !item.enabled;
                }
            }
            Message::MoveSchemeDictUp(idx) => {
                if let Some(plan) = self.scheme_dict_plan.as_mut()
                    && idx > 0
                    && idx < plan.items.len()
                {
                    plan.items.swap(idx - 1, idx);
                }
            }
            Message::ToggleSchemeIndependentDict => {
                if let Some(plan) = self.scheme_dict_plan.as_mut() {
                    plan.independent_dict = !plan.independent_dict;
                }
            }
            Message::SaveAndDeploySchemeDicts => self.save_and_deploy_scheme_dicts(),
            Message::ResetSchemeDictsDefault => self.reset_scheme_dicts_default(),
            Message::WriteYongSampleSchemeToml => self.write_yong_sample_scheme_toml(),
            Message::DeployAllBinaries => self.deploy_all_binaries(),
            Message::ImportSemicolon { global } => self.import_semicolon(global),
            Message::RestoreSemicolon { global } => self.restore_semicolon(global),
            Message::ImportSemicolonShortcodesSplit => self.import_semicolon_split_shortcodes(),
            Message::ImportShortcodes => self.import_shortcodes(),
            Message::ShortcodeImportChoice(choice) => self.choose_shortcode_import(choice),
            Message::ManageSingleCodes(id, variant, action) => {
                self.manage_single_codes(&id, variant, action);
            }

            Message::UndoShortcodes => self.undo_shortcodes(),
            Message::ExportSystemWords { yaml } => {
                let Some(user_dir) = crate::system::paths::user_dir() else {
                    self.notice =
                        Some(("system_words_export", tr("common.no_data_dir").to_owned()));
                    return true;
                };
                let mut words: Vec<(String, Vec<String>, u32)> = Vec::new();
                let learning_dir = user_dir.join("learning");
                let mut fnames = vec!["user-words.tsv".to_owned(), "user_words.dict.yaml".to_owned()];
                if let Ok(entries) = std::fs::read_dir(&learning_dir) {
                    let mut extra: Vec<String> = entries
                        .filter_map(Result::ok)
                        .filter_map(|entry| {
                            let name = entry.file_name().to_str()?.to_owned();
                            (name != "user_words.dict.yaml"
                                && yima_core::is_user_words_yaml_name(&name))
                            .then_some(name)
                        })
                        .collect();
                    extra.sort();
                    fnames.extend(extra);
                }
                for fname in fnames {
                    let path = learning_dir.join(fname);
                    if let Ok(raw) = std::fs::read_to_string(&path) {
                        let body = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
                        let mut in_body = !body.lines().any(|l| l.trim() == "...");
                        for line in body.lines() {
                            let t = line.trim();
                            if !in_body {
                                if t == "..." {
                                    in_body = true;
                                }
                                continue;
                            }
                            if t.is_empty() || t.starts_with('#') {
                                continue;
                            }
                            let cols: Vec<&str> = t.split('\t').map(str::trim).collect();
                            if cols.len() >= 2 && !cols[0].is_empty() && !cols[1].is_empty() {
                                let syls: Vec<String> = cols[1]
                                    .split_whitespace()
                                    .map(|s| {
                                        s.split_once(|c: char| !c.is_ascii_alphanumeric())
                                            .map_or(s, |(h, _)| h)
                                            .to_ascii_lowercase()
                                    })
                                    .filter(|s| !s.is_empty())
                                    .collect();
                                let weight = cols
                                    .get(2)
                                    .and_then(|w| w.parse::<u32>().ok())
                                    .unwrap_or(100);
                                if !syls.is_empty()
                                    && !words.iter().any(|(w, s, _)| w == cols[0] && s == &syls)
                                {
                                    words.push((cols[0].to_owned(), syls, weight));
                                }
                            }
                        }
                    }
                }
                if words.is_empty() {
                    self.notice = Some((
                        "system_words_export",
                        tr("notice.no_export_words").to_owned(),
                    ));
                    return true;
                }
                let default_name = if yaml {
                    "yima_system_words.dict.yaml"
                } else {
                    "yima_system_words.tsv"
                };
                let dialog = self
                    .file_dialog()
                    .set_title(tr("notice.export_words_title"))
                    .set_file_name(default_name);
                if let Some(dst) = dialog.save_file() {
                    let sep = self.config.aux_code.separator_char();
                    let rule = self.config.general.user_word_code_rule_value();
                    let content =
                        yima_core::export_words_with_codes(&words, yaml, |_| None, sep, rule);
                    match std::fs::write(&dst, content) {
                        Ok(()) => {
                            let count = words.len();
                            let path = dst.display();
                            self.notice = Some((
                                "system_words_export",
                                tr_args(
                                    "notice.export_words_ok",
                                    &[("count", &count), ("path", &path)],
                                ),
                            ));
                        }
                        Err(err) => {
                            self.notice = Some((
                                "system_words_export",
                                tr_args("notice.export_failed", &[("error", &err)]),
                            ));
                        }
                    }
                }
            }
            Message::OpenRimePunctuation => self.open_rime_punctuation(),
            Message::EditRimePunctuation(edit) => self.edit_rime_punctuation(&edit),
            Message::SaveRimePunctuation => self.save_rime_punctuation(),
            Message::ChooseRimePunctuation => self.choose_rime_punctuation(),
            Message::CloseRimePunctuation => self.rime_punctuation_editor = None,
            Message::ImportSymbols | Message::ImportSchemeSymbols => {
                let scope = matches!(message, Message::ImportSchemeSymbols)
                    .then(|| self.config.shortcode_scope());
                let mut dialog = self
                    .file_dialog()
                    .set_title(tr(if scope.is_some() {
                        "language.symbols_scheme_import"
                    } else {
                        "language.symbols_import_title"
                    }))
                    .add_filter(tr("language.symbols_import_title"), &["yaml", "yml", "txt"]);
                if let Some(schemes) = crate::system::paths::user_dir().map(|d| d.join("schemes"))
                    && schemes.is_dir()
                {
                    dialog = dialog.set_directory(schemes);
                }
                if let Some(src) = dialog.pick_file() {
                    let Some(schemes) = crate::system::paths::user_dir().map(|d| d.join("schemes"))
                    else {
                        self.notice = Some(("symbol_guide", tr("common.no_data_dir").to_owned()));
                        return true;
                    };
                    if let Some(scope) = scope {
                        self.import_current_scheme_symbols(&src, &schemes, &scope);
                    } else {
                        self.import_symbol_table(&src, &schemes);
                    }
                    if let Some(conflict_key) =
                        yima_platform::gather_symbol_guide_conflict(&self.config)
                    {
                        let warning =
                            tr_args("input.gather_symbol_conflict", &[("key", &conflict_key)]);
                        if let Some((slot, msg)) = self.notice.as_mut()
                            && *slot == "symbol_guide"
                        {
                            msg.push('\n');
                            msg.push_str(&warning);
                        } else {
                            self.notice = Some(("symbol_guide", warning));
                        }
                    }
                }
            }
            Message::CheckSymbols | Message::RestoreSymbols => {
                let Some(dir) = crate::system::paths::user_dir().map(|d| d.join("schemes")) else {
                    self.notice = Some(("semicolon-guide", tr("common.no_data_dir").to_owned()));
                    return true;
                };
                let mut lines = Vec::new();
                if matches!(message, Message::RestoreSymbols) {
                    match yima_core::restore_symbols_backup(&dir) {
                        Ok(()) => {
                            self.notify_server_reload();
                            self.refresh_symbol_statuses();
                            lines.push(tr("input.symbol_restored").to_owned());
                        }
                        Err(err) => lines.push(tr_args(
                            "input.symbol_restore_failed",
                            &[
                                ("dir", &dir.display().to_string()),
                                ("error", &err.to_string()),
                            ],
                        )),
                    }
                }
                let general = &self.config.general;
                let (word_making, _) = yima_core::symbol_shortcut_conflicts(
                    &dir,
                    general.symbol_guide_key(),
                    general.word_making_key(),
                );
                if word_making {
                    lines.push(tr("input.symbol_word_conflict").to_owned());
                }
                lines.extend(self.symbol_guide_conflicts(&dir));
                for issue in yima_core::symbol_file_issues(&dir) {
                    use yima_core::SymbolFileIssueKind::{Empty, Invalid, Unreadable};
                    let key = match issue.kind {
                        Empty => "input.symbol_file_empty",
                        Invalid => "input.symbol_file_invalid",
                        Unreadable => "input.symbol_file_unreadable",
                    };
                    lines.push(tr_args(key, &[("path", &issue.path.display().to_string())]));
                }
                if lines.is_empty() {
                    lines.push(tr("input.symbol_diagnostic_ok").to_owned());
                }
                self.notice = Some(("semicolon-guide", lines.join("\n")));
            }
            Message::ImportTips => {
                let mut dialog = self
                    .file_dialog()
                    .set_title(tr("notice.import_tips_title"))
                    .add_filter(tr("notice.import_tips_filter"), &["txt", "yaml", "yml"]);
                if let Some(schemes) = crate::system::paths::user_dir().map(|d| d.join("schemes"))
                    && schemes.is_dir()
                {
                    dialog = dialog.set_directory(schemes);
                }
                if let Some(src) = dialog.pick_file() {
                    let Some(schemes) = crate::system::paths::user_dir().map(|d| d.join("schemes"))
                    else {
                        self.notice = Some(("super_tips", tr("common.no_data_dir").to_owned()));
                        return true;
                    };
                    let dst = schemes
                        .join(yima_core::SYMBOLS_SHARED_DIR)
                        .join(yima_core::TIPS_BIN_FILE);
                    match yima_core::compile_tips_to_bin(&src, &dst) {
                        Ok(count) => {
                            self.write("super_tips", "enabled", true);
                            self.notify_server_reload();
                            self.notice = Some((
                                "super_tips",
                                tr_args(
                                    "notice.import_tips_ok",
                                    &[("count", &count), ("file", &yima_core::TIPS_BIN_FILE)],
                                ),
                            ));
                        }
                        Err(err) => {
                            self.notice = Some((
                                "super_tips",
                                tr_args("notice.import_tips_failed", &[("error", &err)]),
                            ));
                        }
                    }
                }
            }
            Message::ImportReverse { global } => {
                let mut dialog = self
                    .file_dialog()
                    .set_title(tr("notice.import_reverse_title"))
                    .add_filter(tr("notice.import_reverse_filter"), &["yaml", "yml", "tsv", "txt"]);
                if let Some(schemes) = crate::system::paths::user_dir().map(|d| d.join("schemes"))
                    && schemes.is_dir()
                {
                    dialog = dialog.set_directory(schemes);
                }
                if let Some(src) = dialog.pick_file() {
                    let Some(user_dir) = crate::system::paths::user_dir() else {
                        self.notice = Some(("reverse_lookup", tr("common.no_data_dir").to_owned()));
                        return true;
                    };
                    let raw_name = src
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("reverse");
                    let stem = raw_name
                        .strip_suffix(".dict.yaml")
                        .or_else(|| raw_name.strip_suffix(".yaml"))
                        .or_else(|| raw_name.strip_suffix(".yml"))
                        .or_else(|| raw_name.strip_suffix(".tsv"))
                        .or_else(|| raw_name.strip_suffix(".txt"))
                        .unwrap_or(raw_name);
                    let stem = if stem.is_empty() { "reverse" } else { stem };
                    let (dst, rel_path) = if global {
                        (
                            user_dir
                                .join("schemes")
                                .join(yima_core::SYMBOLS_SHARED_DIR)
                                .join(format!("{stem}.ymrev")),
                            format!("schemes\\{}\\{stem}.ymrev", yima_core::SYMBOLS_SHARED_DIR),
                        )
                    } else {
                        let scope = self.config.shortcode_scope();
                        if !yima_core::ShortcodeTable::valid_scope(&scope) {
                            self.notice =
                                Some(("reverse_lookup", tr("shortcodes.invalid_scope").to_owned()));
                            return true;
                        }
                        (
                            user_dir
                                .join("schemes")
                                .join(&scope)
                                .join("build")
                                .join(format!("{stem}.ymrev")),
                            format!("schemes\\{scope}\\build\\{stem}.ymrev"),
                        )
                    };
                    match yima_core::compile_reverse_to_bin(&src, &dst) {
                        Ok(count) => {
                            self.reverse_pool.invalidate();
                            self.write("reverse_lookup", "enabled", true);
                            self.notify_server_reload();
                            self.notice = Some((
                                "reverse_lookup",
                                tr_args(
                                    "notice.import_reverse_scope_ok",
                                    &[("count", &count), ("path", &rel_path)],
                                ),
                            ));
                        }
                        Err(err) => {
                            self.notice = Some((
                                "reverse_lookup",
                                tr_args("notice.import_reverse_failed", &[("error", &err)]),
                            ));
                        }
                    }
                }
            }
            Message::ExportPhrases => self.export_phrases(),
            Message::ImportTheme => self.import_theme(),
            Message::ImportConfig => self.import_config(),
            Message::ExportConfig => self.export_config(),
            Message::ToggleBackupLayer(idx) => {
                if let Some(slot) = self.backup_layers.get_mut(idx) {
                    *slot = !*slot;
                }
            }
            Message::CreateBackupSnapshot => self.create_backup_snapshot(),
            Message::SelectBackupSnapshot(idx) => {
                if idx < self.backup_snapshots.len() {
                    self.backup_selected = idx;
                }
            }
            Message::RestoreBackupSnapshot => self.restore_selected_snapshot(),
            Message::MigrateLegacySchemes => {
                if let Some(schemes) = crate::system::paths::user_dir().map(|d| d.join("schemes")) {
                    let count = yima_core::migrate_legacy_scheme_files(&schemes).unwrap_or(0);
                    let msg = if count > 0 {
                        self.notify_server_reload();
                        self.refresh_symbol_statuses();
                        self.schemes_dirty = true;
                        tr_args("language.migrate_legacy_ok", &[("count", &count)])
                    } else {
                        tr("language.migrate_legacy_none").to_owned()
                    };
                    self.notice = Some(("migrate-schemes", msg));
                }
            }
            Message::Import(kind) => {
                match self.import.start(
                    kind,
                    self.code_target(),
                    self.window.as_ref(),
                    self.waker.clone(),
                ) {
                    Ok(true) => {
                        self.notice = Some((kind.slot(), tr("common.importing").to_owned()))
                    }
                    Ok(false) => {}
                    Err(error) => self.notice = Some((kind.slot(), error)),
                }
            }
            Message::Remove(kind, stem) => {
                self.menu = None;
                if kind == library::Kind::CodeTable {
                    if let Err(error) = library::remove(kind, &stem) {
                        self.notice = Some((kind.slot(), error));
                    }
                    self.library = Library::scan_for(&self.config);
                } else {
                    self.preview_dictionary_removal(kind, &stem, false);
                }
            }
            Message::ConfirmDictRemoval => {
                if let Some(pending) = self.dictionary_removal.take() {
                    match pending.remove() {
                        Ok(removed) => {
                            if !removed.verified() {
                                self.notice = Some((
                                    "dict-removal",
                                    tr("library.remove_unverified").to_owned(),
                                ));
                            }
                            self.removed_dictionary = Some(removed);
                            self.library = Library::scan_for(&self.config);
                        }
                        Err(error) => self.notice = Some(("dict-removal", error)),
                    }
                }
            }
            Message::CancelDictRemoval => self.dictionary_removal = None,
            Message::InspectLearnedWords => {
                self.notice = Some(("learned-words", self.learned_word_locations()));
            }
            Message::RestoreRemovedDictionary => {
                if let Some(removed) = self.removed_dictionary.as_ref() {
                    match removed.restore() {
                        Ok(()) => {
                            let count = removed.words().map_or_else(
                                || tr("library.count_unknown").to_owned(),
                                |count| count.to_string(),
                            );
                            self.notice = Some((
                                "dict-removal",
                                tr_args("library.restore_verified", &[("count", &count)]),
                            ));
                            self.removed_dictionary = None;
                            self.library = Library::scan_for(&self.config);
                            self.notify_server_reload();
                        }
                        Err(error) => self.notice = Some(("dict-removal", error)),
                    }
                }
            }
            Message::RebuildSchemeDictionary(source) => {
                if self.scheme_dict_rebuild.is_none()
                    && self
                        .library
                        .scheme_dictionaries
                        .iter()
                        .any(|(listed, _)| *listed == source)
                {
                    let (send, receive) = std::sync::mpsc::channel();
                    let waker = self.waker.clone();
                    let build_dir = crate::system::paths::user_dirs().map(|dirs| {
                        let sid = source
                            .scheme_dir
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(&source.scheme_name);
                        dirs.scheme_build_dir(sid, &source.scheme_dir)
                    });
                    let started = std::thread::Builder::new()
                        .name("yima-scheme-cache".to_owned())
                        .spawn(move || {
                            let result = match build_dir {
                                Some(dir) => source.rebuild_in(&dir),
                                None => source.rebuild(),
                            }
                            .map_err(|error| error.to_string());
                            let _ = send.send((source.name().to_owned(), result));
                            if let Some(waker) = waker {
                                waker.wake();
                            }
                        });
                    if started.is_ok() {
                        self.scheme_dict_rebuild = Some(receive);
                        self.notice = Some((
                            "scheme_dict",
                            tr("dictionaries.cache_rebuilding").to_owned(),
                        ));
                    }
                }
            }
            Message::ExportDict(stem) => {
                self.menu = None;
                self.export_dict(&stem);
            }
            Message::BlockWord(word, add) => self.change_blocked_word(&word, add),
            Message::ModeKey(key, letter) => {
                let mode = self.config.shortcut.mode.sanitized();
                let (current, other, other_key) = if key == "expression" {
                    (mode.expression, mode.question, "question")
                } else {
                    (mode.question, mode.expression, "expression")
                };
                if letter == other {
                    self.write("shortcut", other_key, current.to_string());
                }
                self.write("shortcut", key, letter.to_string());
            }
            Message::ThemeFilter(filter) => {
                self.theme_filter = filter;
                self.theme_page = 0;
            }
            Message::ThemeViewMode(mode) => {
                self.theme_view_mode = mode;
                self.theme_page = 0;
            }
            Message::ThemePreview(id) => {
                if id == self.config.general.theme_id() {
                    self.theme_preview_id = None;
                } else {
                    self.theme_preview_id = Some(id);
                }
            }
            Message::ThemePage(page) => {
                self.theme_page = page;
            }
            Message::VocabularyView(_)
            | Message::VocabularyLanguage(_)
            | Message::VocabularyDay(_)
            | Message::VocabularyFilter(_)
            | Message::VocabularySort(_)
            | Message::VocabularyPage(_)
            | Message::VocabularyKnown(..)
            | Message::VocabularyRemove(_)
            | Message::VocabularyClear
            | Message::VocabularyExport(_) => self.vocabulary_message(message),
            Message::EditAuxPreview(index, edit) => self.aux_preview.edit(index, &edit),
            Message::EditDingPreview(index, edit) => self.aux_preview.edit_ding(index, &edit),
            Message::ResetDingPreview(index) => self.aux_preview.reset_ding(index),
            Message::EditSpellingRules(edit) => {
                self.edit_spelling_rules(super::spelling::SpellingKind::Correction, &edit)
            }
            Message::SaveSpellingRules => {
                self.save_spelling_rules(super::spelling::SpellingKind::Correction)
            }
            Message::RestoreSpellingRules => {
                self.restore_spelling_rules(super::spelling::SpellingKind::Correction)
            }
            Message::EnableSpellingRules(enabled) => {
                self.toggle_spelling_rules(super::spelling::SpellingKind::Correction, enabled)
            }
            Message::EditTolerantSpellingRules(edit) => {
                self.edit_spelling_rules(super::spelling::SpellingKind::Tolerant, &edit)
            }
            Message::SaveTolerantSpellingRules => {
                self.save_spelling_rules(super::spelling::SpellingKind::Tolerant)
            }
            Message::RestoreTolerantSpellingRules => {
                self.restore_spelling_rules(super::spelling::SpellingKind::Tolerant)
            }
            Message::EnableTolerantSpellingRules(enabled) => {
                self.toggle_spelling_rules(super::spelling::SpellingKind::Tolerant, enabled)
            }
            Message::ResetAuxPreview(index) => self.aux_preview.reset(index),
            Message::CopyAuxPreview(input) => {
                self.notice = Some((
                    "aux-preview-copy",
                    tr(if bamboo_slip::try_set_clipboard(&input) {
                        "aux_preview.copied"
                    } else {
                        "aux_preview.copy_failed"
                    })
                    .to_owned(),
                ));
            }
            Message::CopyMarker(symbol) => {
                let feedback = if bamboo_slip::try_set_clipboard(symbol) {
                    crate::i18n::tr_args("candidates.marker_copied", &[("symbol", &symbol)])
                } else {
                    tr("candidates.marker_copy_failed").to_owned()
                };
                self.notice = Some(("marker-copy", feedback));
            }
            Message::Edit(id, edit) => {
                self.dirty_fields.insert(id);
                if id == FieldId::VocabularySearch
                    && let Some(vocabulary) = self.vocabulary.as_mut()
                {
                    vocabulary.page = 0;
                }
                if id == FieldId::ThemeSearch {
                    self.theme_page = 0;
                }
                if let Some(copied) = self
                    .fields
                    .get_mut(&id)
                    .and_then(|field| field.apply(&edit))
                {
                    bamboo_slip::set_clipboard(&copied);
                }
            }
            Message::CheckUpdate => {
                if !self.update.running() {
                    let started = self.update.start(&self.config.update, self.waker.clone());
                    self.notice = Some((
                        "update",
                        started
                            .err()
                            .unwrap_or_else(|| tr("about.checking").to_owned()),
                    ));
                }
            }
            Message::DownloadModel(id) => {
                let entry = self.model_index.entry(&id);
                let target = entry.as_ref().and_then(|entry| entry.target());
                let started = match target {
                    Some(target) => {
                        // Windows 上知意 CPU 快路径会持续 mmap 权重文件；原地更新正开着的模型时先临时关掉，
                        // 让后台输入法释放句柄后再换目录，更新完成或取消/失败时再恢复开启。
                        let pause_active = cfg!(windows)
                            && entry
                                .as_ref()
                                .is_some_and(|e| e.installed() && self.model_on(e));
                        self.download.set_config(self.config.download.clone());
                        let result = self
                            .download
                            .start(target, notify(self.waker.clone()))
                            .map_err(|error| describe(&error));
                        if result.is_ok() && pause_active {
                            self.use_model(None);
                            self.paused_for_update = Some(id);
                        }
                        result
                    }
                    None => Err(tr("download.not_needed").to_owned()),
                };
                if let Err(error) = started {
                    self.notice = Some(("download", error));
                }
            }
            Message::FetchModelIndex => self
                .model_index
                .start_with(notify(self.waker.clone()), self.config.download.clone()),
            Message::FetchDictIndex => self
                .dict_index
                .start_with(notify(self.waker.clone()), self.config.download.clone()),
            Message::DownloadDict(id) => {
                if let Some(entry) = self.dict_index.entry(&id) {
                    self.download.set_config(self.config.download.clone());
                    if let Err(error) = self
                        .download
                        .start(entry.target(), notify(self.waker.clone()))
                    {
                        self.notice = Some(("dicts_download", describe(&error)));
                    }
                }
            }
            Message::DictShelf(shelf) => self.dict_shelf = shelf,
            Message::RemoveDownload(id) => {
                if let Some(entry) = self.dict_index.entry(&id) {
                    if entry.glossary_language().is_none() {
                        self.preview_dictionary_removal(
                            library::Kind::Dictionary,
                            &entry.stem(),
                            true,
                        );
                    } else if dict_remove_armed.as_ref() != Some(&id) {
                        self.dict_remove_armed = Some(id);
                    } else {
                        if let Err(error) = library::remove_glossary(&entry.stem()) {
                            self.notice = Some(("dicts_download", error));
                        }
                        self.library = Library::scan_for(&self.config);
                    }
                }
            }
            Message::OpenLink(url) => {
                if is_safe_link(&url)
                    && let Err(error) = action::open(&url)
                {
                    self.notice = Some(("dicts_download", error));
                }
            }
            Message::CancelDownload(item) => {
                self.download.cancel(&item);
                if let Item::Model(id) = &item
                    && self.paused_for_update.as_deref() == Some(id.as_str())
                {
                    let paused = self.paused_for_update.take();
                    if let Some(entry) = paused.and_then(|id| self.model_index.entry(&id))
                        && entry.installed()
                    {
                        self.use_model(Some(&entry));
                    }
                }
            }
            Message::UseModel(id) => {
                let entry = id.and_then(|id| self.model_index.entry(&id));
                self.use_model(entry.as_ref());
            }
            Message::ToggleDownloadSource => {
                self.download_source_open = !self.download_source_open;
            }
            Message::ImportOfflineModel | Message::ImportOfflineModelDir => {
                if self.config.download.require_signed_models {
                    self.notice = Some((
                        "offline_model",
                        tr("download.signed_offline_unsupported").into(),
                    ));
                    return true;
                }
                let is_dir = matches!(message, Message::ImportOfflineModelDir);
                let result = if is_dir {
                    self.offline_import
                        .start_dir(self.window.as_ref(), self.waker.clone())
                } else {
                    self.offline_import
                        .start_file(self.window.as_ref(), self.waker.clone())
                };
                match result {
                    Ok(true) => {
                        if cfg!(windows) && self.config.model.enabled {
                            self.use_model(None);
                            self.paused_for_offline_import = true;
                        }
                        self.notice =
                            Some(("offline_model", tr("notice.offline_importing").to_owned()));
                    }
                    Ok(false) => {}
                    Err(error) => self.notice = Some(("offline_model", error)),
                }
            }
            Message::OpenModelsDir => {
                if let Some(dir) = crate::jobs::download::models_dir() {
                    let _ = std::fs::create_dir_all(&dir);
                    if let Err(error) = action::open(&dir.to_string_lossy()) {
                        self.notice = Some(("offline_model", error));
                    }
                } else {
                    self.notice = Some(("offline_model", tr("common.no_data_dir").to_owned()));
                }
            }
            Message::RemoveModel(id) => {
                if remove_armed.as_ref() != Some(&id) {
                    self.remove_armed = Some(id);
                } else if let Some(entry) = self.model_index.entry(&id) {
                    // 先关掉再删，输入法不会去读删了一半的目录
                    if self.model_on(&entry) {
                        self.use_model(None);
                    }
                    if let Err(error) = entry.remove() {
                        self.notice = Some(("download", error));
                    }
                }
            }
            Message::Commit(id) => self.commit(id),
            Message::Cancel(id) => self.reset_field(id),
            Message::TestCloud => {
                if !self.cloud_test.running() {
                    let text = match self
                        .cloud_test
                        .start(&self.config.predict, self.waker.clone())
                    {
                        Ok(()) => tr("cloud.testing").to_owned(),
                        Err(error) => error,
                    };
                    self.notice = Some(("cloud", text));
                }
            }
            Message::CancelCloudTest => {
                self.cloud_test.cancel();
                self.notice = Some(("cloud", tr("cloud_test.cancelled").to_owned()));
            }
            Message::ApplyLlmPreset(base_url, model) => {
                let mut edits = vec![
                    ("predict", "enabled", false.into()),
                    ("predict", "translation_enabled", false.into()),
                    ("predict", "local_service_enabled", false.into()),
                    ("predict", "base_url", base_url.into()),
                    ("predict", "model", model.into()),
                ];
                if super::ollama::same_ollama_origin(base_url, &self.config.model.ollama_host) {
                    edits.push(("model", "ollama_model", model.into()));
                }
                if self.write_many(edits) {
                    self.notice = Some(("cloud", tr("ollama_runtime.preset_saved").into()));
                }
            }
            Message::PickOctagramDir => {
                if let Some(dir) = self
                    .file_dialog()
                    .set_title(tr("notice.pick_octagram_title"))
                    .pick_folder()
                {
                    let dir_str = dir.to_string_lossy().into_owned();
                    self.write("model", "octagram_dir", dir_str);
                    self.refresh_octagram_status();
                    self.notice = Some(("octagram", self.octagram_status.summary()));
                }
            }
            Message::ClearOctagramDir => {
                self.write("model", "octagram_dir", "");
                self.refresh_octagram_status();
                self.notice = Some(("octagram", self.octagram_status.summary()));
            }
            Message::ToggleOllamaService
            | Message::PullOllamaModel
            | Message::RefreshOllamaStatus
            | Message::ProbeOllamaInference => {
                use super::ollama::Operation;
                let model = &self.config.model;
                let (reachable, _, _) = self.ollama.status(&model.ollama_host, &model.ollama_model);
                let operation = match message {
                    Message::ToggleOllamaService
                        if reachable == Some(true) || self.ollama.owns_child() =>
                    {
                        Operation::Stop
                    }
                    Message::ToggleOllamaService => Operation::Start,
                    Message::PullOllamaModel => Operation::Pull,
                    Message::ProbeOllamaInference => Operation::Infer,
                    _ => Operation::Refresh,
                };
                if matches!(operation, Operation::Start | Operation::Pull) && !model.ollama_enabled
                {
                    self.notice = Some(("ollama", tr("ollama_runtime.confirm_management").into()));
                    return true;
                }
                let targets_prediction = super::ollama::same_ollama_origin(
                    &self.config.predict.base_url,
                    &model.ollama_host,
                );
                let started = self.ollama.begin(
                    operation,
                    &model.ollama_dir,
                    &model.ollama_host,
                    &model.ollama_model,
                    self.waker.clone(),
                );
                if started.is_ok() && operation == Operation::Stop {
                    let mut edits = vec![("model", "ollama_enabled", false.into())];
                    if targets_prediction && self.config.predict.local_service_enabled {
                        edits.push(("predict", "local_service_enabled", false.into()));
                    }
                    self.write_many(edits);
                }
                let msg = match started {
                    Ok(message) | Err(message) => message,
                };
                self.notice = Some(("ollama", msg));
            }
            Message::RefreshOctagramStatus => {
                self.refresh_octagram_status();
                self.notice = Some(("octagram", self.octagram_status.summary()));
            }
            Message::CancelOllamaJob => {
                self.ollama.cancel();
                self.notice = Some(("ollama", tr("ollama_runtime.cancelling").into()));
            }
            Message::PickOllamaDir => {
                if let Some(dir) = self
                    .file_dialog()
                    .set_title(tr("notice.pick_ollama_title"))
                    .pick_folder()
                {
                    let dir_str = dir.to_string_lossy().into_owned();
                    self.write("model", "ollama_dir", dir_str.clone());
                    let msg = if super::ollama::resolve_ollama_bin(&dir_str).is_some() {
                        tr_args("notice.ollama_dir_ok", &[("dir", &dir_str)])
                    } else {
                        tr_args("notice.ollama_dir_missing", &[("dir", &dir_str)])
                    };
                    self.notice = Some(("ollama", msg));
                }
            }
            Message::ClearOllamaDir => {
                self.write("model", "ollama_dir", "");
                self.notice = Some(("ollama", tr("notice.ollama_dir_cleared").to_owned()));
            }
            Message::WebDav(action) => {
                if !self.webdav.running() {
                    let Some(user_dir) = self.path.parent().map(std::path::Path::to_path_buf)
                    else {
                        self.notice = Some(("webdav", tr("common.no_data_dir").to_owned()));
                        return true;
                    };
                    let password =
                        yima_platform::load_webdav_password(&user_dir).unwrap_or_default();
                    let creds = yima_download::webdav::WebDavCredentials {
                        url: self.config.webdav.url.clone(),
                        username: self.config.webdav.username.clone(),
                        password,
                    };
                    let text = match self
                        .webdav
                        .start(action, creds, user_dir, self.waker.clone())
                    {
                        Ok(()) => tr("notice.webdav_connecting").to_owned(),
                        Err(err) => err,
                    };
                    self.notice = Some(("webdav", text));
                }
            }
            Message::Set(section, key, value) => {
                self.menu = None;
                if section == "shortcut"
                    && key == "pick_char_keys"
                    && let Some(pair) = value.as_str().map(str::trim)
                    && !pair.is_empty()
                {
                    let (prev, next) = self.config.general.page_keys();
                    let cur_page = format!("{prev}{next}");
                    if pair == cur_page || self.config.shortcut.extra_page_keys.contains(pair) {
                        self.notice = Some((
                            "pick_char_keys",
                            tr("notice.pick_char_conflict_page").to_owned(),
                        ));
                        return true;
                    }
                }
                if section == "general"
                    && key == "page_keys"
                    && let Some(pair) = value.as_str().map(str::trim)
                    && !pair.is_empty()
                    && pair == self.config.shortcut.pick_char_keys.as_str()
                {
                    self.notice = Some((
                        "pick_char_keys",
                        tr("notice.pick_char_conflict_pair").to_owned(),
                    ));
                    return true;
                }
                if section == "general" && key == "theme" {
                    self.theme_preview_id = None;
                    self.migrate_legacy_font();
                }
                self.write(section, key, value.clone());
                if section == "reverse_lookup" && value.as_bool() == Some(true) {
                    let default_prefix = match key {
                        "chaizi_enabled" if self.config.reverse_lookup.chaizi_prefix.trim().is_empty() => {
                            Some(("chaizi_prefix", FieldId::ReverseChaiziPrefix, "`"))
                        }
                        "stroke_enabled" if self.config.reverse_lookup.stroke_prefix.trim().is_empty() => {
                            Some(("stroke_prefix", FieldId::ReverseStrokePrefix, "`b"))
                        }
                        "shape_enabled" if self.config.reverse_lookup.shape_prefix.trim().is_empty() => {
                            Some(("shape_prefix", FieldId::ReverseShapePrefix, "`x"))
                        }
                        "standalone_pinyin_enabled"
                            if self
                                .config
                                .reverse_lookup
                                .standalone_pinyin_prefix
                                .trim()
                                .is_empty() =>
                        {
                            Some((
                                "standalone_pinyin_prefix",
                                FieldId::ReverseStandalonePinyinPrefix,
                                "`y",
                            ))
                        }
                        "pinyin_enabled" if self.config.reverse_lookup.pinyin_prefix.trim().is_empty() => {
                            Some(("pinyin_prefix", FieldId::ReversePinyinPrefix, "z"))
                        }
                        _ => None,
                    };
                    if let Some((prefix_key, field_id, fallback)) = default_prefix {
                        self.write("reverse_lookup", prefix_key, fallback);
                        self.fields
                            .insert(field_id, bamboo_slip::TextEdit::new(fallback));
                    }
                }
                if section == "general" && matches!(key, "scheme" | "code_scheme" | "custom_scheme")
                {
                    self.refresh_scheme_dict_plan();
                    self.refresh_symbol_statuses();
                }
            }
            Message::SetList(section, key, values) => self.write_list(section, key, &values),
            Message::SetCodeRule(key, value) => {
                if let Some(id) = self.config.general.code() {
                    self.write(&format!("code.{id}"), key, value);
                }
            }
            Message::SetCodeRuleStr(key, value) => {
                if let Some(id) = self.config.general.code() {
                    self.write(&format!("code.{id}"), key, value);
                }
            }
            Message::ApplyDingPreset(preset_id) => {
                if let (Some(id), Some(preset)) = (
                    self.config.general.code(),
                    yima_core::BUILTIN_DING_PRESETS
                        .iter()
                        .find(|p| p.id == preset_id),
                ) {
                    let section = format!("code.{id}");
                    let section = section.as_str();
                    if self.write_many([
                        (section, "mode", preset.mode.into()),
                        (section, "ding_category", preset.category.key().into()),
                        (section, "ding_major_keys", preset.major_keys.into()),
                        (section, "ding_minor_keys", preset.minor_keys.into()),
                        (section, "ding_pattern", preset.pattern.into()),
                        (
                            section,
                            "unique_auto_commit_len",
                            (preset.unique_auto_commit_len as i64).into(),
                        ),
                        (section, "no_conflict_top", preset.no_conflict_top.into()),
                        (
                            section,
                            "forbid_minor_start",
                            preset.forbid_minor_start.into(),
                        ),
                    ]) {
                        self.notice = Some((
                            "code_ding",
                            tr_args("notice.ding_preset_applied", &[("name", &preset.name)]),
                        ));
                    }
                }
            }
            Message::SetThemeFont(font) => {
                self.menu = None;
                self.set_theme_font(font);
            }
            Message::OpenMenu(popup) => {
                if popup == Popup::Font && self.fonts.is_none() {
                    self.fonts = Some(fonts::families());
                }
                self.menu = Some(popup);
            }
            Message::CloseMenu => self.menu = None,
            Message::Size(kind, delta) => {
                let value = (self.size(kind) + delta as f32).clamp(*SIZES.start(), *SIZES.end());
                let key = match kind {
                    SizeKind::Candidate => "candidate_font_size",
                    SizeKind::Annotation => "annotation_font_size",
                };
                self.write("general", key, f64::from(value));
            }
            Message::Weight(delta) => {
                let value = (i32::from(self.weight()) + delta * 100).clamp(100, 900);
                self.write("general", "candidate_font_weight", i64::from(value));
            }
            Message::ResetSizes => {
                self.write("general", "candidate_font_size", 0.0);
                self.write("general", "annotation_font_size", 0.0);
                self.write("general", "candidate_font_weight", 0_i64);
            }
            Message::Run(action) => {
                // 清空要点两下：第一下只是把按钮换成确认
                if matches!(action, Action::ClearInputLog | Action::ClearClipboard)
                    && armed != Some(action)
                {
                    self.armed = Some(action);
                    self.notice = None;
                } else {
                    self.notice = action.run(&self.path).map(|text| (action.slot(), text));
                }
            }
            Message::ExcludeClipboardApp => self.exclude_clipboard_app(),
            Message::ToggleSources => self.sources_open = !self.sources_open,
            Message::Expand(key) => {
                if let Some(at) = self.expanded.iter().position(|open| *open == key) {
                    self.expanded.remove(at);
                } else {
                    self.expanded.push(key);
                }
            }
            Message::StatsCloud(cloud) => self.stats_cloud = cloud,
            Message::ClearStats => {
                if let Some(dirs) = crate::system::paths::user_dirs() {
                    let records = dirs.records();
                    let mut failed = false;
                    if let Err(error) = yima_learning::UsageStats::clear_dir(&records) {
                        tracing::warn!(%error, "清除输入统计失败");
                        failed = true;
                    }
                    for name in [
                        yima_predict::API_USAGE_FILE,
                        yima_predict::API_USAGE_HOURLY_FILE,
                    ] {
                        let path = records.join(name);
                        if let Err(error) = std::fs::remove_file(&path)
                            && error.kind() != std::io::ErrorKind::NotFound
                        {
                            tracing::warn!(%error, path = %path.display(), "清除云服务统计失败");
                            failed = true;
                        }
                    }
                    self.stats = Some(crate::stats::Stats::load(&self.config.general));
                    self.notice = Some((
                        "stats",
                        if failed {
                            tr("notice.stats_clear_partial").to_owned()
                        } else {
                            tr("notice.stats_cleared").to_owned()
                        },
                    ));
                }
            }
            Message::OpenSchemesDir => {
                if let Some(dirs) = crate::system::paths::user_dirs() {
                    let dir = dirs.schemes_dir(&self.config.general.schemes_dir);
                    if self.config.general.schemes_dir.trim().is_empty() {
                        let _ = std::fs::create_dir_all(&dir);
                    }
                    if let Err(error) = action::open(&dir.to_string_lossy()) {
                        tracing::warn!(%error, path = %dir.display(), "打开方案目录失败");
                    }
                }
            }
            Message::PickSchemesDir => {
                if let Some(dir) = self
                    .file_dialog()
                    .set_title(tr("input.schemes_dir_pick_title"))
                    .pick_folder()
                {
                    let dir_str = dir.to_string_lossy().into_owned();
                    self.write("general", "schemes_dir", dir_str.as_str());
                    self.library.rescan_schemes_for(&self.config);
                    if let Some(dirs) = crate::system::paths::user_dirs() {
                        self.dirty_deploy =
                            yima_platform::deploy::check_dirty_for(&dirs, &self.config).dirty_items;
                    }
                    self.refresh_scheme_dict_plan();
                    self.notify_server_reload();
                    self.notice = Some((
                        "schemes_dir",
                        tr_args("input.schemes_dir_saved", &[("dir", &dir_str)]),
                    ));
                }
            }
            Message::ClearSchemesDir => {
                self.write("general", "schemes_dir", "");
                self.library.rescan_schemes_for(&self.config);
                if let Some(dirs) = crate::system::paths::user_dirs() {
                    self.dirty_deploy =
                        yima_platform::deploy::check_dirty_for(&dirs, &self.config).dirty_items;
                }
                self.refresh_scheme_dict_plan();
                self.notify_server_reload();
                self.notice = Some((
                    "schemes_dir",
                    tr("input.schemes_dir_reset_done").to_owned(),
                ));
            }
            Message::ActivateCustomScheme { id, is_code } => {
                if is_code {
                    self.write("general", "code", id.as_str());
                } else {
                    self.write("general", "scheme", id.as_str());
                }
                self.refresh_scheme_dict_plan();
                self.notify_server_reload();
            }
            Message::ApplyAndReloadSchemes => {
                // 提交输入页待定字段并刷新方案库，再写回配置时间戳通知 YimaServer 立即重载
                for field in [
                    FieldId::AuxSeparator,
                    FieldId::AuxAlphabet,
                    FieldId::FuzzyCustom,
                ] {
                    self.commit(field);
                }
                self.library.rescan_schemes_for(&self.config);
                if let Some(dirs) = crate::system::paths::user_dirs() {
                    self.dirty_deploy =
                        yima_platform::deploy::check_dirty_for(&dirs, &self.config).dirty_items;
                }
                self.refresh_scheme_dict_plan();
                if let Ok(raw) = std::fs::read_to_string(&self.path) {
                    let _ = yima_core::storage::write_atomic(&self.path, |w| {
                        std::io::Write::write_all(w, raw.as_bytes())
                    });
                }
                self.reload();
                self.notice = Some(("schemes_reload", tr("notice.schemes_reloaded").to_owned()));
            }
            Message::Search(edit) => {
                self.search.edit.apply(&edit);
                if !self.search.active() {
                    self.search.index = None;
                } else if self.search.index.is_none() {
                    self.search.index = Some(view::index(self));
                }
                self.search.refresh();
            }
            Message::SearchCommit => {
                if !self.search.hits.is_empty() {
                    return self.update(Message::Jump(self.search.hot.unwrap_or(0)));
                }
            }
            Message::SearchStep(down) => self.search.step(down),
            Message::ClearSearch => self.search.clear(),
            Message::OpenDoc(url) => {
                if let Err(error) = action::open(&url) {
                    tracing::warn!(%error, url, "打开文档失败");
                }
            }
            Message::Jump(index) => {
                if let Some(hit) = self.search.hits.get(index).cloned() {
                    let download_source_key = bamboo_slip::Key::ROOT.child("download-source");
                    let shelf_dicts_key = bamboo_slip::Key::ROOT.child("shelf-dicts");
                    let shelf_glossaries_key = bamboo_slip::Key::ROOT.child("shelf-glossaries");
                    let vocab_timeline_key = bamboo_slip::Key::ROOT.child("vocab-timeline");
                    let vocab_words_key = bamboo_slip::Key::ROOT.child("vocab-words");
                    // 收在展开卡片或另一页签里的一项先打开卡片 / 切换页签，跳过去才看得见
                    for region in hit.regions {
                        if region == download_source_key {
                            self.download_source_open = true;
                        } else if region == shelf_dicts_key {
                            self.dict_shelf = crate::jobs::dict_index::Shelf::Dictionaries;
                        } else if region == shelf_glossaries_key {
                            self.dict_shelf = crate::jobs::dict_index::Shelf::Glossaries;
                        } else if region == vocab_timeline_key {
                            if let Some(book) = self.vocabulary.as_mut() {
                                book.view = crate::vocabulary::View::Timeline;
                            }
                        } else if region == vocab_words_key {
                            if let Some(book) = self.vocabulary.as_mut() {
                                book.view = crate::vocabulary::View::Words;
                            }
                        } else if !self.expanded.contains(&region) {
                            self.expanded.push(region);
                        }
                    }
                    if hit.page != self.page {
                        self.update(Message::Page(hit.page));
                    }
                    self.spotlight(Some(
                        hit.key.unwrap_or_else(|| view::page_start_key(hit.page)),
                    ));
                    // Windows 的结果是搜索框下的浮层，跳过去就收起；侧栏里的结果留着接着点
                    if view::look::current() == Look::Fluent {
                        self.search.clear();
                    }
                }
            }
            Message::Clear(target) => self.clear_setting(target),
            Message::UndoClear => self.undo_clear(),
            Message::Quit => return false,
        }
        true
    }

    /// 界面语言在侧栏里换了，汉字的地区字形跟着换（繁体中文界面用台湾字形）。
    fn locale(&self) -> Option<&str> {
        Some(yima_platform::glyph_locale::ui_glyph_locale())
    }

    fn setup(&mut self, text: &mut TextPainter) {
        self.previews.borrow_mut().init_library(text.library());
        let mut table = FamilyTable::new(FamilyList::system());
        self.serif = table.intern(&FamilyList(vec![
            "Songti SC".to_owned(),
            "SimSun".to_owned(),
            "Noto Serif CJK SC".to_owned(),
        ]));
        text.use_families(&Arc::new(table));
    }

    /// 窗口起来、拿到叫醒的句柄时取一次词库与模型清单：进「词库」「实验功能」页时多半已经取好了。
    /// 有上次缓存的清单就先按它补下升级前开着的词库。
    fn set_waker(&mut self, waker: Waker) {
        self.dict_index
            .start_with(notify(Some(waker.clone())), self.config.download.clone());
        self.model_index
            .start_with(notify(Some(waker.clone())), self.config.download.clone());
        self.waker = Some(waker);
        self.restore_next();
    }

    fn set_window(&mut self, window: ParentWindow) {
        self.window = Some(window);
    }

    fn wake(&mut self) -> bool {
        let mut changed = self.search.expire(Instant::now());
        changed |= self.finish_shortcode_job();
        if let Some(text) = self.cloud_test.finish() {
            self.notice = Some(("cloud", text));
            changed = true;
        }
        if let Some(text) = self.ollama.poll(
            &self.config.model.ollama_host,
            &self.config.model.ollama_model,
        ) {
            self.notice = Some(("ollama", text));
            changed = true;
        } else if self.ollama.busy() {
            changed = true;
        }
        if let Some(report) = self.import.finish() {
            self.imported(report);
            changed = true;
        }
        if let Some(outcome) = self.export.finish() {
            if let Some(text) = outcome {
                self.notice = Some((library::Kind::Dictionary.slot(), text));
            }
            changed = true;
        }
        if let Some(job) = self.scheme_dict_rebuild.as_ref() {
            match job.try_recv() {
                Ok((name, result)) => {
                    self.scheme_dict_rebuild = None;
                    self.library = Library::scan_for(&self.config);
                    let text = match result {
                        Ok(()) => tr_args("dictionaries.cache_rebuilt", &[("name", &name)]),
                        Err(error) => tr_args("dictionaries.cache_failed", &[("error", &error)]),
                    };
                    self.notice = Some(("scheme_dict", text));
                    changed = true;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.scheme_dict_rebuild = None;
                    changed = true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        // 下载线程每报一次进度都叫醒一次，重画进度条
        changed |= self.download.stage().is_some();
        match self.download.finished() {
            // 下好了直接用上它：用户点下载就是想用
            Some(Item::Model(id)) => {
                if self.paused_for_update.as_deref() == Some(id.as_str()) {
                    self.paused_for_update = None;
                }
                let entry = self.model_index.entry(&id);
                self.use_model(entry.as_ref());
                self.restore_next();
            }
            // 下好的词库和导入的一样缺省开着，重扫清单显示出来
            Some(Item::Dict(id)) => {
                self.library = Library::scan_for(&self.config);
                self.restore.done(&id);
                self.restore_next();
            }
            None => {
                if let Some(id) = self.paused_for_update.as_ref() {
                    let item = Item::Model(id.clone());
                    let still_running = matches!(
                        self.download.stage_of(&item),
                        Some(
                            yima_download::Stage::Downloading { .. }
                                | yima_download::Stage::Queued
                                | yima_download::Stage::Installing
                        )
                    );
                    if !still_running {
                        let paused = self.paused_for_update.take();
                        if let Some(entry) = paused.and_then(|id| self.model_index.entry(&id))
                            && entry.installed()
                        {
                            self.use_model(Some(&entry));
                        }
                    }
                }
            }
        }
        if self.dict_index.take_finished() {
            changed = true;
            self.restore_next();
        }
        changed |= self.model_index.take_finished();
        if let Some(outcome) = self.offline_import.finish() {
            match outcome {
                Ok(installed) => {
                    self.paused_for_offline_import = false;
                    self.use_offline_model(&installed);
                    self.notice = Some((
                        "offline_model",
                        tr_args("notice.offline_imported", &[("id", &installed.model_id)]),
                    ));
                }
                Err(error) => {
                    if self.paused_for_offline_import {
                        self.paused_for_offline_import = false;
                        self.write("model", "enabled", true);
                    }
                    let msg = describe(&error);
                    self.notice = Some((
                        "offline_model",
                        tr_args("notice.offline_import_failed", &[("error", &msg)]),
                    ));
                }
            }
            changed = true;
        }
        if let Some(text) = self.update.finish(&self.config.update) {
            self.notice = Some(("update", text));
            changed = true;
        }
        if let Some(rx) = self.dirty_deploy_rx.as_ref()
            && let Ok(items) = rx.try_recv()
        {
            self.dirty_deploy = items;
            self.dirty_deploy_rx = None;
            changed = true;
        }
        if let Some((reload, text)) = self.webdav.finish() {
            if reload {
                self.reload();
                for id in FieldId::ALL {
                    self.reset_field(id);
                }
            }
            self.notice = Some(("webdav", text));
            changed = true;
        }
        changed
    }

    fn set_system_dark(&mut self, dark: bool) {
        self.system_dark = dark;
    }

    /// 切回设置窗口时仅在输入页立即重扫方案，其余页面置脏标记延迟至切回输入页再扫，避免焦点切换卡顿。
    fn set_active(&mut self, active: bool) {
        if active {
            if self.page == crate::page_id::PageId::Input {
                self.library.rescan_schemes_for(&self.config);
            } else {
                self.schemes_dirty = true;
            }
        }
    }

    fn spotlight(&self) -> Option<Key> {
        self.search.spotlight.map(|(key, _)| key)
    }

    fn spotlight_revision(&self) -> u64 {
        self.search.spotlight_revision
    }
}
