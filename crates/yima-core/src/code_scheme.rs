//! 形码方案：一张码表加上按键规则（满码唯一自动上屏、顶字）。
//!
//! 纯形码与混输分别设置规则；混输缺省不自动上屏或顶字，保留连续拼音输入。

use yima_dictionary::CodeTable;

/// 形码编码长度与顶功方式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CodeInputMode {
    /// 沿用方案缺省满码长度与 `auto_commit` / `top`。
    #[default]
    Auto,
    /// 3 码定长：3 码唯一自动上屏，第 4 码顶前字上屏。
    Fixed3,
    /// 4 码定长：4 码唯一自动上屏，第 5 码顶前字上屏。
    Fixed4,
    /// 《顶功·集萃》集合互斥顶功：按大码/小码集合与逐位模板（如 `ABBB`/`AUBB`/`AUBU`）触发顶字。
    DingSet,
    /// 稀疏/无前缀自动顶：缓冲内有候选且续敲 `c` 后无任何前缀命中时顶前字上屏并用 `c` 起头。
    DingSparse,
    /// 《顶功·集萃》无格式顶功（小锋顶/二三四混顶/全码整句）：不分区全键编码、DP 自动切分并支持长窗口回溯顶字。
    DingNoPattern,
}

impl CodeInputMode {
    pub fn parse_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "fixed_3" | "fixed3" => Self::Fixed3,
            "fixed_4" | "fixed4" => Self::Fixed4,
            "ding_set" | "dingset" => Self::DingSet,
            "ding_sparse" | "dingsparse" => Self::DingSparse,
            "no_pattern" | "ding_no_pattern" | "nopattern" | "无格式顶功" => Self::DingNoPattern,
            _ => Self::Auto,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Fixed3 => "fixed_3",
            Self::Fixed4 => "fixed_4",
            Self::DingSet => "ding_set",
            Self::DingSparse => "ding_sparse",
            Self::DingNoPattern => "no_pattern",
        }
    }

    pub fn fixed_len(self) -> Option<usize> {
        match self {
            Self::Fixed3 => Some(3),
            Self::Fixed4 => Some(4),
            _ => None,
        }
    }
}

/// 纯形码空码动作策略（`empty_action`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EmptyCodeAction {
    /// 保留空码（需手动退格；若开启旧 `clear_on_empty` 满码后再敲清除）。
    #[default]
    Keep,
    /// 已有空码时再敲编码键立即清空错码并用新键重起。
    Clear,
    /// 将会导致空码的新键拦截不录入（保留当前有效候选）。
    Block,
    /// 将会导致空码的新键把当前已有有效候选顶上屏，并用新键起头。
    CommitPrev,
}

impl EmptyCodeAction {
    pub fn parse_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "clear" => Self::Clear,
            "block" => Self::Block,
            "commit_prev" | "commitprev" => Self::CommitPrev,
            _ => Self::Keep,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Keep => "keep",
            Self::Clear => "clear",
            Self::Block => "block",
            Self::CommitPrev => "commit_prev",
        }
    }
}

/// 《顶功·集萃》七大顶功分类。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DingCategory {
    /// 一码顶（如一四顶 `ABBB`）。
    OneKey,
    /// 二码顶（逸码 V20 预设为连续 `AUB*`；兼容旧方案 `AUBU`）。
    #[default]
    TwoKey,
    /// 三码顶（如三四顶 `AUUB`）。
    ThreeKey,
    /// 四码顶（如四五顶 `AUUUB`）。
    FourKey,
    /// 非连续顶功（如声形交替/非连续大小码）。
    NonContiguous,
    /// 混合顶功（如三码定长 + 四二顶 `AUBB`）。
    Hybrid,
    /// 前缀码（无前缀冲突稀疏自动顶）。
    PrefixCode,
    /// 无格式顶功（不分区全键编码 + DP 整句混顶）。
    NoPattern,
}

