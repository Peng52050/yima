//! 单文件读取 Rime `.yaml`（`*.schema.yaml` / `*.custom.yaml`）配置并自动分流导入到 `config.toml` 与引导符号表。
//! 写入 `config.toml` 前自动生成 `config.toml.bak` 备份；不自动执行会覆盖用户码表或外挂插件的路径项。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use yima_core::punctuation::RimePunctuation;
use yima_core::{
    CustomRule, DEFAULT_RIME_SUPER_ABBREV_RULES, compile_rime_derivations,
    compile_rime_super_abbrev, compile_rime_tolerant_derivations,
};

use crate::config::{Config, DEFAULT_PAGE_SIZE, PAGE_KEY_OPTIONS};

const MAX_RIME_YAML_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtractedRimeConfig {
    pub fuzzy_custom: Vec<String>,
    pub tolerant_rules: Vec<String>,
    pub correction_rules: Vec<String>,
    pub super_abbrev_rules: Vec<String>,
    pub punctuation_yaml: Option<String>,
    pub punctuation_count: usize,
    pub symbols_yaml: Option<String>,
    pub page_size: Option<usize>,
    pub page_keys: Option<&'static str>,
    pub default_english: Option<bool>,
    pub full_width_punctuation: Option<bool>,
    pub emoji_count: Option<u8>,
    pub english_in_chinese: Option<bool>,
    pub delimiter_single_char_first: Option<&'static str>,
    pub traditional_variant: Option<&'static str>,
    pub spelling_correction: Option<bool>,
    pub learning: Option<bool>,
    pub auto_word_mode: Option<&'static str>,
    pub layout: Option<&'static str>,
    pub preedit: Option<&'static str>,
    pub pair_custom: Vec<String>,
    pub import_presets: Vec<String>,
    pub companion_user_dicts: Vec<String>,
    pub ignored_algebra_count: usize,
    pub unmapped_hints: Vec<String>,
}

