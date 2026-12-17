//! 显式造词（`Shift + Space`）的词库编组与 `.dict.yaml` 持久化：
//! 支持按直接辅码单字编组（`que;xx gao;yy`）或词辅码规则保存至 `user/learning/user_words.dict.yaml`，
//! 并支持在启动时加载进用户词库与右键删除同步清理。

use std::path::Path;

/// 显式造词写入词库的编码格式规则（配置项 `[general] user_word_code_rule`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UserWordCodeRule {
    /// 逐字「音节;单字辅码」（缺省，与万象 / `pinyin_simp` `jichu.dict.yaml` 同构：`que;xx gao;yy`）。
    #[default]
    PerChar,

    /// 2 码词辅码规则（2 字 1+1，3 字 1+1+1，4+ 字 1+1+1+末1：`que gao;xy`）。
    Phrase2,

    /// 4 码词辅码规则（2 字 2+2，3 字 1+1+2，4+ 字 1+1+1+末1：`que gao;xxyy`）。
    Phrase4,

    /// 仅存纯拼音音节（`que gao`）。
    PinyinOnly,
}

/// 显式造词成功后的回执信息，供界面浮窗提示编码结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MadeWord {
    pub text: String,
    pub code: String,
}

pub(crate) const USER_WORDS_YAML_FILE: &str = "user_words.dict.yaml";

const YAML_HEADER: &str = "# Rime dictionary\n# encoding: utf-8\n# 逸码主动造词（显式和引导收录）\n---\nname: user_words\nsort: by_weight\n...\n";

