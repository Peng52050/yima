//! 有界导入 Rime 全／半角标点定义，保留确定的上屏值和显式成对值。

use std::collections::BTreeMap;

pub const MAX_RIME_PUNCTUATION_BYTES: usize = 1024 * 1024;
const MAX_OUTPUT: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Rule {
    Commit(String),
    Choices(Vec<String>),
    Pair(char, char),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RimePunctuation {
    full: BTreeMap<char, Rule>,
    half: BTreeMap<char, Rule>,
    skipped: usize,
}

impl RimePunctuation {
    /// 支持顶层、punctuator 下及 Rime patch 的两个形态块，不求值 YAML 指令或读取其他文件。
    pub fn parse(source: &str) -> Result<Self, &'static str> {
        Self::parse_impl(source, false)
    }

    /// 手工热更新不接受半截标点规则；普通导入维持原有宽容模式。
    pub(crate) fn parse_live_file(source: &str) -> Result<Self, &'static str> {
        Self::parse_impl(source, true)
    }

    fn parse_impl(source: &str, strict: bool) -> Result<Self, &'static str> {
        if source.len() > MAX_RIME_PUNCTUATION_BYTES {
            return Err("punctuation source exceeds 1 MiB");
        }
        let mut parsed = Self::default();
        let mut section = None;
        for raw in source.trim_start_matches('\u{feff}').lines() {
            let clean = strip_comment(raw).trim_end();
            let line = clean.trim_start();
            if line.is_empty() {
                continue;
            }
            let indent = clean.len() - line.len();
            let Some((key, value)) = split_unquoted(line, ':') else {
                if strict && section.is_some_and(|(start, _)| indent > start) {
                    return Err("incomplete punctuation rule");
                }
                continue;
            };
            let mut key = scalar(key).unwrap_or_default();
            let value = value.trim();
            if let Some(shape) = key.strip_prefix("punctuator/") {
                key = shape
                    .trim_end_matches("/+")
                    .trim_end_matches("/%")
                    .to_owned();
            }
            if value.is_empty() {
                match key.as_str() {
                    "full_shape" => {
                        section = Some((indent, true));
                        continue;
                    }
                    "half_shape" => {
                        section = Some((indent, false));
                        continue;
                    }
                    _ => {}
                }
            }
            let Some((start, full)) = section else {
                continue;
            };
            if indent <= start {
                section = None;
                continue;
            }
            let mut chars = key.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                continue;
            };
            if !c.is_ascii_punctuation() && c != ' ' {
                continue;
            }
            let Some(rule) = parse_value(value) else {
                if strict {
                    return Err("invalid punctuation rule");
                }
                parsed.skipped += 1;
                continue;
            };
            (if full {
                &mut parsed.full
            } else {
                &mut parsed.half
            })
            .insert(c, rule);
        }
        if parsed.full.is_empty() && parsed.half.is_empty() {
            return Err("no supported full_shape or half_shape rules");
        }
        Ok(parsed)
    }

    /// 导入一侧形态时保留另一侧；输出仅含可用的直输标点规则。
    pub fn merge_source(&self, previous: &str) -> Result<String, &'static str> {
        use std::fmt::Write as _;

        let old = Self::parse(previous).unwrap_or_default();
        let mut output = String::new();
        for (name, fresh, retained) in [
            ("full_shape", &self.full, &old.full),
            ("half_shape", &self.half, &old.half),
        ] {
            let rules = if fresh.is_empty() { retained } else { fresh };
            if rules.is_empty() {
                continue;
            }
            writeln!(output, "{name}:").expect("writing String");
            for (key, rule) in rules {
                let value = match rule {
                    Rule::Commit(s) => yaml_quote(s),
                    Rule::Choices(items) => {
                        format!(
                            "[{}]",
                            items
                                .iter()
                                .map(|s| yaml_quote(s))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    }
                    Rule::Pair(a, b) => format!(
                        "{{ pair: [{}, {}] }}",
                        yaml_quote(&a.to_string()),
                        yaml_quote(&b.to_string())
                    ),
                };
                writeln!(output, "  {}: {value}", yaml_quote(&key.to_string()))
                    .expect("writing String");
            }
        }
        Self::parse(&output)?;
        Ok(output)
    }

    pub fn counts(&self) -> (usize, usize, usize) {
        (self.full.len(), self.half.len(), self.skipped)
    }

    pub(crate) fn get(&self, ch: char, full: bool) -> Option<&Rule> {
        (if full { &self.full } else { &self.half }).get(&ch)
    }
}