impl ExtractedRimeConfig {
    pub fn is_empty(&self) -> bool {
        self.fuzzy_custom.is_empty()
            && self.tolerant_rules.is_empty()
            && self.correction_rules.is_empty()
            && self.super_abbrev_rules.is_empty()
            && self.punctuation_yaml.is_none()
            && self.symbols_yaml.is_none()
            && self.page_size.is_none()
            && self.page_keys.is_none()
            && self.default_english.is_none()
            && self.full_width_punctuation.is_none()
            && self.emoji_count.is_none()
            && self.english_in_chinese.is_none()
            && self.delimiter_single_char_first.is_none()
            && self.traditional_variant.is_none()
            && self.spelling_correction.is_none()
            && self.learning.is_none()
            && self.auto_word_mode.is_none()
            && self.layout.is_none()
            && self.preedit.is_none()
            && self.pair_custom.is_empty()
            && self.import_presets.is_empty()
            && self.companion_user_dicts.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RimeImportReport {
    pub source_name: String,
    pub backup_path: Option<PathBuf>,
    pub fuzzy_added: usize,
    pub tolerant_added: usize,
    pub correction_added: usize,
    pub super_abbrev_added: usize,
    pub punctuation_count: usize,
    pub symbols_count: usize,
    pub semicolon_added: usize,
    pub shortcodes_added: usize,
    pub pairs_added: usize,
    pub page_size: Option<usize>,
    pub page_keys: Option<&'static str>,
    pub switches_applied: usize,
    pub companion_files: Vec<String>,
    pub unmapped_hints: Vec<String>,
}

/// 从 Rime `.schema.yaml` 或 `.custom.yaml` 提取可映射的配置分片。
pub fn extract_rime_config(source: &str) -> ExtractedRimeConfig {
    let mut algebra_lines = Vec::new();
    let mut full_shape_lines = Vec::new();
    let mut half_shape_lines = Vec::new();
    let mut symbol_lines = Vec::new();
    let mut binding_lines = Vec::new();
    let mut pair_custom = Vec::new();
    let mut pair_seen = BTreeSet::new();
    let mut import_presets = Vec::new();
    let mut companion_user_dicts = Vec::new();
    let mut unmapped_hints = Vec::new();

    let mut page_size: Option<usize> = None;
    let mut default_english: Option<bool> = None;
    let mut full_width_punctuation: Option<bool> = None;
    let mut emoji_count: Option<u8> = None;
    let mut english_in_chinese: Option<bool> = None;
    let mut delimiter_single_char_first: Option<&'static str> = None;
    let mut traditional_variant: Option<&'static str> = None;
    let mut spelling_correction: Option<bool> = None;
    let mut learning: Option<bool> = None;
    let mut auto_word_mode: Option<&'static str> = None;
    let mut layout: Option<&'static str> = None;
    let mut preedit: Option<&'static str> = None;

    let mut top_section: Option<&'static str> = None;
    let mut top_indent: usize = 0;
    let mut sub_section: Option<&'static str> = None;
    let mut sub_indent: usize = 0;

    // `switches:` 列表项状态（每项由 `- name:` 或 `- options:` 开启）
    let mut switch_key: Option<String> = None;
    let mut in_lua_hint = false;

    for raw in source.lines() {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();

        if trimmed == "patch:" {
            top_section = None;
            sub_section = None;
            switch_key = None;
            continue;
        }

        if let Some((key, val)) = split_yaml_key(trimmed) {
            if matches!(
                key,
                "speller"
                    | "punctuator"
                    | "menu"
                    | "key_binder"
                    | "schema"
                    | "switches"
                    | "translator"
                    | "add_user_dict"
                    | "custom_phrase"
                    | "abbrev_phrase"
                    | "style"
                    | "paired_symbols"
                    | "engine"
            ) && val.is_empty()
                && (top_section.is_none() || indent <= top_indent)
            {
                top_section = Some(match key {
                    "speller" => "speller",
                    "punctuator" => "punctuator",
                    "menu" => "menu",
                    "key_binder" => "key_binder",
                    "switches" => "switches",
                    "translator" => "translator",
                    "add_user_dict" => "add_user_dict",
                    "custom_phrase" => "custom_phrase",
                    "abbrev_phrase" => "abbrev_phrase",
                    "style" => "style",
                    "paired_symbols" => "paired_symbols",
                    "engine" => "engine",
                    _ => "other",
                });
                top_indent = indent;
                sub_section = None;
                switch_key = None;
                continue;
            }
            if let Some((parent, child)) = key.split_once('/') {
                top_section = Some("patch");
                top_indent = indent;
                switch_key = None;
                sub_section = match (parent, child) {
                    ("speller", "algebra") => Some("algebra"),
                    ("punctuator", "full_shape") => Some("full_shape"),
                    ("punctuator", "half_shape") => Some("half_shape"),
                    ("punctuator", "symbols") => Some("symbols"),
                    ("punctuator", "import_preset") => {
                        let preset = unquote_yaml(val);
                        if !preset.is_empty() && !import_presets.contains(&preset) {
                            import_presets.push(preset);
                        }
                        None
                    }
                    ("key_binder", "bindings") => Some("bindings"),
                    ("menu", "page_size") => {
                        if let Some(ps) = parse_page_size(val) {
                            page_size = Some(ps);
                        }
                        None
                    }
                    ("translator", "enable_correction") => {
                        spelling_correction = parse_yaml_bool(val);
                        None
                    }
                    ("translator", "enable_user_dict") => {
                        learning = parse_yaml_bool(val);
                        None
                    }
                    ("translator", "enable_auto_phrase") | ("add_user_dict", "enable_auto_phrase") => {
                        if let Some(on) = parse_yaml_bool(val) {
                            auto_word_mode = Some(if on { "auto" } else { "explicit_only" });
                        }
                        None
                    }
                    ("style", "horizontal") => {
                        layout = parse_yaml_bool(val).map(|h| if h { "horizontal" } else { "vertical" });
                        None
                    }
                    ("style", "inline_preedit") => {
                        preedit = parse_yaml_bool(val).map(|i| if i { "inline" } else { "window" });
                        None
                    }
                    ("paired_symbols", "symkey") => Some("symkey"),
                    _ => None,
                };
                sub_indent = indent;
                continue;
            }
            if top_section.is_some() && indent <= top_indent {
                top_section = None;
                sub_section = None;
                switch_key = None;
            }
            if sub_section.is_some() && indent <= sub_indent {
                sub_section = None;
            }
            match (top_section, key) {
                (Some("speller"), "algebra") if val.is_empty() => {
                    sub_section = Some("algebra");
                    sub_indent = indent;
                    continue;
                }
                (Some("punctuator"), "full_shape") if val.is_empty() => {
                    sub_section = Some("full_shape");
                    sub_indent = indent;
                    continue;
                }
                (Some("punctuator"), "half_shape") if val.is_empty() => {
                    sub_section = Some("half_shape");
                    sub_indent = indent;
                    continue;
                }
                (Some("punctuator"), "symbols") if val.is_empty() => {
                    sub_section = Some("symbols");
                    sub_indent = indent;
                    continue;
                }
                (Some("punctuator"), "import_preset") => {
                    let preset = unquote_yaml(val);
                    if !preset.is_empty() && !import_presets.contains(&preset) {
                        import_presets.push(preset);
                    }
                    continue;
                }
                (Some("key_binder"), "bindings") if val.is_empty() => {
                    sub_section = Some("bindings");
                    sub_indent = indent;
                    continue;
                }
                (Some("menu"), "page_size") => {
                    if let Some(ps) = parse_page_size(val) {
                        page_size = Some(ps);
                    }
                    continue;
                }
                (Some("translator"), "enable_correction") => {
                    spelling_correction = parse_yaml_bool(val);
                    continue;
                }
                (Some("translator"), "enable_user_dict") => {
                    learning = parse_yaml_bool(val);
                    continue;
                }
                (Some("translator"), "enable_auto_phrase")
                | (Some("add_user_dict"), "enable_auto_phrase") => {
                    if let Some(on) = parse_yaml_bool(val) {
                        auto_word_mode = Some(if on { "auto" } else { "explicit_only" });
                    }
                    continue;
                }
                (Some("custom_phrase"), "user_dict") | (Some("abbrev_phrase"), "dictionary") => {
                    let dict = unquote_yaml(val);
                    if !dict.is_empty() && !companion_user_dicts.contains(&dict) {
                        companion_user_dicts.push(dict);
                    }
                    continue;
                }
                (Some("style"), "horizontal") => {
                    layout = parse_yaml_bool(val).map(|h| if h { "horizontal" } else { "vertical" });
                    continue;
                }
                (Some("style"), "inline_preedit") => {
                    preedit = parse_yaml_bool(val).map(|i| if i { "inline" } else { "window" });
                    continue;
                }
                (Some("paired_symbols"), "symkey") if val.is_empty() => {
                    sub_section = Some("symkey");
                    sub_indent = indent;
                    continue;
                }
                (Some("switches"), "reset") => {
                    if let (Some(sw), Some(r)) = (switch_key.as_deref(), parse_switch_reset(val)) {
                        match sw {
                            "ascii_mode" => default_english = Some(r != 0),
                            "ascii_punct" => full_width_punctuation = Some(r == 0),
                            "emoji" => emoji_count = Some(if r != 0 { 1 } else { 0 }),
                            "english" => english_in_chinese = Some(r != 0),
                            "char_priority" => {
                                delimiter_single_char_first =
                                    Some(if r != 0 { "aux_and_trailing" } else { "off" });
                            }
                            "trad_group" => {
                                traditional_variant = match r {
                                    0 => Some("off"),
                                    1 => Some("s2t"),
                                    2 => Some("s2hk"),
                                    3 => Some("s2tw"),
                                    _ => None,
                                };
                            }
                            _ => {}
                        }
                    }
                    continue;
                }
                _ => {}
            }
        }

        if top_section == Some("switches")
            && let Some(item) = trimmed.strip_prefix("- ")
        {
            if let Some((k, v)) = split_yaml_key(item.trim()) {
                match k {
                    "name" => switch_key = Some(unquote_yaml(v)),
                    "options" if v.contains("s2t") || v.contains("s2hk") || v.contains("s2tw") => {
                        switch_key = Some("trad_group".to_owned());
                    }
                    _ => switch_key = None,
                }
            }
            continue;
        }
        if top_section == Some("engine") && trimmed.contains("lua_") && !in_lua_hint {
            in_lua_hint = true;
            unmapped_hints.push("Rime Lua 滤镜/处理器插件需由逸码原生功能替代".to_owned());
        }

        if sub_section.is_some() && indent <= sub_indent {
            sub_section = None;
        }
        match sub_section {
            Some("algebra") => {
                if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix('-')) {
                    let rule = unquote_yaml(item.trim());
                    if !rule.is_empty() {
                        algebra_lines.push(rule);
                    }
                }
            }
            Some("full_shape") => full_shape_lines.push(format!("  {trimmed}")),
            Some("half_shape") => half_shape_lines.push(format!("  {trimmed}")),
            Some("symbols") => symbol_lines.push(format!("  {trimmed}")),
            Some("bindings") => binding_lines.push(trimmed.to_owned()),
            Some("symkey") => {
                if let Some((_key, val_raw)) = split_yaml_key(trimmed) {
                    let val = unquote_yaml(val_raw);
                    if let Some(pair) = normalize_rime_pair_rule(&val)
                        && pair_seen.insert(pair.clone())
                    {
                        pair_custom.push(pair);
                    }
                }
            }
            _ => {}
        }
    }

    let mut fuzzy_custom = Vec::new();
    let mut fuzzy_seen = BTreeSet::new();
    let mut tolerant_rules = Vec::new();
    let mut tolerant_seen = BTreeSet::new();
    let mut correction_rules = Vec::new();
    let mut correction_seen = BTreeSet::new();
    let mut super_abbrev_rules = Vec::new();
    let mut super_abbrev_seen = BTreeSet::new();
    let mut ignored_algebra_count = 0usize;

    for line in &algebra_lines {
        if is_ignored_rime_internal_algebra(line) {
            ignored_algebra_count += 1;
            continue;
        }
        let mut matched_fuzzy = false;
        for pair in extract_fuzzy_pairs_from_algebra(line) {
            if fuzzy_seen.insert(pair.clone()) {
                fuzzy_custom.push(pair);
            }
            matched_fuzzy = true;
        }
        if matched_fuzzy {
            continue;
        }
        let trimmed = line.trim();
        if (trimmed.starts_with("erase/") || trimmed.starts_with("abbrev/"))
            && compile_rime_super_abbrev(&[trimmed]).is_ok_and(|prof| prof.matched_rules > 0)
        {
            if super_abbrev_seen.insert(trimmed.to_owned()) {
                super_abbrev_rules.push(trimmed.to_owned());
            }
            continue;
        }
        let body = normalize_algebra_for_compiler(line);
        if body.is_empty() {
            continue;
        }
        let slice = [body.as_str()];
        if compile_rime_tolerant_derivations(&slice)
            .is_ok_and(|rep| rep.warnings.is_empty() && !rep.rules.is_empty())
        {
            if tolerant_seen.insert(body.clone()) {
                tolerant_rules.push(body);
            }
        } else if compile_rime_derivations(&slice)
            .is_ok_and(|rep| rep.warnings.is_empty() && !rep.rules.is_empty())
            && correction_seen.insert(body.clone())
        {
            correction_rules.push(body);
        } else {
            ignored_algebra_count += 1;
        }
    }
    if ignored_algebra_count > 0 {
        unmapped_hints.push(format!(
            "已自动过滤 {ignored_algebra_count} 条 Rime 内部派生/Lua 占位规则（如 xform）"
        ));
    }

    let mut punct_buf = String::new();
    if !full_shape_lines.is_empty() {
        punct_buf.push_str("full_shape:\n");
        for l in &full_shape_lines {
            punct_buf.push_str(l);
            punct_buf.push('\n');
        }
    }
    if !half_shape_lines.is_empty() {
        punct_buf.push_str("half_shape:\n");
        for l in &half_shape_lines {
            punct_buf.push_str(l);
            punct_buf.push('\n');
        }
    }
    let (punctuation_yaml, punctuation_count) = if punct_buf.is_empty() {
        (None, 0)
    } else if let Ok(parsed) = RimePunctuation::parse(&punct_buf) {
        let (full, half, _) = parsed.counts();
        if full + half > 0 {
            (Some(punct_buf), full + half)
        } else {
            (None, 0)
        }
    } else {
        (None, 0)
    };

    let symbols_yaml = (!symbol_lines.is_empty()).then(|| {
        let mut buf = String::from("symbols:\n");
        for l in &symbol_lines {
            buf.push_str(l);
            buf.push('\n');
        }
        buf
    });

    let page_keys = extract_page_keys(&binding_lines);

    ExtractedRimeConfig {
        fuzzy_custom,
        tolerant_rules,
        correction_rules,
        super_abbrev_rules,
        punctuation_yaml,
        punctuation_count,
        symbols_yaml,
        page_size,
        page_keys,
        default_english,
        full_width_punctuation,
        emoji_count,
        english_in_chinese,
        delimiter_single_char_first,
        traditional_variant,
        spelling_correction,
        learning,
        auto_word_mode,
        layout,
        preedit,
        pair_custom,
        import_presets,
        companion_user_dicts,
        ignored_algebra_count,
        unmapped_hints,
    }
}

/// 读取 Rime `.yaml` 文件、自动备份 `config.toml.bak` 并分流写入各目标配置项（支持同目录关联文件）。
pub fn import_rime_config_file(
    source_path: &Path,
    config_path: &Path,
    schemes_dir: Option<&Path>,
) -> Result<(Config, RimeImportReport), String> {
    let meta = fs::metadata(source_path).map_err(|e| format!("无法读取文件：{e}"))?;
    if meta.len() > MAX_RIME_YAML_BYTES as u64 {
        return Err("文件超过 2 MiB 上限".to_owned());
    }
    let text = fs::read_to_string(source_path).map_err(|e| format!("读取失败：{e}"))?;
    let mut extracted = extract_rime_config(&text);
    let mut companion_files = Vec::new();
    let mut companion_semi_raw: Vec<String> = Vec::new();
    let mut companion_short_raw: Vec<String> = Vec::new();

    if let Some(dir) = source_path.parent() {
        for preset in extracted.import_presets.clone() {
            let candidate = dir.join(format!("{preset}.yaml"));
            if candidate.is_file()
                && fs::metadata(&candidate).is_ok_and(|m| m.len() <= MAX_RIME_YAML_BYTES as u64)
                && let Ok(sub_text) = fs::read_to_string(&candidate)
            {
                companion_files.push(format!("{preset}.yaml"));
                let sub = extract_rime_config(&sub_text);
                if extracted.punctuation_yaml.is_none() && sub.punctuation_yaml.is_some() {
                    extracted.punctuation_yaml = sub.punctuation_yaml;
                    extracted.punctuation_count = sub.punctuation_count;
                }
                if extracted.symbols_yaml.is_none() && sub.symbols_yaml.is_some() {
                    extracted.symbols_yaml = sub.symbols_yaml;
                }
            }
        }
        for dict_name in extracted.companion_user_dicts.clone() {
            for ext in ["txt", "dict.yaml"] {
                let candidate = dir.join(format!("{dict_name}.{ext}"));
                if candidate.is_file()
                    && fs::metadata(&candidate).is_ok_and(|m| m.len() <= MAX_RIME_YAML_BYTES as u64)
                    && let Ok(raw) = fs::read_to_string(&candidate)
                {
                    let split = yima_core::split_semicolon_and_shortcodes(&raw);
                    if split.semicolon_count > 0 {
                        companion_semi_raw.push(split.semicolon_source);
                    }
                    if split.shortcode_count > 0 {
                        companion_short_raw.push(split.shortcode_source);
                    }
                    if split.semicolon_count > 0 || split.shortcode_count > 0 {
                        companion_files.push(format!("{dict_name}.{ext}"));
                    }
                    break;
                }
            }
        }
    }

    if extracted.is_empty() && companion_semi_raw.is_empty() && companion_short_raw.is_empty() {
        return Err(
            "未识别到可导入的 Rime 配置段（switches、speller/algebra、punctuator、translator、paired_symbols、menu 或 key_binder）"
                .to_owned(),
        );
    }

    let backup_path = if config_path.is_file() {
        let bak = config_path.with_extension("toml.bak");
        fs::copy(config_path, &bak).map_err(|e| format!("备份 config.toml 失败：{e}"))?;
        Some(bak)
    } else {
        None
    };

    let current = Config::load(config_path).unwrap_or_default();
    let mut edits: Vec<(&'static str, &'static str, toml_edit::Value)> = Vec::new();
    let mut fuzzy_added = 0usize;
    let mut tolerant_added = 0usize;
    let mut correction_added = 0usize;
    let mut super_abbrev_added = 0usize;
    let mut pairs_added = 0usize;
    let mut switches_applied = 0usize;

    if !extracted.fuzzy_custom.is_empty() {
        let mut merged = current.fuzzy.custom.clone();
        let mut existing: BTreeSet<String> = merged.iter().cloned().collect();
        for rule in &extracted.fuzzy_custom {
            if existing.insert(rule.clone()) {
                merged.push(rule.clone());
                fuzzy_added += 1;
            }
        }
        let mut array = toml_edit::Array::new();
        for item in &merged {
            array.push(item.as_str());
        }
        edits.push(("fuzzy", "custom", toml_edit::Value::Array(array)));
        edits.push(("fuzzy", "enabled", toml_edit::Value::from(true)));
    }

    if !extracted.tolerant_rules.is_empty() {
        let (merged, added) =
            merge_rule_lines(&current.tolerant_spelling_rules.rules, &extracted.tolerant_rules);
        tolerant_added = added;
        edits.push((
            "tolerant_spelling_rules",
            "rules",
            toml_edit::Value::from(merged),
        ));
        edits.push((
            "tolerant_spelling_rules",
            "enabled",
            toml_edit::Value::from(true),
        ));
        edits.push(("general", "tolerant_spelling", toml_edit::Value::from(true)));
    }

    if !extracted.correction_rules.is_empty() {
        let (merged, added) =
            merge_rule_lines(&current.spelling_rules.rules, &extracted.correction_rules);
        correction_added = added;
        edits.push(("spelling_rules", "rules", toml_edit::Value::from(merged)));
        edits.push(("spelling_rules", "enabled", toml_edit::Value::from(true)));
        edits.push(("general", "spelling_correction", toml_edit::Value::from(true)));
    }

    if !extracted.super_abbrev_rules.is_empty() {
        let (merged, added) = merge_rule_lines(
            &current.super_abbreviation_rules.rules,
            &extracted.super_abbrev_rules,
        );
        super_abbrev_added = added;
        edits.push((
            "super_abbreviation_rules",
            "rules",
            toml_edit::Value::from(merged),
        ));
        edits.push((
            "super_abbreviation_rules",
            "enabled",
            toml_edit::Value::from(true),
        ));
        edits.push(("general", "super_abbreviation", toml_edit::Value::from(true)));
    }

    if let Some(ref punct) = extracted.punctuation_yaml
        && let Ok(parsed) = RimePunctuation::parse(punct)
        && let Ok(merged) = parsed.merge_source(&current.general.rime_punctuation)
    {
        edits.push((
            "general",
            "rime_punctuation",
            toml_edit::Value::from(merged),
        ));
    }

    if !extracted.pair_custom.is_empty() {
        let mut merged = current.general.pair_custom.clone();
        let mut existing: BTreeSet<String> = merged.iter().cloned().collect();
        for rule in &extracted.pair_custom {
            if existing.insert(rule.clone()) {
                merged.push(rule.clone());
                pairs_added += 1;
            }
        }
        let mut array = toml_edit::Array::new();
        for item in &merged {
            array.push(item.as_str());
        }
        edits.push(("general", "pair_custom", toml_edit::Value::Array(array)));
    }

    if let Some(v) = extracted.default_english {
        edits.push(("general", "default_english", toml_edit::Value::from(v)));
        switches_applied += 1;
    }
    if let Some(v) = extracted.full_width_punctuation {
        edits.push(("general", "full_width_punctuation", toml_edit::Value::from(v)));
        switches_applied += 1;
    }
    if let Some(v) = extracted.emoji_count {
        edits.push(("general", "emoji", toml_edit::Value::from(i64::from(v))));
        switches_applied += 1;
    }
    if let Some(v) = extracted.english_in_chinese {
        edits.push(("general", "english_in_chinese", toml_edit::Value::from(v)));
        switches_applied += 1;
    }
    if let Some(v) = extracted.delimiter_single_char_first {
        edits.push(("general", "delimiter_single_char_first", toml_edit::Value::from(v)));
        switches_applied += 1;
    }
    if let Some(v) = extracted.traditional_variant {
        edits.push(("general", "traditional_variant", toml_edit::Value::from(v)));
        switches_applied += 1;
    }
    if let Some(v) = extracted.spelling_correction {
        edits.push(("general", "spelling_correction", toml_edit::Value::from(v)));
        switches_applied += 1;
    }
    if let Some(v) = extracted.learning {
        edits.push(("general", "learning", toml_edit::Value::from(v)));
        switches_applied += 1;
    }
    if let Some(v) = extracted.auto_word_mode {
        edits.push(("general", "auto_word_mode", toml_edit::Value::from(v)));
        switches_applied += 1;
    }
    if let Some(v) = extracted.layout {
        edits.push(("general", "layout", toml_edit::Value::from(v)));
        switches_applied += 1;
    }
    if let Some(v) = extracted.preedit {
        edits.push(("general", "preedit", toml_edit::Value::from(v)));
        switches_applied += 1;
    }
    if let Some(ps) = extracted.page_size {
        edits.push(("general", "page_size", toml_edit::Value::from(ps as i64)));
    }
    if let Some(pk) = extracted.page_keys {
        edits.push(("general", "page_keys", toml_edit::Value::from(pk)));
    }

    let config = if edits.is_empty() {
        current
    } else {
        Config::edit_and_load(config_path, edits).map_err(|e| format!("写入配置失败：{e}"))?
    };

    let mut symbols_count = 0usize;
    if let (Some(sym_yaml), Some(schemes)) = (&extracted.symbols_yaml, schemes_dir) {
        let stage = schemes.join(".rime_import_symbols.yaml");
        if fs::write(&stage, sym_yaml).is_ok() {
            symbols_count = yima_core::import_shared_symbols(&stage, schemes).unwrap_or(0);
            let _ = fs::remove_file(&stage);
        }
    }

    let mut semicolon_added = 0usize;
    let mut shortcodes_added = 0usize;
    if let Some(schemes) = schemes_dir {
        if !companion_semi_raw.is_empty() {
            let joined = companion_semi_raw.join("\n");
            if let Ok((n, _)) = yima_core::import_semicolon_phrases(&joined, schemes, None, true) {
                semicolon_added = n;
            }
        }
        if !companion_short_raw.is_empty() {
            let joined = companion_short_raw.join("\n");
            let preview = yima_core::ShortcodeTable::preview_import(
                &joined,
                yima_core::ShortcodeColumns::Auto,
            );
            if !preview.table.is_empty()
                && let Ok(n) = yima_core::ShortcodeTable::import_previewed(
                    schemes,
                    &config.shortcode_scope(),
                    preview.table,
                    true,
                )
            {
                shortcodes_added = n;
            }
        }
    }

    let source_name = source_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("rime.yaml")
        .to_owned();

    Ok((
        config,
        RimeImportReport {
            source_name,
            backup_path,
            fuzzy_added,
            tolerant_added,
            correction_added,
            super_abbrev_added,
            punctuation_count: extracted.punctuation_count,
            symbols_count,
            semicolon_added,
            shortcodes_added,
            pairs_added,
            page_size: extracted.page_size,
            page_keys: extracted.page_keys,
            switches_applied,
            companion_files,
            unmapped_hints: extracted.unmapped_hints,
        },
    ))
}

/// 清除可从 Rime 方案批量导入的配置段落（调用前由 UI 做二次确认并保存内存撤销快照）。
pub fn clear_rime_imported_config(config_path: &Path) -> Result<Config, String> {
    Config::edit_and_load(
        config_path,
        [
            ("fuzzy", "custom", toml_edit::Value::Array(toml_edit::Array::new())),
            ("tolerant_spelling_rules", "rules", toml_edit::Value::from("")),
            ("spelling_rules", "rules", toml_edit::Value::from("")),
            (
                "super_abbreviation_rules",
                "rules",
                toml_edit::Value::from(DEFAULT_RIME_SUPER_ABBREV_RULES),
            ),
            ("general", "rime_punctuation", toml_edit::Value::from("")),
            ("general", "pair_custom", toml_edit::Value::Array(toml_edit::Array::new())),
            ("general", "page_size", toml_edit::Value::from(DEFAULT_PAGE_SIZE as i64)),
            ("general", "page_keys", toml_edit::Value::from(PAGE_KEY_OPTIONS[0])),
        ],
    )
    .map_err(|e| format!("清除 Rime 导入配置失败：{e}"))
}

/// 从同目录下的 `config.toml.bak` 还原导入前配置（先校验备份完整性再覆写）。
pub fn restore_rime_backup_file(config_path: &Path) -> Result<Config, String> {
    let bak = config_path.with_extension("toml.bak");
    if !bak.is_file() {
        return Err("未找到 config.toml.bak 备份文件".to_owned());
    }
    let raw = fs::read_to_string(&bak).map_err(|e| format!("读取备份失败：{e}"))?;
    let mut verified = Config::load(&bak).map_err(|e| format!("备份文件无效：{e}"))?;
    fs::write(config_path, raw).map_err(|e| format!("写回配置失败：{e}"))?;
    verified = Config::load(config_path).unwrap_or(verified);
    Ok(verified)
}

fn split_yaml_key(trimmed: &str) -> Option<(&str, &str)> {
    let (key, rest) = trimmed.split_once(':')?;
    let key = key.trim();
    if key.is_empty()
        || key.starts_with('-')
        || key.starts_with('"')
        || key.starts_with('\'')
        || key.contains(char::is_whitespace)
    {
        return None;
    }
    let val = rest.split('#').next().unwrap_or("").trim();
    Some((key, val))
}

fn unquote_yaml(s: &str) -> String {
    let s = strip_trailing_comment(s).trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s[1..s.len() - 1].trim().to_owned()
    } else {
        s.to_owned()
    }
}

