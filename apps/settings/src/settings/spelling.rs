//! 自定义拼写纠错的显式保存、判错和恢复，不记录输入内容。

use bamboo_slip::{Edit, TextEdit};
use yima_platform::{Config, MAX_SPELLING_RULE_BYTES, SpellingInputError, SpellingRulesConfig};

use crate::i18n::{tr, tr_args};

use super::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellingKind {
    Correction,
    Tolerant,
}

impl SpellingKind {
    const fn section(self) -> &'static str {
        match self {
            Self::Correction => "spelling_rules",
            Self::Tolerant => "tolerant_spelling_rules",
        }
    }

    pub const fn notice(self) -> &'static str {
        match self {
            Self::Correction => "spelling-rules",
            Self::Tolerant => "tolerant-spelling-rules",
        }
    }

    pub fn config(self, config: &Config) -> &SpellingRulesConfig {
        match self {
            Self::Correction => &config.spelling_rules,
            Self::Tolerant => &config.tolerant_spelling_rules,
        }
    }

    fn analyze(
        self,
        source: &str,
    ) -> Result<
        (
            Vec<yima_core::SpellingRule>,
            yima_platform::SpellingRulesSummary,
        ),
        SpellingInputError,
    > {
        match self {
            Self::Correction => SpellingRulesConfig::analyze(source),
            Self::Tolerant => SpellingRulesConfig::analyze_tolerant(source),
        }
    }
}

pub struct SpellingEditor {
    pub draft: TextEdit,

    pub saved_error: Option<SpellingInputError>,

    /// 开始编辑时看到的配置，保存前比较以免覆盖后来手改或导入的表。
    base: String,
}

impl SpellingEditor {
    pub(super) fn new(kind: SpellingKind, rules: &str) -> Self {
        let text = if rules.len() <= MAX_SPELLING_RULE_BYTES {
            rules
        } else {
            ""
        };
        Self {
            draft: TextEdit::multiline(text),
            saved_error: kind.analyze(rules).err(),
            base: rules.to_owned(),
        }
    }

    pub fn dirty(&self) -> bool {
        self.draft.text() != self.base
    }

    pub(super) fn sync(&mut self, kind: SpellingKind, rules: &str) {
        if self.dirty() {
            self.saved_error = kind.analyze(rules).err();
        } else if self.base != rules {
            *self = Self::new(kind, rules);
        }
    }
}

impl Settings {
    pub fn spelling_editor(&self, kind: SpellingKind) -> &SpellingEditor {
        match kind {
            SpellingKind::Correction => &self.spelling_editor,
            SpellingKind::Tolerant => &self.tolerant_spelling_editor,
        }
    }

    fn spelling_editor_mut(&mut self, kind: SpellingKind) -> &mut SpellingEditor {
        match kind {
            SpellingKind::Correction => &mut self.spelling_editor,
            SpellingKind::Tolerant => &mut self.tolerant_spelling_editor,
        }
    }

    pub(super) fn edit_spelling_rules(&mut self, kind: SpellingKind, edit: &Edit) {
        let mut draft = self.spelling_editor(kind).draft.clone();
        let copied = draft.apply(edit);
        if draft.text().len() > MAX_SPELLING_RULE_BYTES {
            self.spelling_notice(kind, SpellingInputError::TooLong);
            return;
        }
        self.spelling_editor_mut(kind).draft = draft;
        if let Some(copied) = copied {
            bamboo_slip::set_clipboard(&copied);
        }
    }

    pub(super) fn restore_spelling_rules(&mut self, kind: SpellingKind) {
        match Config::load(&self.path) {
            Ok(config) => {
                *self.spelling_editor_mut(kind) =
                    SpellingEditor::new(kind, &kind.config(&config).rules);
                self.reload();
            }
            Err(_) => self.spelling_notice_key(kind, "spelling.read_error"),
        }
    }