impl DingCategory {
    pub const ALL: [Self; 8] = [
        Self::OneKey,
        Self::TwoKey,
        Self::ThreeKey,
        Self::FourKey,
        Self::NonContiguous,
        Self::Hybrid,
        Self::PrefixCode,
        Self::NoPattern,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::OneKey => "one_key",
            Self::TwoKey => "two_key",
            Self::ThreeKey => "three_key",
            Self::FourKey => "four_key",
            Self::NonContiguous => "non_contiguous",
            Self::Hybrid => "hybrid",
            Self::PrefixCode => "prefix_code",
            Self::NoPattern => "no_pattern",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::OneKey => "一码顶",
            Self::TwoKey => "二码顶",
            Self::ThreeKey => "三码顶",
            Self::FourKey => "四码顶",
            Self::NonContiguous => "非连续顶功",
            Self::Hybrid => "混合顶功",
            Self::PrefixCode => "前缀码",
            Self::NoPattern => "无格式顶功",
        }
    }

    pub fn parse_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "one_key" | "1" | "一码顶" => Self::OneKey,
            "two_key" | "2" | "二码顶" => Self::TwoKey,
            "three_key" | "3" | "三码顶" => Self::ThreeKey,
            "four_key" | "4" | "四码顶" => Self::FourKey,
            "non_contiguous" | "noncontiguous" | "非连续顶功" => Self::NonContiguous,
            "hybrid" | "混合顶功" => Self::Hybrid,
            "prefix_code" | "prefix" | "前缀码" => Self::PrefixCode,
            "no_pattern" | "nopattern" | "无格式顶功" => Self::NoPattern,
            _ => Self::TwoKey,
        }
    }

    pub const fn default_pattern(self) -> &'static str {
        match self {
            Self::OneKey => "ABBB",
            Self::TwoKey => "AUBU", // 未声明版本的通用规则沿用历史默认
            Self::ThreeKey => "AUUB",
            Self::FourKey => "AUUUB",
            Self::NonContiguous => "ABAB",
            Self::Hybrid => "AUBB",
            Self::PrefixCode => "UUUU",
            Self::NoPattern => "UUUU",
        }
    }
}

/// 内置顶功方案预设（仅内置逸码 / 奕码 / 易码，其他不内置）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DingPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub category: DingCategory,
    pub mode: &'static str,
    pub major_keys: &'static str,
    pub minor_keys: &'static str,
    pub pattern: &'static str,
    pub unique_auto_commit_len: usize,
    pub no_conflict_top: bool,
    pub forbid_minor_start: bool,
}

impl DingPreset {
    pub fn to_rule(&self) -> DingRule {
        DingRule {
            category: self.category,
            major_keys: self.major_keys.to_owned(),
            minor_keys: self.minor_keys.to_owned(),
            pattern: self.pattern.to_owned(),
            unique_auto_commit_len: self.unique_auto_commit_len,
            no_conflict_top: self.no_conflict_top,
            forbid_minor_start: self.forbid_minor_start,
        }
    }
}

pub const BUILTIN_DING_PRESETS: &[DingPreset] = &[
    DingPreset {
        id: "yima",
        name: "逸码 V20（二码顶）",
        category: DingCategory::TwoKey,
        mode: "ding_set",
        major_keys: "abcdfghjklmnpqstvwxyz",
        minor_keys: "eruio",
        pattern: "AUB*",
        unique_auto_commit_len: 0,
        no_conflict_top: false,
        forbid_minor_start: true,
    },
    DingPreset {
        id: "yima_yi",
        name: "奕码（四二顶 ↹ 三定）",
        category: DingCategory::Hybrid,
        mode: "ding_set",
        major_keys: "bcdfghjklmnpqrstwxyz",
        minor_keys: "aeiou",
        pattern: "AUBB",
        unique_auto_commit_len: 3,
        no_conflict_top: true,
        forbid_minor_start: false,
    },
    DingPreset {
        id: "yima_yi_fixed3",
        name: "奕码（三定）",
        category: DingCategory::ThreeKey,
        mode: "fixed_3",
        major_keys: "bcdfghjklmnpqrstwxyz",
        minor_keys: "aeiou",
        pattern: "AUUB",
        unique_auto_commit_len: 3,
        no_conflict_top: true,
        forbid_minor_start: false,
    },
    DingPreset {
        id: "yima_easy",
        name: "易码（42顶）",
        category: DingCategory::Hybrid,
        mode: "ding_set",
        major_keys: "bcdfghjklmnpqrstwxyz",
        minor_keys: "aeiou",
        pattern: "AUBB",
        unique_auto_commit_len: 3,
        no_conflict_top: true,
        forbid_minor_start: false,
    },
];