fn yaml_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn parse_value(input: &str) -> Option<Rule> {
    if let Some(map) = input.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        let (kind, value) = split_unquoted(map, ':')?;
        match scalar(kind)?.as_str() {
            "commit" => commit(value),
            "pair" => {
                let seq = value.trim().strip_prefix('[')?.strip_suffix(']')?;
                let (left, right) = split_unquoted(seq, ',')?;
                let left = scalar(left)?;
                let right = scalar(right)?;
                Some(Rule::Pair(single(&left)?, single(&right)?))
            }
            _ => None,
        }
    } else if let Some(items) = input.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let mut choices = Vec::new();
        let mut tail = items.trim();
        while !tail.is_empty() {
            let (item, next) = split_unquoted(tail, ',').unwrap_or((tail, ""));
            let Rule::Commit(text) = commit(item)? else {
                return None;
            };
            if !choices.contains(&text) {
                choices.push(text);
            }
            if choices.len() > 64 {
                return None;
            }
            tail = next.trim();
        }
        (!choices.is_empty()).then_some(Rule::Choices(choices))
    } else if input.starts_with(['[', '{', '*', '&', '!', '|', '>']) {
        None
    } else {
        commit(input)
    }
}

fn single(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let (Some(ch), None) = (chars.next(), chars.next()) else {
        return None;
    };
    (!ch.is_control() && !ch.is_whitespace()).then_some(ch)
}

fn commit(input: &str) -> Option<Rule> {
    if input.trim_start().starts_with(['*', '&', '!', '|', '>']) {
        return None;
    }
    let text = scalar(input)?;
    (!text.is_empty() && text.chars().count() <= MAX_OUTPUT && !text.chars().any(char::is_control))
        .then_some(Rule::Commit(text))
}

fn scalar(text: &str) -> Option<String> {
    let text = text.trim();
    if let Some(inner) = text.strip_prefix('\'') {
        let inner = inner.strip_suffix('\'')?;
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\'' && chars.next() != Some('\'') {
                return None;
            }
            out.push(ch);
        }
        return Some(out);
    }
    if let Some(inner) = text.strip_prefix('"') {
        let inner = inner.strip_suffix('"')?;
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => match chars.next()? {
                    ch @ ('\\' | '"' | '/') => out.push(ch),
                    _ => return None,
                },
                '"' => return None,
                _ => out.push(ch),
            }
        }
        return Some(out);
    }
    if text.is_empty() || text.contains([',', ':', '[', ']', '{', '}', '\'', '"']) {
        return None;
    }
    Some(text.to_owned())
}

pub(crate) fn strip_comment(text: &str) -> &str {
    find_unquoted(text, '#').map_or(text, |at| &text[..at])
}

pub(crate) fn split_unquoted(text: &str, needle: char) -> Option<(&str, &str)> {
    let at = find_unquoted(text, needle)?;
    Some((&text[..at], &text[at + needle.len_utf8()..]))
}