/// 按 `rule` 与当前辅码分隔符 `sep` 生成造词编码串。
/// - `aux_hints` 与 `text.chars()` 对齐（记录选字时实际命中的辅码，解决一字多码歧义）；
/// - 某字无 hint 时回落到 `lookup_char_aux(ch)` 查当前激活辅码表；均无码时仅保留音节。
pub(crate) fn format_user_word_code<F>(
    text: &str,
    syllables: &[String],
    aux_hints: &[Option<String>],
    mut lookup_char_aux: F,
    sep: char,
    rule: UserWordCodeRule,
) -> String
where
    F: FnMut(char) -> Option<String>,
{
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() || chars.len() != syllables.len() {
        return syllables.join(" ");
    }
    if rule == UserWordCodeRule::PinyinOnly {
        return syllables.join(" ");
    }

    let char_aux: Vec<Option<String>> = chars
        .iter()
        .enumerate()
        .map(|(i, &ch)| {
            aux_hints
                .get(i)
                .and_then(|h| h.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .or_else(|| lookup_char_aux(ch).filter(|s| !s.trim().is_empty()))
        })
        .collect();

    match rule {
        UserWordCodeRule::PinyinOnly => syllables.join(" "),
        UserWordCodeRule::PerChar => syllables
            .iter()
            .zip(char_aux.iter())
            .map(|(syl, aux)| match aux {
                Some(code) => format!("{syl}{sep}{code}"),
                None => syl.clone(),
            })
            .collect::<Vec<_>>()
            .join(" "),
        UserWordCodeRule::Phrase2 => {
            let base = syllables.join(" ");
            if let Some(phrase_aux) = compose_phrase2_aux(&char_aux) {
                format!("{base}{sep}{phrase_aux}")
            } else {
                base
            }
        }
        UserWordCodeRule::Phrase4 => {
            let base = syllables.join(" ");
            if let Some(phrase_aux) = compose_phrase4_aux(&char_aux) {
                format!("{base}{sep}{phrase_aux}")
            } else {
                base
            }
        }
    }
}

fn take_prefix(s: &str, count: usize) -> Option<String> {
    let taken: String = s.chars().take(count).collect();
    (!taken.is_empty()).then_some(taken)
}

/// 2 码/通用词辅码：2 字 `1+1`、3 字 `1+1+1`、4+ 字 `1+1+1+末1`
fn compose_phrase2_aux(aux: &[Option<String>]) -> Option<String> {
    let slices: Vec<&str> = aux
        .iter()
        .map(|a| a.as_deref())
        .collect::<Option<Vec<_>>>()?;
    match slices.as_slice() {
        [a, b] => Some(format!("{}{}", take_prefix(a, 1)?, take_prefix(b, 1)?)),
        [a, b, c] => Some(format!(
            "{}{}{}",
            take_prefix(a, 1)?,
            take_prefix(b, 1)?,
            take_prefix(c, 1)?
        )),
        [a, b, c, .., last] => Some(format!(
            "{}{}{}{}",
            take_prefix(a, 1)?,
            take_prefix(b, 1)?,
            take_prefix(c, 1)?,
            take_prefix(last, 1)?
        )),
        _ => None,
    }
}

/// 4 码词辅码：2 字 `2+2`、3 字 `1+1+2`、4+ 字 `1+1+1+末1`
fn compose_phrase4_aux(aux: &[Option<String>]) -> Option<String> {
    let slices: Vec<&str> = aux
        .iter()
        .map(|a| a.as_deref())
        .collect::<Option<Vec<_>>>()?;
    match slices.as_slice() {
        [a, b] => Some(format!("{}{}", take_prefix(a, 2)?, take_prefix(b, 2)?)),
        [a, b, c] => Some(format!(
            "{}{}{}",
            take_prefix(a, 1)?,
            take_prefix(b, 1)?,
            take_prefix(c, 2)?
        )),
        [a, b, c, .., last] => Some(format!(
            "{}{}{}{}",
            take_prefix(a, 1)?,
            take_prefix(b, 1)?,
            take_prefix(c, 1)?,
            take_prefix(last, 1)?
        )),
        _ => None,
    }
}

/// 按当前方案编码规则将系统/用户造词导出为标准 Rime/万象 `.dict.yaml` 或通用 TSV（`词条\t编码\t词频`）。
pub fn export_words_with_codes<F>(
    words: &[(String, Vec<String>, u32)],
    format_yaml: bool,
    mut lookup_char_aux: F,
    sep: char,
    rule: UserWordCodeRule,
) -> String
where
    F: FnMut(char) -> Option<String>,
{
    let mut out = String::new();
    if format_yaml {
        out.push_str("# Rime dictionary\n# encoding: utf-8\n# 逸码系统造词导出（与当前方案词库格式一致）\n---\nname: yima_system_words\nsort: by_weight\n...\n");
    }
    for (word, syllables, weight) in words {
        let word = word.trim();
        if word.is_empty() || syllables.is_empty() {
            continue;
        }
        let code = format_user_word_code(word, syllables, &[], &mut lookup_char_aux, sep, rule);
        if code.is_empty() {
            continue;
        }
        out.push_str(&format!("{word}\t{code}\t{}\n", (*weight).max(1)));
    }
    out
}

/// 按当前输入侧返回显式造词持久化文件路径（拼音共享 `user_words.dict.yaml`，形码按方案隔离 `user_words.<scheme>.dict.yaml`）。
pub fn user_words_yaml_path(learning_dir: &Path, scheme_key: Option<&str>) -> std::path::PathBuf {
    match scheme_key.map(str::trim).filter(|s| !s.is_empty()) {
        Some(scheme) => learning_dir.join(format!("user_words.{scheme}.dict.yaml")),
        None => learning_dir.join(USER_WORDS_YAML_FILE),
    }
}

/// 判断文件名是否为个人自造词 YAML（主表或分方案形码表）。
pub fn is_user_words_yaml_name(name: &str) -> bool {
    name == USER_WORDS_YAML_FILE || scheme_from_user_words_yaml_name(name).is_some()
}

/// 从 `user_words.<scheme>.dict.yaml` 提取形码方案键。
pub fn scheme_from_user_words_yaml_name(name: &str) -> Option<&str> {
    let scheme = name
        .strip_prefix("user_words.")?
        .strip_suffix(".dict.yaml")?;
    (!scheme.is_empty()).then_some(scheme)
}

fn iter_yaml_word_rows(raw: &str) -> impl Iterator<Item = (&str, &str)> {
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut in_body = !text.lines().any(|l| l.trim() == "...");
    text.lines().filter_map(move |line| {
        let trimmed = line.trim();
        if !in_body {
            if trimmed == "..." {
                in_body = true;
            }
            return None;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            return None;
        }
        let mut cols = trimmed.split('\t');
        let word = cols.next().map(str::trim).filter(|s| !s.is_empty())?;
        let code_col = cols.next().map(str::trim).filter(|s| !s.is_empty())?;
        Some((word, code_col))
    })
}

/// 从 `user_words.dict.yaml` 读出 `(词条, 纯音节列表)`，剥离每个音节上的 `;辅码` / `/辅码`。
pub(crate) fn load_user_words_yaml(path: &Path) -> Vec<(String, Vec<String>)> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    iter_yaml_word_rows(&raw)
        .filter_map(|(word, code_col)| {
            let syllables: Vec<String> = code_col
                .split_whitespace()
                .filter_map(|seg| {
                    let syl = seg
                        .split_once(|c: char| !c.is_ascii_alphanumeric())
                        .map_or(seg, |(head, _)| head)
                        .trim();
                    (!syl.is_empty()).then(|| syl.to_ascii_lowercase())
                })
                .collect();
            (!syllables.is_empty()).then(|| (word.to_owned(), syllables))
        })
        .collect()
}