/// 《顶功·集萃》大小码集合与逐位模板规则（`A`=大码，`B`=小码，`U`=全集 `A∪B`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DingRule {
    pub category: DingCategory,
    pub major_keys: String,
    pub minor_keys: String,
    pub pattern: String,
    /// 满几码唯一自动上屏（`0` 表示沿用方案满码长度）。
    pub unique_auto_commit_len: usize,
    /// 无重码提前顶字（当前缓冲仅剩唯一候选且续敲新键无命中时立即顶出）。
    pub no_conflict_top: bool,
    /// 禁止小码起头（缓冲为空时敲小码直接作为标点/直输，不进顶功编码）。
    pub forbid_minor_start: bool,
}

impl Default for DingRule {
    fn default() -> Self {
        Self {
            category: DingCategory::TwoKey,
            major_keys: "bcdfghjklmnpqrstwxyz".to_owned(),
            minor_keys: "aeiou".to_owned(),
            pattern: "AUBU".to_owned(),
            unique_auto_commit_len: 0,
            no_conflict_top: false,
            forbid_minor_start: false,
        }
    }
}

impl DingRule {
    pub fn normalized(&self) -> Self {
        let mut major = String::new();
        for c in self.major_keys.trim().chars() {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_graphic() && !major.contains(c) {
                major.push(c);
            }
        }
        let mut minor = String::new();
        for c in self.minor_keys.trim().chars() {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_graphic() && !minor.contains(c) {
                minor.push(c);
            }
        }
        let pattern: String = self
            .pattern
            .trim()
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| c.to_ascii_uppercase())
            .collect();
        Self {
            category: self.category,
            major_keys: major,
            minor_keys: minor,
            pattern,
            unique_auto_commit_len: self.unique_auto_commit_len,
            no_conflict_top: self.no_conflict_top,
            forbid_minor_start: self.forbid_minor_start,
        }
    }

    /// 校验集合非空互斥且模板仅包含 `A`/`B`/`U`。
    pub fn validate(&self) -> Result<(), String> {
        self.validate_for_mode(CodeInputMode::DingSet)
    }

    /// 按模式校验大小码集合：无格式顶功（`NoPattern` / `DingNoPattern`）允许不分区且小码集为空。
    pub fn validate_for_mode(&self, mode: CodeInputMode) -> Result<(), String> {
        let norm = self.normalized();
        if mode == CodeInputMode::DingNoPattern || self.category == DingCategory::NoPattern {
            if norm.major_keys.is_empty() && norm.minor_keys.is_empty() {
                return Err("编码按键集合不能为空".to_owned());
            }
            return Ok(());
        }
        if norm.major_keys.is_empty() {
            return Err("大码集合（A）不能为空".to_owned());
        }
        if norm.minor_keys.is_empty() {
            return Err("小码集合（B）不能为空".to_owned());
        }
        let overlap: String = norm
            .major_keys
            .chars()
            .filter(|c| norm.minor_keys.contains(*c))
            .collect();
        if !overlap.is_empty() {
            return Err(format!("大码集合与小码集合存在重复按键：{overlap}"));
        }
        if norm.pattern.is_empty() {
            return Err("顶功逐位模板不能为空（例：ABBB、AUBB、AUBU）".to_owned());
        }
        let slots = norm.pattern.strip_suffix("B*").unwrap_or(&norm.pattern);
        if slots.is_empty() {
            return Err("重复小码之前至少需要一个固定位".to_owned());
        }
        if let Some(bad) = slots.chars().find(|c| !matches!(c, 'A' | 'B' | 'U')) {
            return Err(format!(
                "模板包含非法字符 '{bad}'：仅允许 A、B、U，或尾部 B*"
            ));
        }
        Ok(())
    }

    /// 在第 `pos` 位（0 起）续敲键 `ch` 是否仍符合模板延续（返回 `false` 即触发顶前字）。
    pub fn allows(&self, pos: usize, ch: char) -> bool {
        let ch = ch.to_ascii_lowercase();
        if self.category == DingCategory::NoPattern {
            return self.major_keys.contains(ch) || self.minor_keys.contains(ch);
        }
        let pattern = self.pattern.as_bytes();
        let slot = if self.pattern.ends_with("B*") && pos >= pattern.len() - 2 {
            b'B'
        } else if let Some(slot) = pattern.get(pos) {
            slot.to_ascii_uppercase()
        } else {
            return false;
        };
        match slot {
            b'A' => self.major_keys.contains(ch),
            b'B' => self.minor_keys.contains(ch),
            b'U' => self.major_keys.contains(ch) || self.minor_keys.contains(ch),
            _ => false,
        }
    }
}

