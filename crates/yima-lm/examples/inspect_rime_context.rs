//! Rime 上下文离线诊断，不接入或启用生产语言模型。
use std::{
    collections::HashMap,
    error::Error,
    io::{self, BufRead, Read, Write},
    path::Path,
};
use yima_lm::OctagramModel;

const NONE: i32 = -120_000;
const STRONG: i32 = -120_000;
const WEAK: i32 = -240_000;
const REAR: i32 = -180_000;
const MAX_SIDE: usize = 3;

fn rime_encoded_width(c: char) -> usize {
    match c as u32 {
        0..=0x7f => 1,
        0x4000..=0x9fff => 2,
        n => 1 + (u32::BITS - n.leading_zeros()).div_ceil(7) as usize,
    }
}

fn grade(
    context: &str,
    word: &str,
    rear: bool,
    mut exact: impl FnMut(&str) -> Option<u32>,
) -> (i64, String) {
    let mut best = i64::from(NONE);
    let mut trace = String::new();
    if context.is_empty() {
        return (best, trace);
    }
    let first = context
        .char_indices()
        .rev()
        .nth(MAX_SIDE - 1)
        .map_or(0, |(i, _)| i);
    let context = &context[first..];
    let first_excluded = word.char_indices().nth(MAX_SIDE).map(|(i, _)| i);
    let word_prefix = &word[..first_excluded.unwrap_or(word.len())];
    let context_len = context.chars().count();
    let word_len = word_prefix.chars().count();
    for (suffix, (offset, _)) in context.char_indices().enumerate() {
        let mut query = context[offset..].to_owned();
        let mut n = 0;
        for (i, c) in word_prefix.chars().enumerate() {
            n += rime_encoded_width(c);
            query.push(c);
            if let Some(value) = exact(&query) {
                let whole = suffix == 0 && i + 1 == word_len;
                let penalty = if context_len - suffix + i + 1 >= 3 || whole {
                    STRONG
                } else {
                    WEAK
                };
                best = best.max(i64::from(value) + i64::from(penalty));
                trace.push_str(&format!("{n}:{value},"));
            }
        }
        trace.push(';');
    }
    if rear && first_excluded.is_none() {
        let mut query = word_prefix.to_owned();
        query.push('$');
        if let Some(value) = exact(&query) {
            best = best.max(i64::from(value) + i64::from(REAR));
            trace.push_str(&format!("1:{value},"));
        }
        trace.push(';');
    }
    (best, trace)
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--diagnostic")) {
        return Err(
            "usage: inspect_rime_context --diagnostic <Rime::Grammar/1.0 model.gram>".into(),
        );
    }
    let model = OctagramModel::open(Path::new(&args.next().ok_or("missing model")?))?;
    if args.next().is_some() || model.format() != "Rime::Grammar/1.0" {
        return Err("expected a single compatible Rime::Grammar/1.0 model".into());
    }
    let mut cache = HashMap::new();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut stdin = io::stdin().lock();
    let mut row = Vec::new();
    for index in 0.. {
        row.clear();
        if stdin.by_ref().take(4099).read_until(b'\n', &mut row)? == 0 {
            break;
        }
        let line = row.strip_suffix(b"\n").unwrap_or(&row);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if index >= 10_000 || line.len() > 4096 {
            return Err("diagnostic input exceeds size limit".into());
        }
        let mut fields = std::str::from_utf8(line)?.split('\t');
        let rear = match fields.next() {
            Some("0") => false,
            Some("1") => true,
            _ => return Err("invalid rear flag".into()),
        };
        let context = fields.next().ok_or("missing context")?;
        let word = fields.next().ok_or("missing word")?;
        if fields.next().is_some() {
            return Err("extra column".into());
        }
        let (score, trace) = grade(context, word, rear, |q| {
            if let Some(cached) = cache.get(q) {
                return *cached;
            }
            let result = model.lookup_rime_raw(q);
            cache.insert(q.to_owned(), result);
            result
        });
        writeln!(out, "{:.4}\t{trace}", score as f64 / 10_000.0)?;
    }
    eprintln!("unique trie keys probed: {}", cache.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encoded_width_counts_rime_bytes_not_utf8() {
        assert_eq!(
            ['A', '中', '一', 'é', '𠀀', '\0'].map(rime_encoded_width),
            [1, 2, 2, 3, 4, 1]
        );
    }
    #[test]
    fn scoring_branches_and_trace() {
        let probe = |q: &str| match q {
            "中国" => Some(114421),
            "中国人" => Some(158474),
            "国$" => Some(300000),
            "今天好" => Some(100000),
            "天好" => Some(200000),
            "京城东" => Some(190000),
            "北京城东" => Some(120000),
            _ => None,
        };
        assert_eq!(
            grade("中", "国人", false, probe),
            (38474, "2:114421,4:158474,;".into())
        );
        assert_eq!(grade("中", "国", false, probe).0, -5579);
        assert_eq!(grade("中", "国", true, probe).0, 120000);
        assert_eq!(grade("", "国", true, probe), (-120000, String::new()));
        assert_eq!(grade("今天", "好事", false, probe).0, -20000);
        assert_eq!(grade("北京", "城东", false, probe).0, 70000);
        assert_eq!(grade("中", "南", false, probe).0, -120000);
        assert_eq!(grade("中", "国人后续", true, probe).0, 38474);
    }
}
