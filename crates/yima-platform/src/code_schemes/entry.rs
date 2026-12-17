//! 找到的一套形码方案：还没读码表，只有名字、码表路径与规则。

use std::path::PathBuf;

use yima_core::{CodeInputMode, CodeScheme, DingRule, EmptyCodeAction};
use yima_dictionary::{CodeTable, DictionaryError};

use super::WUBI86;
use crate::{CodeRules, SchemeMeta};

/// 一套可用的形码方案。列表与设置页只要它；真要用时 [`Self::load`] 才读码表。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeSchemeEntry {
    /// 配置里 `[general] code` 写的值，也是用户目录下的目录名。
    pub id: String,

    pub label: String,

    pub meta: SchemeMeta,

    pub table: PathBuf,
    pub fixed3_table: Option<PathBuf>,
    pub(crate) missing_declared_fixed3: bool,
    pub(crate) table_override: Option<PathBuf>,
    pub(crate) fixed3_override: Option<PathBuf>,

    /// 用户导入的、给这套方案的形码词库（见 [`super::list_words`]），载入时并进码表。
    pub words: Vec<PathBuf>,

    pub auto_commit: bool,

    pub top: bool,

    /// 混输时满码唯一自动上屏，用户显式开启才生效。
    pub mixed_auto_commit: bool,

    /// 混输时优先形码候选，并将满码后的字母作为下一词首码。
    pub mixed_top: bool,

    /// 候选旁显示形码编码（方便学习或反查五笔编码）。
    pub show_code: bool,

    /// 纯形码满码空码后再敲字母自动清空错码重起。
    pub clear_on_empty: bool,

    /// `scheme.toml` 写了满码长度就是它，没写为 `None`（读码表时按最常见的编码长度算）。
    pub code_length: Option<usize>,

    /// 连续组词的取码规则；`wubi86` 启用 86 五笔规则，空串不生成词码。
    pub phrase_rule: String,

    /// 定长 / 顶功输入模式。
    pub input_mode: CodeInputMode,

    pub toggle_ding_mode: bool,

    pub ding_42: bool,

    /// 《顶功·集萃》大小码规则。
    pub ding_rule: DingRule,

    /// 纯形码空码动作。
    pub empty_action: EmptyCodeAction,

    /// 是不是随包的那套（设置页不给删）。用户目录里的同名方案盖过它时为 `false`。
    pub bundled: bool,
}

impl CodeSchemeEntry {
    /// 影响此方案候选的主码表、可替换单字表和附加词库。
    pub fn source_files(&self) -> impl Iterator<Item = &std::path::Path> {
        std::iter::once(&self.table)
            .chain(&self.fixed3_table)
            .chain(&self.table_override)
            .chain(&self.fixed3_override)
            .chain(&self.words)
            .map(PathBuf::as_path)
    }

    /// 用户在设置里改过的规则盖上去（见 [`CodeRules`]）。
    pub fn with_rules(mut self, rules: CodeRules) -> Self {
        self.auto_commit = rules.auto_commit.unwrap_or(self.auto_commit);
        self.top = rules.top.unwrap_or(self.top);
        self.mixed_auto_commit = rules.mixed_auto_commit.unwrap_or(self.mixed_auto_commit);
        self.mixed_top = rules.mixed_top.unwrap_or(self.mixed_top);
        self.show_code = rules.show_code.unwrap_or(self.show_code);
        self.clear_on_empty = rules.clear_on_empty.unwrap_or(self.clear_on_empty);
        if let Some(mode) = rules.input_mode() {
            self.input_mode = mode;
        }
        self.ding_rule = rules.apply_ding_rule(self.ding_rule);
        if let Some(action) = rules.empty_action_value() {
            self.empty_action = action;
        }
        self
    }

    pub(crate) fn validate_ding(&self) -> Result<(), DictionaryError> {
        if matches!(
            self.input_mode,
            CodeInputMode::DingSet | CodeInputMode::DingNoPattern
        ) {
            self.ding_rule
                .validate_for_mode(self.input_mode)
                .map_err(DictionaryError::InvalidDingRule)?;
        }
        Ok(())
    }

    fn audit_standard_yima(&self, table: &CodeTable, path: &std::path::Path) {
        if self.id != "yima"
            || self.input_mode != CodeInputMode::DingSet
            || self.ding_rule.category != yima_core::DingCategory::TwoKey
            || self.ding_rule.pattern != "AUB*"
        {
            return;
        }
        let mut total = 0;
        for (line, code) in table.codes_with_lines() {
            if code
                .chars()
                .enumerate()
                .any(|(position, key)| !self.ding_rule.allows(position, key))
            {
                total += 1;
                if total <= 8 {
                    tracing::warn!(file = %path.display(), line, code, "code does not match standard Yima template");
                }
            }
        }
        if total > 8 {
            tracing::warn!(file = %path.display(), total, "more codes do not match standard Yima template");
        }
    }