fn find_unquoted(text: &str, needle: char) -> Option<usize> {
    let mut quote = None;
    let mut chars = text.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        match quote {
            Some('\'') if ch == '\'' && chars.peek().is_some_and(|(_, next)| *next == '\'') => {
                chars.next();
            }
            Some('"') if ch == '\\' => {
                chars.next();
            }
            Some(mark) if ch == mark => quote = None,
            Some(_) => {}
            None if ch == needle => return Some(at),
            None if matches!(ch, '\'' | '"') => quote = Some(ch),
            None => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Engine, punctuation::PairEdit};
    use yima_dictionary::Dictionary;

    const EXAMPLE: &str = r#"
punctuator:
  full_shape:
    ' ' : { commit: '　' }
    '[' : [ 「, 〖, '[', '【' ]
    ']' : { commit: 」 }
    '''' : { pair: [ '‘', '’' ] }
    '#' : { commit: ＃ }
  half_shape:
    '"' : { pair: [ '«', '»' ] }
    ':' : ':' # keep the literal colon
    '%' : [ '%', '°', '℃' ]
"#;

    #[test]
    fn official_subset_keeps_order_and_does_not_follow_yaml_links() {
        let rules = RimePunctuation::parse(EXAMPLE).unwrap();
        assert_eq!(rules.counts(), (5, 3, 0));
        assert_eq!(rules.get('\'', true), Some(&Rule::Pair('‘', '’')));
        assert_eq!(rules.get(' ', true), Some(&Rule::Commit("　".to_owned())));
        assert_eq!(rules.get('#', true), Some(&Rule::Commit("＃".to_owned())));
        assert_eq!(rules.get(':', false), Some(&Rule::Commit(":".to_owned())));
        assert_eq!(
            rules.get('[', true),
            Some(&Rule::Choices(vec![
                "「".into(),
                "〖".into(),
                "[".into(),
                "【".into()
            ]))
        );
        assert!(
            RimePunctuation::parse(
                "full_shape:\n  ',' : *external\n  '.' : { pair: [ '.', '.', '!' ] }"
            )
            .is_err()
        );
        assert!(RimePunctuation::parse(&"x".repeat(MAX_RIME_PUNCTUATION_BYTES + 1)).is_err());
    }

    #[test]
    fn engine_keeps_choices_and_pairs_separate_in_both_modes() {
        let mut engine = Engine::new(Dictionary::default());
        engine.set_rime_punctuation(EXAMPLE);
        engine.set_pair_punctuation(true, true);
        assert_eq!(
            engine.rime_punctuation(' ', true, false, true),
            Some(PairEdit::Insert {
                text: "　".into(),
                back: 0
            })
        );
        assert!(engine.begin_rime_choices('[', true, false));
        let q = engine.query().unwrap();
        assert_eq!(q.candidates.items.len(), 4);
        assert_eq!(engine.commit(&q.candidates.items[1]), "〖");
        assert_eq!(
            engine.committed_symbol_pair("〖", false),
            Some(PairEdit::Insert {
                text: "〖〗".into(),
                back: 1
            })
        );
        assert_eq!(engine.pair_backspace(), Some(('〖', '〗')));
        assert_eq!(engine.rime_punctuation('"', false, true, true), None);
        assert_eq!(
            engine.rime_punctuation('"', false, false, true),
            Some(PairEdit::Insert {
                text: "«»".into(),
                back: 1
            })
        );
        assert_eq!(
            engine.rime_punctuation('"', false, false, true),
            Some(PairEdit::Skip { closer: '»' })
        );
        engine.set_pair_punctuation(false, false);
        assert_eq!(
            engine.rime_punctuation('"', false, false, true),
            Some(PairEdit::Insert {
                text: "«".into(),
                back: 0
            })
        );
        assert_eq!(
            engine.rime_punctuation('\'', true, false, false),
            Some(PairEdit::Insert {
                text: "‘".into(),
                back: 0
            })
        );
    }

    #[test]
    #[ignore = "set YIMA_RIME_SYMBOLS_FIXTURE to a checked-out rime-prelude symbols.yaml"]
    fn current_rime_prelude_fixture() {
        let fixture = std::env::var_os("YIMA_RIME_SYMBOLS_FIXTURE").unwrap();
        let raw = std::fs::read_to_string(fixture).unwrap();
        let rules = RimePunctuation::parse(&raw).unwrap();
        let (full, half, skipped) = rules.counts();
        println!("rime-prelude: full={full} half={half} unsupported={skipped}");
        assert!(full >= 25 && half >= 25);
        assert_eq!(rules.get(' ', true), Some(&Rule::Commit("　".into())));
        assert!(
            matches!(rules.get('[', true), Some(Rule::Choices(items)) if items.first().is_some_and(|s| s == "「"))
        );
        assert!(matches!(rules.get('"', false), Some(Rule::Pair('“', '”'))));
    }
}
