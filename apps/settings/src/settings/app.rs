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

use crate::i18n::tr;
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
                | Message::TestCloud
                | Message::ApplyLlmPreset(_, _)
                | Message::CheckUpdate
                | Message::DownloadModel(_)
                | Message::DownloadDict(_)
                | Message::Import(_)
                | Message::ExportDict(_)
                | Message::VocabularyExport(_)
                | Message::ImportPhrases
                | Message::ImportSymbols
                | Message::ImportShortcodes { .. }
                | Message::ExportSystemWords { .. }
                | Message::ImportTips
                | Message::ImportReverse
                | Message::WebDav(_)
                | Message::ExportPhrases
                | Message::ImportOfflineModel
                | Message::ImportOfflineModelDir
                | Message::OpenModelsDir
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
                }
                Err(reason) => self.notice = Some((shortcut.title(), reason)),
            },
            Message::ResetShortcuts => self.reset_shortcuts(),
            Message::OpenPhrase(index) => self.open_phrase(index),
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
            Message::ImportPhrases => self.import_phrases(),
            Message::ImportShortcodes { global } => {
                let dialog = self
                    .file_dialog()
                    .set_title(if global { "导入全局简码表" } else { "导入当前方案简码表" })
                    .add_filter("简码表", &["txt", "tsv", "yaml", "yml"]);
                if let Some(src) = dialog.pick_file() {
                    let Some(user_dir) = crate::system::paths::user_dir() else {
                        self.notice = Some(("shortcodes", tr("common.no_data_dir").to_owned()));
                        return true;
                    };
                    match std::fs::read_to_string(&src) {
                        Ok(text) => {
                            let parsed = yima_core::ShortcodeTable::parse_text(&text);
                            if parsed.is_empty() {
                                self.notice = Some(("shortcodes", "未解析到有效简码条目（格式：编码<Tab>词条）".to_owned()));
                                return true;
                            }
                            let dir = user_dir.join("schemes").join("shortcodes");
                            let _ = std::fs::create_dir_all(&dir);
                            let scope = if global {
                                "global".to_owned()
                            } else {
                                self.config
                                    .general
                                    .code()
                                    .or_else(|| self.config.general.custom_shuangpin())
                                    .unwrap_or_else(|| self.config.general.scheme().key().to_owned())
                            };
                            let ext = if src.to_string_lossy().ends_with(".dict.yaml") {
                                "dict.yaml"
                            } else {
                                "tsv"
                            };
                            let dst = dir.join(format!("{scope}.{ext}"));
                            match std::fs::write(&dst, text) {
                                Ok(()) => {
                                    self.notice = Some((
                                        "shortcodes",
                                        format!("已导入 {} 条简码（作用域：{scope}），重载生效", parsed.len()),
                                    ));
                                }
                                Err(err) => {
                                    self.notice = Some(("shortcodes", format!("保存简码失败：{err}")));
                                }
                            }
                        }
                        Err(err) => {
                            self.notice = Some(("shortcodes", format!("读取简码文件失败：{err}")));
                        }
                    }
                }
            }
            Message::ExportSystemWords { yaml } => {
                let Some(user_dir) = crate::system::paths::user_dir() else {
                    self.notice = Some(("system_words_export", tr("common.no_data_dir").to_owned()));
                    return true;
                };
                let mut words: Vec<(String, Vec<String>, u32)> = Vec::new();
                let learning_dir = user_dir.join("learning");
                for fname in ["user-words.tsv", "user_words.dict.yaml"] {
                    let path = learning_dir.join(fname);
                    if let Ok(raw) = std::fs::read_to_string(&path) {
                        let body = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
                        let mut in_body = !body.lines().any(|l| l.trim() == "...");
                        for line in body.lines() {
                            let t = line.trim();
                            if !in_body {
                                if t == "..." { in_body = true; }
                                continue;
                            }
                            if t.is_empty() || t.starts_with('#') { continue; }
                            let cols: Vec<&str> = t.split('\t').map(str::trim).collect();
                            if cols.len() >= 2 && !cols[0].is_empty() && !cols[1].is_empty() {
                                let syls: Vec<String> = cols[1]
                                    .split_whitespace()
                                    .map(|s| s.split_once(|c: char| !c.is_ascii_alphanumeric()).map_or(s, |(h, _)| h).to_ascii_lowercase())
                                    .filter(|s| !s.is_empty())
                                    .collect();
                                let weight = cols.get(2).and_then(|w| w.parse::<u32>().ok()).unwrap_or(100);
                                if !syls.is_empty() && !words.iter().any(|(w, s, _)| w == cols[0] && s == &syls) {
                                    words.push((cols[0].to_owned(), syls, weight));
                                }
                            }
                        }
                    }
                }
                if words.is_empty() {
                    self.notice = Some(("system_words_export", "当前暂无可导出的系统/用户造词".to_owned()));
                    return true;
                }
                let default_name = if yaml { "yima_system_words.dict.yaml" } else { "yima_system_words.tsv" };
                let dialog = self
                    .file_dialog()
                    .set_title("导出系统造词（带方案编码）")
                    .set_file_name(default_name);
                if let Some(dst) = dialog.save_file() {
                    let sep = self.config.aux_code.separator_char();
                    let rule = self.config.general.user_word_code_rule_value();
                    let content = yima_core::export_words_with_codes(&words, yaml, |_| None, sep, rule);
                    match std::fs::write(&dst, content) {
                        Ok(()) => {
                            self.notice = Some(("system_words_export", format!("已导出 {} 条造词至 {}", words.len(), dst.display())));
                        }
                        Err(err) => {
                            self.notice = Some(("system_words_export", format!("导出失败：{err}")));
                        }
                    }
                }
            }
            Message::ImportSymbols => {
                let mut dialog = self
                    .file_dialog()
                    .set_title("导入符号引导表")
                    .add_filter("符号表", &["yaml", "yml", "txt"]);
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
                    let dst = schemes.join(yima_core::SYMBOLS_BIN_FILE);
                    match yima_core::compile_symbols_to_bin(&src, &dst) {
                        Ok(count) => {
                            // 若当前符号引导关闭，自动开启默认 `/`
                            if self.config.general.symbol_guide_key().is_none() {
                                self.write("general", "symbol_guide_key", "/");
                            }
                            self.notice = Some((
                                "symbol_guide",
                                format!(
                                    "已导入 {count} 组符号并存为 user\\schemes\\{}",
                                    yima_core::SYMBOLS_BIN_FILE
                                ),
                            ));
                        }
                        Err(err) => {
                            self.notice = Some(("symbol_guide", format!("导入符号表失败：{err}")));
                        }
                    }
                }
            }
            Message::ImportTips => {
                let mut dialog = self
                    .file_dialog()
                    .set_title("导入超级 Tips 文件")
                    .add_filter("Tips 文件", &["txt", "yaml", "yml"]);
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
                    let dst = schemes.join(yima_core::TIPS_BIN_FILE);
                    match yima_core::compile_tips_to_bin(&src, &dst) {
                        Ok(count) => {
                            self.write("super_tips", "enabled", true);
                            self.notice = Some((
                                "super_tips",
                                format!(
                                    "已导入 {count} 条 Super Tips 并存为 user\\schemes\\{}",
                                    yima_core::TIPS_BIN_FILE
                                ),
                            ));
                        }
                        Err(err) => {
                            self.notice = Some(("super_tips", format!("导入 Tips 失败：{err}")));
                        }
                    }
                }
            }
            Message::ImportReverse => {
                let mut dialog = self
                    .file_dialog()
                    .set_title("导入 Rime 多路反查词典 (.dict.yaml / .tsv)")
                    .add_filter("Rime 反查词典", &["yaml", "yml", "tsv", "txt"]);
                if let Some(schemes) = crate::system::paths::user_dir().map(|d| d.join("schemes"))
                    && schemes.is_dir()
                {
                    dialog = dialog.set_directory(schemes);
                }
                if let Some(src) = dialog.pick_file() {
                    let Some(rev_dir) =
                        crate::system::paths::user_dir().map(|d| d.join("reverse"))
                    else {
                        self.notice =
                            Some(("reverse_lookup", tr("common.no_data_dir").to_owned()));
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
                    let dst = rev_dir.join(format!("{stem}.ymrev"));
                    match yima_core::compile_reverse_to_bin(&src, &dst) {
                        Ok(count) => {
                            self.write("reverse_lookup", "enabled", true);
                            self.notice = Some((
                                "reverse_lookup",
                                format!("已导入 {count} 条反查词条并存为 user\\reverse\\{stem}.ymrev"),
                            ));
                        }
                        Err(err) => {
                            self.notice =
                                Some(("reverse_lookup", format!("导入反查词典失败：{err}")));
                        }
                    }
                }
            }
            Message::ExportPhrases => self.export_phrases(),
            Message::ImportTheme => self.import_theme(),
            Message::ImportConfig => self.import_config(),
            Message::ExportConfig => self.export_config(),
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
                if let Err(error) = library::remove(kind, &stem) {
                    self.notice = Some((kind.slot(), error));
                }
                self.library = Library::scan();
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
            Message::CopyMarker(symbol) => {
                let feedback = if bamboo_slip::try_set_clipboard(symbol) {
                    crate::i18n::tr_args("candidates.marker_copied", &[("symbol", &symbol)])
                } else {
                    tr("candidates.marker_copy_failed").to_owned()
                };
                self.notice = Some(("marker-copy", feedback));
            }
            Message::Edit(id, edit) => {
                if id == FieldId::VocabularySearch
                    && let Some(vocabulary) = self.vocabulary.as_mut()
                {
                    vocabulary.page = 0;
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
                if dict_remove_armed.as_ref() != Some(&id) {
                    self.dict_remove_armed = Some(id);
                } else if let Some(entry) = self.dict_index.entry(&id) {
                    let stem = entry.stem();
                    let removed = if entry.glossary_language().is_some() {
                        library::remove_glossary(&stem)
                    } else {
                        library::remove(library::Kind::Dictionary, &stem)
                    };
                    if let Err(error) = removed {
                        self.notice = Some(("dicts_download", error));
                    }
                    self.library = Library::scan();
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
                            Some(("offline_model", "正在导入本地模型包…".to_owned()));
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
            Message::ApplyLlmPreset(base_url, model) => {
                self.write("predict", "base_url", base_url);
                self.write("predict", "model", model);
                self.write("predict", "enabled", true);
                if base_url.contains("11434") {
                    self.write("model", "ollama_model", model);
                }
                self.notice = Some((
                    "cloud",
                    format!("已应用本地预设：{model}（{base_url}，本机环回地址免 API Key）"),
                ));
            }
            Message::PickOctagramDir => {
                if let Some(dir) = self
                    .file_dialog()
                    .set_title("选择包含万象 / Rime .gram 语法模型的文件夹")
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
            Message::ToggleOllamaService => {
                let host = self.config.model.ollama_host.clone();
                let dir = self.config.model.ollama_dir.clone();
                if self.ollama.is_running() {
                    let msg = self.ollama.stop(&host);
                    self.notice = Some(("ollama", msg));
                } else {
                    if !self.config.model.ollama_enabled {
                        self.write("model", "ollama_enabled", true);
                    }
                    let msg = match self.ollama.start(&dir, &host) {
                        Ok(ok) => ok,
                        Err(err) => err,
                    };
                    self.notice = Some(("ollama", msg));
                }
            }
            Message::PickOllamaDir => {
                if let Some(dir) = self
                    .file_dialog()
                    .set_title("选择便携版 Ollama 所在文件夹（含 ollama.exe）")
                    .pick_folder()
                {
                    let dir_str = dir.to_string_lossy().into_owned();
                    self.write("model", "ollama_dir", dir_str.clone());
                    let msg = if super::ollama::resolve_ollama_bin(&dir_str).is_some() {
                        format!("已指定便携版 Ollama 目录：{dir_str}（模型将自动存于其 models 子目录）")
                    } else {
                        format!("已保存目录，但未在 {dir_str} 内找到 ollama.exe")
                    };
                    self.notice = Some(("ollama", msg));
                }
            }
            Message::ClearOllamaDir => {
                self.write("model", "ollama_dir", "");
                self.notice = Some(("ollama", "已清除便携目录，将回退使用系统 PATH 中的 ollama".to_owned()));
            }
            Message::PullOllamaModel => {
                let dir = self.config.model.ollama_dir.clone();
                let host = self.config.model.ollama_host.clone();
                let model = if !self.config.predict.model.trim().is_empty()
                    && self.config.predict.base_url.contains("11434")
                {
                    self.config.predict.model.clone()
                } else {
                    self.config.model.ollama_model.clone()
                };
                if !self.config.model.ollama_enabled {
                    self.write("model", "ollama_enabled", true);
                }
                self.write("model", "ollama_model", model.clone());
                let msg = match self.ollama.start_pull(&dir, &host, &model, self.waker.clone()) {
                    Ok(ok) => ok,
                    Err(err) => err,
                };
                self.notice = Some(("ollama", msg));
            }
            Message::RefreshOllamaStatus => {
                let host = self.config.model.ollama_host.clone();
                self.ollama.refresh(&host);
                self.refresh_octagram_status();
                let state = if self.ollama.is_running() {
                    "Ollama 服务运行中"
                } else {
                    "Ollama 服务未启动"
                };
                self.notice = Some(("ollama", state.to_owned()));
            }
            Message::WebDav(action) => {
                if !self.webdav.running() {
                    let Some(user_dir) = self.path.parent().map(std::path::Path::to_path_buf) else {
                        self.notice = Some(("webdav", tr("common.no_data_dir").to_owned()));
                        return true;
                    };
                    let password = yima_platform::load_webdav_password(&user_dir).unwrap_or_default();
                    let creds = yima_download::webdav::WebDavCredentials {
                        url: self.config.webdav.url.clone(),
                        username: self.config.webdav.username.clone(),
                        password,
                    };
                    let text = match self.webdav.start(action, creds, user_dir, self.waker.clone()) {
                        Ok(()) => "正在连接 WebDAV 执行同步…".to_owned(),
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
                            "与当前翻页键冲突，请先修改翻页键或选择其他键对".to_owned(),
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
                        "与以词定字键对冲突，请先修改以词定字键对".to_owned(),
                    ));
                    return true;
                }
                if section == "general" && key == "theme" {
                    self.migrate_legacy_font();
                }
                self.write(section, key, value);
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
                    let sec = format!("code.{id}");
                    self.write(&sec, "mode", preset.mode);
                    self.write(&sec, "ding_category", preset.category.key());
                    self.write(&sec, "ding_major_keys", preset.major_keys);
                    self.write(&sec, "ding_minor_keys", preset.minor_keys);
                    self.write(&sec, "ding_pattern", preset.pattern);
                    self.write(&sec, "unique_auto_commit_len", preset.unique_auto_commit_len as i64);
                    self.write(&sec, "no_conflict_top", preset.no_conflict_top);
                    self.write(&sec, "forbid_minor_start", preset.forbid_minor_start);
                    self.notice = Some(("code_ding", format!("已套用顶功预设：{}", preset.name)));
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
                            "部分统计文件清除失败".to_owned()
                        } else {
                            "已清除统计数据".to_owned()
                        },
                    ));
                }
            }
            Message::OpenSchemesDir => {
                if let Some(dirs) = crate::system::paths::user_dirs() {
                    let dir = dirs.custom().join("schemes");
                    let _ = std::fs::create_dir_all(&dir);
                    if let Err(error) = action::open(&dir.to_string_lossy()) {
                        tracing::warn!(%error, path = %dir.display(), "打开方案目录失败");
                    }
                }
            }
            Message::ApplyAndReloadSchemes => {
                // 提交输入页待定字段并刷新方案库，再写回配置时间戳通知 YimaServer 立即重载
                for field in [FieldId::AuxSeparator, FieldId::AuxAlphabet, FieldId::FuzzyCustom] {
                    self.commit(field);
                }
                self.library.rescan_schemes();
                if let Ok(raw) = std::fs::read_to_string(&self.path) {
                    let _ = yima_core::storage::write_atomic(&self.path, |w| {
                        std::io::Write::write_all(w, raw.as_bytes())
                    });
                }
                self.reload();
                self.notice = Some(("schemes_reload", "已保存并触发输入法重载方案".to_owned()));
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
                    // 收在展开卡片里的一项先把卡片打开，跳过去才看得见
                    if let Some(region) = hit.region
                        && !self.expanded.contains(&region)
                    {
                        self.expanded.push(region);
                    }
                    self.update(Message::Page(hit.page));
                    self.spotlight(hit.key);
                    // Windows 的结果是搜索框下的浮层，跳过去就收起；侧栏里的结果留着接着点
                    if view::look::current() == Look::Fluent {
                        self.search.clear();
                    }
                }
            }
            Message::Quit => return false,
        }
        true
    }

    /// 界面语言在侧栏里换了，汉字的地区字形跟着换（繁体中文界面用台湾字形）。
    fn locale(&self) -> Option<&str> {
        Some(yima_platform::glyph_locale::ui_glyph_locale())
    }

    fn setup(&mut self, text: &mut TextPainter) {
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
        if let Some(text) = self.cloud_test.finish() {
            self.notice = Some(("cloud", text));
            changed = true;
        }
        if let Some(text) = self.ollama.poll_pull(&self.config.model.ollama_host) {
            self.notice = Some(("ollama", text));
            changed = true;
        } else if self.ollama.pulling() {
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
                self.library = Library::scan();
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
                        format!("已导入并启用模型「{}」", installed.model_id),
                    ));
                }
                Err(error) => {
                    if self.paused_for_offline_import {
                        self.paused_for_offline_import = false;
                        self.write("model", "enabled", true);
                    }
                    self.notice = Some((
                        "offline_model",
                        format!("导入本地模型包失败：{}", describe(&error)),
                    ));
                }
            }
            changed = true;
        }
        if let Some(text) = self.update.finish(&self.config.update) {
            self.notice = Some(("update", text));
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

    /// 切回设置窗口时重扫输入方案：用户多半是刚在访达 / 资源管理器里往 `schemes/` 放了方案。
    fn set_active(&mut self, active: bool) {
        if active {
            self.library.rescan_schemes();
        }
    }

    fn spotlight(&self) -> Option<Key> {
        self.search.spotlight.map(|(key, _)| key)
    }
}