    pub(super) fn save_spelling_rules(&mut self, kind: SpellingKind) {
        let editor = self.spelling_editor(kind);
        let rules = editor.draft.text();
        let summary = match kind.analyze(rules) {
            Ok((_, summary)) => summary,
            Err(error) => {
                self.spelling_notice(kind, error);
                return;
            }
        };
        let Ok(latest) = Config::load(&self.path) else {
            self.spelling_notice_key(kind, "spelling.read_error");
            return;
        };
        if kind.config(&latest).rules != editor.base {
            self.spelling_notice_key(kind, "spelling.changed");
            return;
        }
        if Config::set_value(&self.path, kind.section(), "rules", rules).is_err() {
            self.spelling_notice_key(kind, "spelling.write_error");
            return;
        }
        let rules = rules.to_owned();
        let editor = self.spelling_editor_mut(kind);
        editor.base = rules;
        editor.saved_error = None;
        self.reload();
        if summary.derived + summary.skipped + summary.ambiguous == 0 {
            self.spelling_notice_key(kind, "spelling.saved");
        } else {
            self.notice = Some((
                kind.notice(),
                tr_args(
                    "spelling.saved_import",
                    &[
                        ("literal", &summary.literal),
                        ("derived", &summary.derived),
                        ("skipped", &summary.skipped),
                        ("ambiguous", &summary.ambiguous),
                    ],
                ),
            ));
        }
    }

    pub(super) fn toggle_spelling_rules(&mut self, kind: SpellingKind, enabled: bool) {
        let Ok(latest) = Config::load(&self.path) else {
            self.spelling_notice_key(kind, "spelling.read_error");
            return;
        };
        // 整张表还没填时也能打开；没有有效规则就不会产生候选。
        let empty = if enabled {
            match kind.analyze(&kind.config(&latest).rules) {
                Ok((rules, _)) => rules.is_empty(),
                Err(error) => {
                    self.spelling_notice(kind, error);
                    return;
                }
            }
        } else {
            false
        };
        if Config::set_bool(&self.path, kind.section(), "enabled", enabled).is_err() {
            self.spelling_notice_key(kind, "spelling.write_error");
            return;
        }
        self.reload();
        if empty {
            self.spelling_notice_key(
                kind,
                match kind {
                    SpellingKind::Correction => "spelling.empty_enabled",
                    SpellingKind::Tolerant => "spelling.tolerant_empty_enabled",
                },
            );
        }
    }

    fn spelling_notice_key(&mut self, kind: SpellingKind, key: &'static str) {
        self.notice = Some((kind.notice(), tr(key).to_owned()));
    }

    fn spelling_notice(&mut self, kind: SpellingKind, error: SpellingInputError) {
        self.notice = Some((kind.notice(), error_label(kind, error)));
    }
}

pub fn error_label(kind: SpellingKind, error: SpellingInputError) -> String {
    match error {
        SpellingInputError::TooLong => tr("spelling.too_long").to_owned(),
        SpellingInputError::TooMany => tr("spelling.too_many").to_owned(),
        SpellingInputError::Format(line) if kind == SpellingKind::Tolerant => {
            tr_args("spelling.tolerant_bad_format", &[("line", &line)])
        }
        SpellingInputError::Target(line) if kind == SpellingKind::Tolerant => {
            tr_args("spelling.tolerant_bad_target", &[("line", &line)])
        }
        SpellingInputError::Format(line) => tr_args("spelling.bad_format", &[("line", &line)]),
        SpellingInputError::Same(line) => tr_args("spelling.same", &[("line", &line)]),
        SpellingInputError::Duplicate(line) => tr_args("spelling.duplicate", &[("line", &line)]),
        SpellingInputError::Target(line) => tr_args("spelling.bad_target", &[("line", &line)]),
        SpellingInputError::Chain(line) => tr_args("spelling.chain", &[("line", &line)]),
        SpellingInputError::Rime(line) => tr_args("spelling.bad_rime", &[("line", &line)]),
        SpellingInputError::TargetOrChain => tr("spelling.target_chain").to_owned(),
    }
}
