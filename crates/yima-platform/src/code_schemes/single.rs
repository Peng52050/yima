//! User-selectable replacement of shipped single-character tables, isolated from scheme rules and phrases.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use yima_dictionary::CodeTable;

use super::CodeSchemeEntry;

const ROOT: &str = "single-codes";
const IDS: &[&str] = &["yima", "yima_easy", "yima_easy_fixed3", "yima_yi"];
const MAX_SOURCE: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SingleTable {
    Primary,
    Fixed3,
}

impl SingleTable {
    pub fn supports(id: &str) -> bool {
        IDS.contains(&id)
    }

    pub fn available(self, entry: &CodeSchemeEntry) -> bool {
        entry.bundled && Self::supports(&entry.id) && self.factory_path(entry).is_some()
    }

    pub fn factory_path(self, entry: &CodeSchemeEntry) -> Option<&Path> {
        match self {
            Self::Primary => Some(&entry.table),
            Self::Fixed3 => entry.fixed3_table.as_deref(),
        }
    }

    pub fn override_path(self, entry: &CodeSchemeEntry) -> Option<&Path> {
        match self {
            Self::Primary => entry.table_override.as_deref(),
            Self::Fixed3 => entry.fixed3_override.as_deref(),
        }
    }

    pub(crate) fn user_path(self, root: &Path, id: &str) -> Option<PathBuf> {
        if !Self::supports(id) || self == Self::Fixed3 && id != "yima_yi" {
            return None;
        }
        let suffix = if self == Self::Fixed3 { "-fixed3" } else { "" };
        Some(root.join(ROOT).join(format!("{id}{suffix}.tsv")))
    }

    /// The full selection is read and validated before changing a single byte of user data.
    pub fn preview(self, id: &str, source: &Path) -> io::Result<(String, usize)> {
        let (normalized, parsed) = self.read_replacement(id, source)?;
        Ok((normalized, parsed.codes_with_lines().count()))
    }

    pub(crate) fn read_replacement(
        self,
        id: &str,
        source: &Path,
    ) -> io::Result<(String, CodeTable)> {
        let mut raw = String::new();
        fs::File::open(source)?
            .take(MAX_SOURCE + 1)
            .read_to_string(&mut raw)?;
        if raw.len() as u64 > MAX_SOURCE {
            return Err(invalid("single-character table exceeds 8 MiB"));
        }
        self.normalize(id, &raw)
    }

    fn normalize(self, id: &str, source: &str) -> io::Result<(String, CodeTable)> {
        let mut rows = Vec::new();
        let mut seen = HashSet::new();
        let mut counts = HashMap::<&str, u32>::new();
        for (index, line) in source.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fail = || {
                invalid(format!(
                    "line {}: expected a single character and a valid code",
                    index + 1
                ))
            };
            let fields: Vec<_> = line.split_whitespace().collect();
            let [first, second, tail @ ..] = fields.as_slice() else {
                return Err(fail());
            };
            let character = |text: &str| {
                let mut chars = text.chars();
                chars
                    .next()
                    .is_some_and(|ch| !ch.is_ascii() && !ch.is_control())
                    && chars.next().is_none()
            };
            // The owner V20 text starts with 21 two-character X_ records, not one-key single entries.
            if id == "yima"
                && tail.is_empty()
                && first.chars().count() == 2
                && first.chars().all(|ch| !ch.is_ascii())
                && matches!(second.as_bytes(), [b'a'..=b'z', b'_'])
            {
                continue;
            }
            let (word, code) = if character(first) {
                (*first, *second)
            } else if character(second) && tail.is_empty() {
                (*second, *first)
            } else {
                return Err(fail());
            };
            let (extra, weight) = match *tail {
                [] => (None, None),
                [value] => match value.parse::<u32>() {
                    Ok(value) => (None, Some(value)),
                    Err(_) if id == "yima_easy" => (Some(value), None),
                    Err(_) => return Err(fail()),
                },
                _ => return Err(fail()),
            };
            for key in [Some(code), extra].into_iter().flatten() {
                if !valid_code(id, self, key) {
                    return Err(fail());
                }
                if seen.insert((word, key)) {
                    rows.push((word, key, weight));
                    *counts.entry(key).or_default() += 1;
                }
            }
        }
        if rows.is_empty() {
            return Err(invalid("single-character table is empty"));
        }
        let mut tsv = String::new();
        for (word, code, weight) in rows {
            use std::fmt::Write as _;
            let remaining = counts.get_mut(code).expect("counted");
            writeln!(tsv, "{word}\t{code}\t{}", weight.unwrap_or(*remaining)).expect("string");
            *remaining -= 1;
        }
        let parsed = CodeTable::parse(&tsv).map_err(|error| invalid(error.to_string()))?;
        Ok((tsv, parsed))
    }

    pub fn install(self, root: &Path, id: &str, text: &str) -> io::Result<()> {
        let path = self.checked_path(root, id)?;
        let (text, _) = self.normalize(id, text)?;
        if path.exists() {
            backup(&path)?;
        }
        yima_core::storage::write_atomic_strict(&path, |out| out.write_all(text.as_bytes()))
    }

    pub fn restore_factory(self, root: &Path, id: &str) -> io::Result<()> {
        let path = self.checked_path(root, id)?;
        if path.exists() {
            backup(&path)?;
            fs::remove_file(path)?;
        }
        Ok(())
    }

    fn checked_path(self, root: &Path, id: &str) -> io::Result<PathBuf> {
        let path = self
            .user_path(root, id)
            .ok_or_else(|| invalid("unknown built-in table"))?;
        for item in [
            path.parent().expect("managed path"),
            path.as_path(),
            &path.with_extension("previous"),
        ] {
            match fs::symlink_metadata(item) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(invalid("linked override path"));
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(path)
    }
}

fn backup(path: &Path) -> io::Result<()> {
    let mut previous = fs::File::open(path)?;
    if previous.metadata()?.len() > MAX_SOURCE {
        return Err(invalid(
            "current override exceeds 8 MiB; move it out manually before replacing",
        ));
    }
    yima_core::storage::write_atomic_strict(&path.with_extension("previous"), |out| {
        io::copy(&mut previous, out).map(|_| ())
    })
}

fn valid_code(id: &str, variant: SingleTable, code: &str) -> bool {
    if !code.bytes().all(|byte| byte.is_ascii_lowercase()) {
        return false;
    }
    if id == "yima" {
        const MAJOR: &str = "abcdfghjklmnpqstvwxyz";
        const MINOR: &str = "eruio";
        (1..=32).contains(&code.len())
            && MAJOR.contains(&code[..1])
            && (code.len() <= 2 || code[2..].chars().all(|key| MINOR.contains(key)))
    } else {
        let min = if variant == SingleTable::Fixed3 || id == "yima_easy_fixed3" {
            1
        } else {
            2
        };
        (min..=3).contains(&code.len())
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

pub fn single_table_snapshot(root: &Path) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
    IDS.iter()
        .flat_map(|id| {
            [SingleTable::Primary, SingleTable::Fixed3]
                .into_iter()
                .filter_map(|mode| mode.user_path(root, id))
        })
        .filter_map(|path| {
            let meta = fs::metadata(&path).ok()?;
            Some((path, meta.modified().ok(), meta.len()))
        })
        .collect()
}