/// 从分方案形码词表 `user_words.<scheme>.dict.yaml` 读出 `(词条, 编码)`。
pub fn load_user_code_words_yaml(path: &Path) -> Vec<(String, String)> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    iter_yaml_word_rows(&raw)
        .filter_map(|(word, code_col)| {
            let code = code_col.trim().to_ascii_lowercase();
            (!code.is_empty() && code.len() <= 10 && code.bytes().all(|b| b.is_ascii_lowercase()))
                .then(|| (word.to_owned(), code))
        })
        .collect()
}

/// 原子写入（或去重追加）一条显式造词到 `user_words*.dict.yaml`（同步校验既有文件 UTF-8 完整性）。
pub fn append_user_word_yaml(path: &Path, word: &str, code: &str) -> std::io::Result<()> {
    let word = word.trim();
    let code = code.trim();
    if word.is_empty() || code.is_empty() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let existing = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err),
    };
    let target_prefix = format!("{word}\t{code}");
    for line in existing.lines() {
        let t = line.trim();
        if t.strip_prefix(&target_prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('\t'))
        {
            return Ok(());
        }
    }
    let mut next = if existing.is_empty() {
        YAML_HEADER.to_owned()
    } else {
        let mut s = existing;
        if !s.ends_with('\n') {
            s.push('\n');
        }
        s
    };
    next.push_str(&format!("{word}\t{code}\t100\n"));
    crate::storage::write_atomic(path, |w| std::io::Write::write_all(w, next.as_bytes()))
}

/// 从 `user_words.dict.yaml` 中删除指定词条（右键「删除此词」时调用）。
pub fn remove_user_word_yaml(path: &Path, word: &str) -> std::io::Result<()> {
    remove_yaml_rows(path, |w, _| w == word.trim())
}

/// 从分方案形码 `user_words.<scheme>.dict.yaml` 中按 `(词条, 编码)` 精确删除记录。
pub fn remove_user_code_word_yaml(path: &Path, word: &str, code: &str) -> std::io::Result<()> {
    let target_word = word.trim();
    let target_code = code.trim();
    remove_yaml_rows(path, |w, c| {
        w == target_word && c.eq_ignore_ascii_case(target_code)
    })
}

