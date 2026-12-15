//! Rime 的 `$1h` 表示第一个捕获组接字母 h，与 regex 自带替换的名字贪读不同。

use regex::{Captures, Regex};

pub(super) enum Piece {
    Literal(u8),
    Capture(usize),
}

pub(super) fn parse(raw: &str, regex: &Regex) -> Option<Vec<Piece>> {
    let mut pieces = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        i += 1;
        if b.is_ascii_lowercase() {
            pieces.push(Piece::Literal(b));
        } else if b == b'$' {
            let index = if bytes.get(i) == Some(&b'{') {
                i += 1;
                let len = raw[i..].find('}')?;
                let key = &raw[i..i + len];
                i += len + 1;
                if key.bytes().all(|b| b.is_ascii_digit()) {
                    key.parse::<usize>().ok()?
                } else {
                    regex.capture_names().position(|name| name == Some(key))?
                }
            } else {
                let start = i;
                while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
                raw[start..i].parse::<usize>().ok()?
            };
            if index >= regex.captures_len() {
                return None;
            }
            pieces.push(Piece::Capture(index));
        } else {
            return None;
        }
    }
    Some(pieces)
}

pub(super) fn expand(
    regex: &Regex,
    pieces: &[Piece],
    syllable: &str,
    limit: usize,
) -> Option<String> {
    let mut out = String::new();
    let mut offset = 0;
    let mut matched = false;
    for captures in regex.captures_iter(syllable) {
        matched = true;
        let whole = captures.get(0).expect("regex capture 0 is always present");
        out.push_str(&syllable[offset..whole.start()]);
        for piece in pieces {
            append(&mut out, piece, &captures);
            if out.len() > limit {
                return Some(out);
            }
        }
        offset = whole.end();
    }
    if !matched {
        return None;
    }
    out.push_str(&syllable[offset..]);
    Some(out)
}

fn append(output: &mut String, piece: &Piece, matches: &Captures<'_>) {
    match *piece {
        Piece::Literal(byte) => output.push(char::from(byte)),
        Piece::Capture(index) => {
            if let Some(value) = matches.get(index) {
                output.push_str(value.as_str());
            }
        }
    }
}