/// 一套形码方案。内置的 86 五笔与用户自己导入的方案都是它，区别只在码表与开关。
#[derive(Debug, Clone)]
pub struct CodeScheme {
    /// 输入日志里的方案键，回放靠它认出这几行是形码。86 五笔是 `wubi`（沿用老日志的写法）。
    pub key: String,

    pub table: CodeTable,

    // 已载入的另一模式码表；切换只交换两张表，不读盘。
    alternate_table: Option<CodeTable>,

    /// 满码几个字母：两条按键规则与混输下「超出码长只剩拼音」按它算。缺省取码表最常见的编码长度。
    pub code_length: usize,

    /// 编码敲满码长、而且这个全码只对应一个词时，直接上屏。
    pub auto_commit: bool,

    /// 编码已经满码长时再敲一个字母：先把高亮的候选上屏，这个字母起新的一段编码。
    pub top: bool,

    /// 混输时满码唯一自动上屏，独立于纯形码的 `auto_commit`，缺省关闭。
    pub mixed_auto_commit: bool,

    /// 混输时形码候选优先，满码后下一字母顶字并开始新编码，缺省关闭。
    pub mixed_top: bool,

    /// 是否声明兼容 86 五笔取码规则，允许用单字全码生成连续上屏词的编码。
    pub wubi_phrases: bool,

    /// 候选旁是否显示形码编码（纯形码与混输均生效，方便学习或反查五笔编码，缺省关闭）。
    pub show_code: bool,

    /// 纯形码满码空码（敲错全码、无候选）后再敲字母时自动清空错码重起，缺省关闭（避免打断回车输英文）。
    pub clear_on_empty: bool,

    /// 定长 / 顶功输入模式。
    pub input_mode: CodeInputMode,

    /// 方案描述声明支持混合顶功与三码定长的会话内切换。
    pub toggle_ding_mode: bool,

    /// 描述文件显式声明四键顶前二，非传统定长模板。
    pub ding_42: bool,

    pub(crate) ding_previous_mode: Option<CodeInputMode>,

    /// 《顶功·集萃》大小码集合与逐位模板规则。
    pub ding_rule: DingRule,

    /// 纯形码空码动作策略。
    pub empty_action: EmptyCodeAction,
}