fn remove_yaml_rows<F>(path: &Path, mut should_remove: F) -> std::io::Result<()>
where
    F: FnMut(&str, &str) -> bool,
{
    let Ok(existing) = std::fs::read_to_string(path) else {
        return Ok(());
    };
    let mut kept = Vec::new();
    let mut changed = false;
    for line in existing.lines() {
        let trimmed = line.trim();
        let mut cols = trimmed.split('\t');
        let is_match = !trimmed.starts_with('#')
            && cols
                .next()
                .zip(cols.next())
                .is_some_and(|(w, c)| should_remove(w.trim(), c.trim()));
        if is_match {
            changed = true;
            continue;
        }
        kept.push(line);
    }
    if !changed {
        return Ok(());
    }
    let mut out = kept.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    crate::storage::write_atomic(path, |w| std::io::Write::write_all(w, out.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_user_word_codes_across_rules() {
        let syls = vec!["que".to_owned(), "gao".to_owned()];
        let lookup = |ch: char| match ch {
            '确' => Some("iv".to_owned()),
            '稿' => Some("oi".to_owned()),
            _ => None,
        };
        assert_eq!(
            format_user_word_code("确稿", &syls, &[], lookup, ';', UserWordCodeRule::PerChar),
            "que;iv gao;oi"
        );
        // 选字时手动命中优先覆盖查表默认值
        assert_eq!(
            format_user_word_code(
                "确稿",
                &syls,
                &[Some("aa".to_owned()), None],
                lookup,
                '/',
                UserWordCodeRule::PerChar
            ),
            "que/aa gao/oi"
        );
        assert_eq!(
            format_user_word_code("确稿", &syls, &[], lookup, ';', UserWordCodeRule::Phrase2),
            "que gao;io"
        );
        assert_eq!(
            format_user_word_code("确稿", &syls, &[], lookup, ';', UserWordCodeRule::Phrase4),
            "que gao;ivoi"
        );
        assert_eq!(
            format_user_word_code(
                "确稿",
                &syls,
                &[],
                lookup,
                ';',
                UserWordCodeRule::PinyinOnly
            ),
            "que gao"
        );

        let four = vec![
            "ren".to_owned(),
            "gong".to_owned(),
            "zhi".to_owned(),
            "neng".to_owned(),
        ];
        let lookup4 = |ch: char| match ch {
            '人' => Some("aa".to_owned()),
            '工' => Some("bb".to_owned()),
            '智' => Some("cc".to_owned()),
            '能' => Some("dd".to_owned()),
            _ => None,
        };
        assert_eq!(
            format_user_word_code(
                "人工智能",
                &four,
                &[],
                lookup4,
                ';',
                UserWordCodeRule::Phrase4
            ),
            "ren gong zhi neng;abcd"
        );
    }

    #[test]
    fn yaml_roundtrip_append_load_and_remove() {
        let dir = std::env::temp_dir().join(format!("yima-user-words-yaml-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(USER_WORDS_YAML_FILE);

        append_user_word_yaml(&path, "确稿", "que;iv gao;oi").unwrap();
        // 重复追加不产生第二行
        append_user_word_yaml(&path, "确稿", "que;iv gao;oi").unwrap();
        append_user_word_yaml(&path, "逸码", "yi;aa ma;bb").unwrap();

        let loaded = load_user_words_yaml(&path);
        assert_eq!(
            loaded,
            vec![
                ("确稿".to_owned(), vec!["que".to_owned(), "gao".to_owned()]),
                ("逸码".to_owned(), vec!["yi".to_owned(), "ma".to_owned()]),
            ]
        );

        remove_user_word_yaml(&path, "确稿").unwrap();
        let after = load_user_words_yaml(&path);
        assert_eq!(
            after,
            vec![("逸码".to_owned(), vec!["yi".to_owned(), "ma".to_owned()])]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