    /// 读码表并上用户的形码词库，装成 Core 的方案。词库坏了只记日志、跳过：一本词库不能拖垮整套方案。
    pub fn load(&self) -> Result<CodeScheme, DictionaryError> {
        self.load_internal(false)
    }

    /// 后台热载为可编译的自制主表生成命名二进制缓存。
    pub(crate) fn load_compiled(&self) -> Result<CodeScheme, DictionaryError> {
        if self.missing_declared_fixed3 {
            return Err(DictionaryError::Corrupt("missing configured fixed3 table"));
        }
        self.load_internal(true)
    }

    fn load_internal(&self, compile: bool) -> Result<CodeScheme, DictionaryError> {
        self.validate_ding()?;
        let mut table = self.load_main_table(super::SingleTable::Primary, &self.table, compile)?;
        self.audit_standard_yima(&table, &self.table);
        let mut fixed3 = self
            .fixed3_table
            .as_deref()
            .map(|path| self.load_main_table(super::SingleTable::Fixed3, path, compile))
            .transpose()?;
        for path in &self.words {
            match CodeTable::from_path(path) {
                Ok(words) => {
                    self.audit_standard_yima(&words, path);
                    if let Some(alternate) = &mut fixed3 {
                        alternate.merge(words.clone());
                    }
                    table.merge(words);
                }
                Err(error) if compile => return Err(error),
                Err(error) => {
                    tracing::warn!(file = %path.display(), %error, "failed to read code words dictionary, skipped");
                }
            }
        }
        let mut scheme = CodeScheme::new(self.log_key(), table);
        scheme.auto_commit = self.auto_commit;
        scheme.top = self.top;
        scheme.mixed_auto_commit = self.mixed_auto_commit;
        scheme.mixed_top = self.mixed_top;
        scheme.show_code = self.show_code;
        scheme.clear_on_empty = self.clear_on_empty;
        if let Some(table) = fixed3 {
            scheme.set_fixed3_table(table);
        }
        scheme.set_input_mode(self.input_mode);
        scheme.toggle_ding_mode = self.toggle_ding_mode;
        scheme.ding_42 = self.ding_42;
        scheme.ding_rule = self.ding_rule.clone();
        scheme.empty_action = self.empty_action;
        scheme.wubi_phrases = self.phrase_rule == "wubi86";
        if let Some(length) = self.code_length.filter(|length| *length > 0) {
            scheme.code_length = length;
        }
        Ok(scheme)
    }

    fn load_main_table(
        &self,
        variant: super::SingleTable,
        factory: &std::path::Path,
        compile: bool,
    ) -> Result<CodeTable, DictionaryError> {
        if let Some(path) = variant.override_path(self) {
            match variant.read_replacement(&self.id, path) {
                Ok((_, table)) => return Ok(table),
                Err(error) if compile => return Err(error.into()),
                Err(error) => {
                    tracing::warn!(%error, path = %path.display(), "invalid single-code override; fallback to shipped table")
                }
            }
        }
        if compile
            && !self.bundled
            && !yima_format::Container::is_qj(factory)
            && let Some(parent) = factory.parent()
        {
            use crate::scheme_dict_cache::{content_fingerprint, managed::ManagedCache};

            let cache = ManagedCache::new(parent, factory, "shape", &self.label);
            let content = content_fingerprint(factory)?;
            let open = |path: &std::path::Path| {
                let table = CodeTable::from_path(path)?;
                if table.is_empty() {
                    return Err(DictionaryError::Corrupt("empty shape code table"));
                }
                Ok(table)
            };
            if let Some(table) = cache.load_current(content, open) {
                return Ok(table);
            }
            return cache.publish(
                content,
                |stage| {
                    let path = stage.join("shape.ym");
                    open(factory)?.write_qj(&path, &yima_format::Metadata::default())?;
                    if content_fingerprint(factory)? != content {
                        return Err(DictionaryError::Corrupt("shape table changed during build"));
                    }
                    Ok(path)
                },
                open,
            );
        }
        CodeTable::from_path(factory)
    }

    /// 输入日志里的方案键：86 五笔沿用老日志的 `wubi`，其余就是方案 id。
    pub fn log_key(&self) -> String {
        if self.id == WUBI86 {
            "wubi".to_owned()
        } else {
            self.id.clone()
        }
    }
}