fn strip_trailing_comment(s: &str) -> &str {
    // 避开 regex 内的 `#`：只有在空白之后出现的 `#` 才视作 YAML 行尾注释
    let bytes = s.as_bytes();
    for i in 1..bytes.len() {
        if bytes[i] == b'#' && bytes[i - 1].is_ascii_whitespace() {
            return &s[..i];
        }
    }
    s
}

fn parse_page_size(raw: &str) -> Option<usize> {
    let n = unquote_yaml(raw).parse::<usize>().ok()?;
    (1..=9).contains(&n).then(|| n.clamp(5, 9))
}

fn parse_yaml_bool(raw: &str) -> Option<bool> {
    match unquote_yaml(raw).to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

fn parse_switch_reset(raw: &str) -> Option<i32> {
    unquote_yaml(raw).parse::<i32>().ok()
}

fn is_ignored_rime_internal_algebra(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("xform/")
        || t.contains('Ⅰ')
        || t.contains('◯')
        || t.contains("\\u")
        || t.contains("\\x")
}

fn normalize_rime_pair_rule(val: &str) -> Option<String> {
    let trimmed = val.trim();
    if let Some((left, right)) = trimmed.split_once('|') {
        if !left.is_empty() && !right.is_empty() && trimmed.chars().count() <= 16 {
            return Some(format!("{left}|{right}"));
        }
        return None;
    }
    let mut chars = trimmed.chars();
    let (Some(a), Some(b), None) = (chars.next(), chars.next(), chars.next()) else {
        return None;
    };
    if a != b && !a.is_ascii_alphanumeric() && !b.is_ascii_alphanumeric() {
        return Some(format!("{a}|{b}"));
    }
    None
}

fn normalize_algebra_for_compiler(raw: &str) -> String {
    let s = raw.trim();
    if let Some(rest) = s.strip_prefix("fuzzy/") {
        format!("derive/{rest}")
    } else if let Some(rest) = s.strip_prefix("abbrev/") {
        format!("derive/{rest}")
    } else {
        s.to_owned()
    }
}

fn extract_fuzzy_pairs_from_algebra(raw: &str) -> Vec<String> {
    let s = raw.trim();
    let Some(rest) = s
        .strip_prefix("derive/")
        .or_else(|| s.strip_prefix("fuzzy/"))
        .or_else(|| s.strip_prefix("abbrev/"))
    else {
        return Vec::new();
    };
    let mut parts = rest.split('/');
    let (Some(pat), Some(rep)) = (parts.next(), parts.next()) else {
        return Vec::new();
    };
    let pat_clean = pat.trim();
    let rep_clean = rep.trim();

    if pat_clean == "^([zcs])h" && rep_clean == "$1" || pat_clean == "^([zcs])$" && rep_clean == "$1h" {
        return vec!["zh=z".into(), "ch=c".into(), "sh=s".into()];
    }
    if (pat_clean == "^([nl])" && (rep_clean == "l" || rep_clean == "n"))
        || (pat_clean == "^l" && rep_clean == "n")
        || (pat_clean == "^n" && rep_clean == "l")
    {
        return vec!["l=n".into()];
    }
    if (pat_clean == "^f" && rep_clean == "h") || (pat_clean == "^h" && rep_clean == "f") {
        return vec!["f=h".into()];
    }
    if (pat_clean == "^r" && rep_clean == "l") || (pat_clean == "^l" && rep_clean == "r") {
        return vec!["r=l".into()];
    }
    if (pat_clean == "([ie])ng$" && rep_clean == "$1n")
        || (pat_clean == "([ie])n$" && rep_clean == "$1ng")
    {
        return vec!["en=eng".into(), "in=ing".into()];
    }
    if (pat_clean == "([auo])ng$" && rep_clean == "$1n")
        || (pat_clean == "([auo])n$" && rep_clean == "$1ng")
    {
        return vec!["an=ang".into(), "ian=iang".into(), "uan=uang".into()];
    }

    let lhs = pat_clean.trim_start_matches('^').trim_end_matches('$');
    let lhs_unwrapped = lhs
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(lhs);
    let rhs_raw = rep_clean.trim_start_matches('^').trim_end_matches('$');
    let rhs = if let Some(suffix) = rhs_raw.strip_prefix("$1")
        && lhs.starts_with('(')
        && lhs.ends_with(')')
    {
        format!("{lhs_unwrapped}{suffix}")
    } else {
        rhs_raw.to_owned()
    };
    if lhs_unwrapped.chars().all(|c| c.is_ascii_alphabetic())
        && rhs.chars().all(|c| c.is_ascii_alphabetic())
        && let Some(rule) = CustomRule::parse(&format!("{lhs_unwrapped}={rhs}"))
    {
        return vec![rule.text()];
    }
    Vec::new()
}

fn extract_page_keys(lines: &[String]) -> Option<&'static str> {
    let joined = lines.join("\n").to_ascii_lowercase();
    if joined.contains("minus") && joined.contains("equal") {
        Some(PAGE_KEY_OPTIONS[0])
    } else if joined.contains("comma") && joined.contains("period") {
        Some(PAGE_KEY_OPTIONS[1])
    } else if joined.contains("bracketleft") && joined.contains("bracketright") {
        Some(PAGE_KEY_OPTIONS[2])
    } else {
        None
    }
}

