//! 对升级目录和回退时的真实访问顺序做回归，不需要 Windows UI。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::load;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "yima-startup-dictionary-{}-{id}",
                std::process::id()
            ));
            match fs::create_dir(&root) {
                Ok(()) => return Self(root),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("cannot create dictionary test directory: {error}"),
            }
        }
    }

    fn fixture(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, contents).unwrap();
        path
    }

    fn run(
        &self,
        override_path: Option<PathBuf>,
        sample: PathBuf,
        attempts: &mut Vec<PathBuf>,
    ) -> Result<(String, PathBuf), &'static str> {
        let check_binary = override_path.is_none();
        load(
            &self.0,
            override_path,
            sample,
            |path: &Path, require_binary| {
                assert_eq!(
                    require_binary,
                    check_binary && default_bundled_path(&self.0, path)
                );
                attempts.push(path.to_owned());
                match fs::read_to_string(path).as_deref() {
                    Ok("bad-dict") | Err(_) => Err("dictionary"),
                    Ok("bad-glossary") => Err("glossary"),
                    Ok(text) => Ok(text.to_owned()),
                }
            },
            |_, error| *error == "dictionary",
        )
    }
}

fn default_bundled_path(root: &Path, path: &Path) -> bool {
    path == root.join("dict.ym") || path == root.join("dict.qj")
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn valid_new_dictionary_wins_when_both_exist() {
    let f = Fixture::new();
    let old = f.fixture("dict.qj", "old words");
    let new = f.fixture("dict.ym", "new words");
    let sample = f.fixture("sample.tsv", "sample");
    let mut attempts = Vec::new();
    assert_eq!(
        f.run(None, sample, &mut attempts),
        Ok(("new words".into(), new.clone()))
    );
    assert_eq!(attempts, [new]);
    assert_eq!(fs::read_to_string(old).unwrap(), "old words");
}

#[test]
fn valid_old_dictionary_starts_without_a_new_file() {
    let f = Fixture::new();
    let old = f.fixture("dict.qj", "old words");
    let sample = f.fixture("sample.tsv", "sample");
    let mut attempts = Vec::new();
    assert_eq!(
        f.run(None, sample, &mut attempts),
        Ok(("old words".into(), old.clone()))
    );
    assert_eq!(attempts, [old]);
}

#[test]
fn corrupt_new_falls_back_to_valid_old_not_sample_and_keeps_both() {
    let f = Fixture::new();
    let old = f.fixture("dict.qj", "old words");
    let new = f.fixture("dict.ym", "bad-dict");
    let sample = f.fixture("sample.tsv", "sample");
    let mut attempts = Vec::new();
    assert_eq!(
        f.run(None, sample, &mut attempts),
        Ok(("old words".into(), old.clone()))
    );
    assert_eq!(attempts, [new.clone(), old.clone()]);
    assert_eq!(fs::read_to_string(new).unwrap(), "bad-dict");
    assert_eq!(fs::read_to_string(old).unwrap(), "old words");
}

#[test]
fn sample_is_attempted_once_only_after_bundled_dictionary_errors() {
    let f = Fixture::new();
    let new = f.fixture("dict.ym", "bad-dict");
    let old = f.fixture("dict.qj", "bad-dict");
    let sample = f.fixture("sample.tsv", "sample");
    let mut attempts = Vec::new();
    assert_eq!(
        f.run(None, sample.clone(), &mut attempts),
        Ok(("sample".into(), sample.clone()))
    );
    assert_eq!(attempts, [new, old, sample.clone()]);
    attempts.clear();
    assert!(
        f.run(Some(sample.clone()), sample.clone(), &mut attempts)
            .is_ok()
    );
    assert_eq!(attempts, [sample]);
}

#[test]
fn explicit_path_is_respected_and_does_not_silently_substitute_bundled_data() {
    let f = Fixture::new();
    f.fixture("dict.ym", "bundled");
    f.fixture("dict.qj", "legacy");
    let explicit = f.fixture("custom.tsv", "custom");
    let sample = f.fixture("sample.tsv", "sample");
    let mut attempts = Vec::new();
    assert_eq!(
        f.run(Some(explicit.clone()), sample.clone(), &mut attempts),
        Ok(("custom".into(), explicit.clone()))
    );
    assert_eq!(attempts.as_slice(), std::slice::from_ref(&explicit));
    fs::write(&explicit, "bad-dict").unwrap();
    attempts.clear();
    assert_eq!(
        f.run(Some(explicit.clone()), sample.clone(), &mut attempts),
        Ok(("sample".into(), sample.clone()))
    );
    assert_eq!(attempts, [explicit, sample]);
}

#[test]
fn non_dictionary_error_is_not_hidden_by_another_dictionary() {
    let f = Fixture::new();
    let new = f.fixture("dict.ym", "bad-glossary");
    f.fixture("dict.qj", "old words");
    let sample = f.fixture("sample.tsv", "sample");
    let mut attempts = Vec::new();
    assert_eq!(f.run(None, sample, &mut attempts), Err("glossary"));
    assert_eq!(attempts, [new]);
}