impl CodeScheme {
    /// 规则全关的方案；开关由调用方按方案描述再设。
    pub fn new(key: impl Into<String>, table: CodeTable) -> Self {
        Self {
            key: key.into(),
            code_length: table.full_code_len(),
            table,
            alternate_table: None,
            auto_commit: false,
            top: false,
            mixed_auto_commit: false,
            mixed_top: false,
            wubi_phrases: false,
            show_code: false,
            clear_on_empty: false,
            input_mode: CodeInputMode::Auto,
            toggle_ding_mode: false,
            ding_42: false,
            ding_previous_mode: None,
            ding_rule: DingRule::default(),
            empty_action: EmptyCodeAction::Keep,
        }
    }

    /// 从四二顶的主表装入独立三定表，再通过 set_input_mode 选择生效表。
    pub fn set_fixed3_table(&mut self, table: CodeTable) {
        assert_ne!(self.input_mode, CodeInputMode::Fixed3);
        self.alternate_table = Some(table);
    }

    pub fn set_input_mode(&mut self, mode: CodeInputMode) {
        if (self.input_mode == CodeInputMode::Fixed3) != (mode == CodeInputMode::Fixed3)
            && let Some(alternate) = &mut self.alternate_table
        {
            std::mem::swap(&mut self.table, alternate);
        }
        self.input_mode = mode;
    }

    /// 仅对当前项目的标准逸码执行连续二码顶终止规则，显式旧模板保持原行为。
    pub fn standard_yima(&self) -> bool {
        self.key == "yima"
            && self.input_mode == CodeInputMode::DingSet
            && self.ding_rule.category == DingCategory::TwoKey
            && self.ding_rule.pattern == "AUB*"
    }

    /// 标准连续二码顶的可结束码型；码表仍须另行具有精确词条。
    pub fn standard_yima_end(&self, code: &str) -> bool {
        code.len() >= 2
            && code
                .chars()
                .enumerate()
                .all(|(pos, c)| self.ding_rule.allows(pos, c))
    }

    pub fn ding_42_active(&self) -> bool {
        self.ding_42
            && matches!(self.key.as_str(), "yima_easy" | "yima_yi")
            && self.input_mode == CodeInputMode::DingSet
            && self.ding_rule.category == DingCategory::Hybrid
            && self.ding_rule.pattern == "AUBB"
    }

    /// 是否处于《顶功·集萃》无格式顶功（二三四混顶/小锋顶）模式。
    pub fn no_pattern_active(&self) -> bool {
        self.input_mode == CodeInputMode::DingNoPattern
            || (self.input_mode == CodeInputMode::DingSet
                && self.ding_rule.category == DingCategory::NoPattern)
    }

    /// 生效的满码长度（受 `fixed_3` / `fixed_4` 覆写）。
    pub fn effective_code_length(&self) -> usize {
        self.input_mode
            .fixed_len()
            .unwrap_or(self.code_length)
            .max(1)
    }

    /// 给候选标注的形码提示：单字取最长全码，2～10 字词按取码规则生成词码。
    pub fn hint_code(&self, text: &str) -> Option<String> {
        let mut chars = text.chars();
        let first = chars.next()?;
        if chars.next().is_none() {
            self.table.full_code(first).map(str::to_owned)
        } else {
            self.phrase_code(text)
        }
    }

    /// 按 86 五笔规则取 2～10 字词码。未声明规则或缺少单字编码时不造词。
    pub fn phrase_code(&self, text: &str) -> Option<String> {
        if !self.wubi_phrases {
            return None;
        }
        let codes = text
            .chars()
            .map(|character| self.table.full_code(character))
            .collect::<Option<Vec<_>>>()?;
        match codes.as_slice() {
            [first, second] => Some(format!("{}{}", first.get(..2)?, second.get(..2)?)),
            [first, second, third] => Some(format!(
                "{}{}{}",
                first.get(..1)?,
                second.get(..1)?,
                third.get(..2)?
            )),
            [first, second, third, .., last] if codes.len() <= 10 => Some(format!(
                "{}{}{}{}",
                first.get(..1)?,
                second.get(..1)?,
                third.get(..1)?,
                last.get(..1)?
            )),
            _ => None,
        }
    }