fn merge_rule_lines(existing: &str, added: &[String]) -> (String, usize) {
    let mut lines: Vec<String> = existing
        .lines()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect();
    let mut seen: BTreeSet<String> = lines.iter().cloned().collect();
    let mut inserted = 0usize;
    for rule in added {
        if seen.insert(rule.clone()) {
            lines.push(rule.clone());
            inserted += 1;
        }
    }
    (lines.join("\n"), inserted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_schema_and_custom_patch_yaml() {
        let yaml = r#"
patch:
  speller/algebra:
    - derive/^([zcs])h/$1/
    - derive/^(ian)$/$1g/
    - derive/^([jqxy])u/$1v/
    - derive/^([gkh])ua$/$1au/ # 示例容错拼写（非规范韵母别名）
  menu/page_size: 7
  key_binder/bindings:
    - { when: has_menu, accept: comma, send: Page_Up }
    - { when: has_menu, accept: period, send: Page_Down }
  punctuator/half_shape:
    "/": "、"
  punctuator/symbols:
    "/bd": ["，", "。"]
"#;
        let out = extract_rime_config(yaml);
        assert!(out.fuzzy_custom.contains(&"zh=z".to_owned()));
        assert!(out.fuzzy_custom.contains(&"ch=c".to_owned()));
        assert!(out.fuzzy_custom.contains(&"sh=s".to_owned()));
        assert!(out.fuzzy_custom.contains(&"ian=iang".to_owned()));
        assert!(!out.tolerant_rules.is_empty() || !out.correction_rules.is_empty());
        assert_eq!(out.page_size, Some(7));
        assert_eq!(out.page_keys, Some(",."));
        assert!(out.punctuation_count >= 1);
        assert!(out.symbols_yaml.is_some());
    }

    #[test]
    fn extracts_full_schema_switches_translator_paired_symbols_and_filters_internals() {
        let yaml = r#"
switches:
  - name: ascii_mode
    reset: 0
  - name: ascii_punct
    reset: 1
  - options: [s2s, s2t, s2hk, s2tw]
    reset: 2
  - name: char_priority
    reset: 1
translator:
  enable_correction: true
  enable_user_dict: true
add_user_dict:
  enable_auto_phrase: true
punctuator:
  import_preset: symbols
custom_phrase:
  user_dict: pinyin_phrase
speller:
  algebra:
    - xform/Ⅰ//
    - erase/^hm$/
    - derive/^([nl])/$1/
style:
  horizontal: true
paired_symbols:
  symkey:
    aa: "【】"
    md: "**|**"
    pl: "++"
"#;
        let out = extract_rime_config(yaml);
        assert_eq!(out.default_english, Some(false));
        assert_eq!(out.full_width_punctuation, Some(false));
        assert_eq!(out.traditional_variant, Some("s2hk"));
        assert_eq!(out.delimiter_single_char_first, Some("aux_and_trailing"));
        assert_eq!(out.spelling_correction, Some(true));
        assert_eq!(out.learning, Some(true));
        assert_eq!(out.auto_word_mode, Some("auto"));
        assert_eq!(out.layout, Some("horizontal"));
        assert_eq!(out.import_presets, vec!["symbols"]);
        assert_eq!(out.companion_user_dicts, vec!["pinyin_phrase"]);
        assert_eq!(out.pair_custom, vec!["【|】", "**|**"]);
        assert_eq!(out.super_abbrev_rules, vec!["erase/^hm$/"]);
        assert!(out.ignored_algebra_count >= 2);
    }

    #[test]
    fn recognizes_and_imports_rime_super_abbreviation_rules() {
        let yaml = r#"
speller:
  algebra:
    - erase/^hm$/
    - erase/^m$/
    - erase/^n$/
    - erase/^ng$/
    - abbrev/^([a-z]).+$/$1/
    - abbrev/^([zcs]h).+$/$1/
    - abbrev/^([qwrtypsdfghjklzxcbnm]).+$/$1/
    - abbrev/^([aoe])([ioun])$/$1/
"#;
        let out = extract_rime_config(yaml);
        assert_eq!(out.super_abbrev_rules.len(), 8);
        assert!(out.super_abbrev_rules.contains(&"erase/^ng$/".to_owned()));
        assert!(
            out.super_abbrev_rules
                .contains(&"abbrev/^([aoe])([ioun])$/$1/".to_owned())
        );

        let dir = std::env::temp_dir().join(format!("yima-rime-abbrev-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let config_path = dir.join("config.toml");
        fs::write(&config_path, "[general]\nsuper_abbreviation = false\n").unwrap();
        let schema_path = dir.join("wanxiang.schema.yaml");
        fs::write(&schema_path, yaml).unwrap();

        let (cfg, rep) = import_rime_config_file(&schema_path, &config_path, None).unwrap();
        assert!(cfg.general.super_abbreviation);
        assert!(cfg.super_abbreviation_rules.enabled);
        assert_eq!(rep.super_abbrev_added, 0); // 8 defaults already present
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn imports_companion_files_backs_up_clears_and_restores_config() {
        let dir = std::env::temp_dir().join(format!("yima-rime-rt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let schemes = dir.join("schemes");
        fs::create_dir_all(&schemes).unwrap();
        let config_path = dir.join("config.toml");
        fs::write(&config_path, "[general]\npage_size = 5\n").unwrap();
        fs::write(
            dir.join("pinyin_phrase.txt"),
            "；\t;;\t100\n按道理\tadl\t100\n",
        )
        .unwrap();
        let schema_path = dir.join("pinyin.schema.yaml");
        fs::write(
            &schema_path,
            "menu:\n  page_size: 8\ncustom_phrase:\n  user_dict: pinyin_phrase\n",
        )
        .unwrap();

        let (cfg, rep) = import_rime_config_file(&schema_path, &config_path, Some(&schemes)).unwrap();
        assert_eq!(cfg.general.page_size, 8);
        assert_eq!(rep.semicolon_added, 1);
        assert_eq!(rep.shortcodes_added, 1);
        assert!(config_path.with_extension("toml.bak").is_file());

        let cleared = clear_rime_imported_config(&config_path).unwrap();
        assert_eq!(cleared.general.page_size, DEFAULT_PAGE_SIZE);

        let restored = restore_rime_backup_file(&config_path).unwrap();
        assert_eq!(restored.general.page_size, 5);
        let _ = fs::remove_dir_all(&dir);
    }
}