    /// 显式/引导造词用的词组取码：优先方案声明规则，否则按常见四码规则（前2+后2 / 1+1+2 / 1+1+1+末1）从全码推导，兼容逸码 V20 / 奕码 / 易码等两三码单字方案。
    pub fn derive_explicit_phrase_code(&self, text: &str) -> Option<String> {
        if let Some(code) = self.phrase_code(text) {
            return Some(code);
        }
        let codes = text
            .chars()
            .map(|character| self.table.full_code(character))
            .collect::<Option<Vec<_>>>()?;
        Self::compose_shape_phrase_code(&codes)
    }

    pub(crate) fn compose_shape_phrase_code(codes: &[&str]) -> Option<String> {
        match codes {
            [first, second] => Some(format!(
                "{}{}",
                Self::take_code_prefix(first, 2)?,
                Self::take_code_prefix(second, 2)?
            )),
            [first, second, third] => Some(format!(
                "{}{}{}",
                Self::take_code_prefix(first, 1)?,
                Self::take_code_prefix(second, 1)?,
                Self::take_code_prefix(third, 2)?
            )),
            [first, second, third, .., last] if codes.len() <= 10 => Some(format!(
                "{}{}{}{}",
                Self::take_code_prefix(first, 1)?,
                Self::take_code_prefix(second, 1)?,
                Self::take_code_prefix(third, 1)?,
                Self::take_code_prefix(last, 1)?
            )),
            _ => None,
        }
    }

    fn take_code_prefix(code: &str, max_bytes: usize) -> Option<&str> {
        let end = code.len().min(max_bytes);
        (!code.is_empty() && code.is_char_boundary(end)).then(|| &code[..end])
    }
}

#[cfg(test)]
mod tests {
    use super::CodeScheme;
    use yima_dictionary::CodeTable;

    #[test]
    fn character_codes_generate_standard_wubi_phrase_codes() {
        let table = CodeTable::parse(
            "中\tkhk\t1\n国\tlgyi\t1\n青\tgef\t1\n简\ttujf\t1\n输\tlwgj\t1\n入\ttty\t1\n法\tifcy\t1\n华\twxfj\t1\n人\twwww\t1\n民\tnav\t1\n共\tawu\t1\n和\ttkg\t1\n",
        )
        .unwrap();
        let mut scheme = CodeScheme::new("wubi", table);
        scheme.wubi_phrases = true;
        assert_eq!(scheme.phrase_code("中国").as_deref(), Some("khlg"));
        assert_eq!(scheme.phrase_code("青简").as_deref(), Some("getu"));
        assert_eq!(scheme.phrase_code("输入法").as_deref(), Some("ltif"));
        assert_eq!(
            scheme.phrase_code("中华人民共和国").as_deref(),
            Some("kwwl")
        );
    }

    #[test]
    fn phrase_codes_use_full_character_codes_not_shortcuts() {
        let table = CodeTable::parse(
            "甲\ta\t100\n甲\tabcd\t10\n乙\tefgh\t10\n丙\tijkl\t10\n丁\tmnop\t10\n戊\tqrst\t10\n",
        )
        .unwrap();
        let mut scheme = CodeScheme::new("custom", table);
        assert_eq!(scheme.phrase_code("甲乙"), None);
        scheme.wubi_phrases = true;
        assert_eq!(scheme.phrase_code("甲乙").as_deref(), Some("abef"));
        assert_eq!(scheme.phrase_code("甲乙丙").as_deref(), Some("aeij"));
        assert_eq!(scheme.phrase_code("甲乙丙丁").as_deref(), Some("aeim"));
        assert_eq!(
            scheme.phrase_code("甲乙丙丁戊甲乙丙丁戊").as_deref(),
            Some("aeiq")
        );
        assert_eq!(scheme.phrase_code("甲"), None);
        assert_eq!(scheme.phrase_code("甲乙丙丁戊甲乙丙丁戊甲"), None);
        assert_eq!(scheme.phrase_code("甲？"), None);
    }
}
