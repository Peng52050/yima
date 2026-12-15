//! 精确造词编辑的跨方案隔离、脏状态、文件变化与可逆性。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use yima_core::Learner;

use yima_learning::FrequencyLearner;

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "yima-exact-user-word-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn frequency(&self) -> PathBuf {
        self.0.join("frequency.tsv")
    }

    fn words(&self) -> PathBuf {
        self.0.join("user-code-words.tsv")
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn contains(learner: &FrequencyLearner, scheme: &str, code: &str, text: &str) -> bool {
    learner.user_code_words(scheme).is_some_and(|table| {
        table
            .lookup(code, 10)
            .iter()
            .any(|entry| entry.exact && entry.text == text)
    })
}

#[test]
fn exact_deletion_preserves_other_scheme_and_frequency_after_restart() {
    let dir = TestDir::new();
    let original = "# 词表\r\nwubi\t甲乙\tabcd\r\nother\t甲乙\tzzzz\r\n# 备注\nwubi\t乙丙\tabcd";
    fs::write(dir.words(), original).unwrap();
    fs::write(dir.frequency(), "甲乙\t4\n").unwrap();

    let mut learner = FrequencyLearner::from_path(dir.frequency()).unwrap();
    assert!(learner.code_word_deletion("wubi", "甲乙", "abc").is_none());
    let target = learner.code_word_deletion("wubi", "甲乙", "abcd").unwrap();
    let undo = learner.apply_code_word_edit(&target).unwrap().unwrap();
    assert!(learner.apply_code_word_edit(&target).is_err());
    let restarted = FrequencyLearner::from_path(dir.frequency()).unwrap();
    assert!(!contains(&restarted, "wubi", "abcd", "甲乙"));
    assert!(contains(&restarted, "wubi", "abcd", "乙丙"));
    assert!(contains(&restarted, "other", "zzzz", "甲乙"));
    assert_eq!(fs::read_to_string(dir.frequency()).unwrap(), "甲乙\t4\n");
    assert_eq!(
        fs::read_to_string(dir.words()).unwrap(),
        "# 词表\r\nother\t甲乙\tzzzz\r\n# 备注\nwubi\t乙丙\tabcd"
    );
    assert!(learner.apply_code_word_edit(&undo).unwrap().is_none());
    assert!(learner.apply_code_word_edit(&undo).is_err());
    assert_eq!(fs::read_to_string(dir.words()).unwrap(), original);
    assert!(contains(&learner, "wubi", "abcd", "甲乙"));
}

#[test]
fn duplicate_record_cannot_be_deleted() {
    for duplicate in [
        "wubi\t甲乙\tabcd\nwubi\t甲乙\tabcd\n",
        "wubi\t甲乙\tzzzz\nwubi\t甲乙\tabcd\n",
    ] {
        let dir = TestDir::new();
        fs::write(dir.words(), duplicate).unwrap();
        let learner = FrequencyLearner::from_path(dir.frequency()).unwrap();
        assert!(learner.code_word_deletion("wubi", "甲乙", "abcd").is_none());
        assert_eq!(fs::read_to_string(dir.words()).unwrap(), duplicate);
    }
    assert_rejected("wubi\t甲乙\tabcd\n", "wubi\t甲乙\tabcd\nwubi\t甲乙\tabcd\n");
}

#[test]
fn external_changes_and_stale_targets_are_rejected() {
    assert_rejected("wubi\t甲乙\tabcd\n", "wubi\t甲乙\tzzzz\n");
    let dir = TestDir::new();
    fs::write(dir.words(), "wubi\t甲乙\tabcd\n").unwrap();
    let mut learner = FrequencyLearner::from_path(dir.frequency()).unwrap();
    let target = learner.code_word_deletion("wubi", "甲乙", "abcd").unwrap();
    let mut other = FrequencyLearner::from_path(dir.frequency()).unwrap();
    assert!(other.apply_code_word_edit(&target).is_err());
    learner.learn_code_word("wubi", "甲乙", "zzzz");
    learner.learn_code_word("wubi", "甲乙", "abcd");
    learner.flush();
    assert!(learner.apply_code_word_edit(&target).is_err());
}

#[test]
fn undo_cannot_overwrite_external_changes() {
    let dir = TestDir::new();
    fs::write(dir.words(), "wubi\t甲乙\tabcd\n").unwrap();
    let mut learner = FrequencyLearner::from_path(dir.frequency()).unwrap();
    let target = learner.code_word_deletion("wubi", "甲乙", "abcd").unwrap();
    let undo = learner.apply_code_word_edit(&target).unwrap().unwrap();
    let replaced = "# 新文件\nwubi\t乙丙\tzzzz\n";
    fs::write(dir.words(), replaced).unwrap();
    assert!(learner.apply_code_word_edit(&undo).is_err());
    assert!(!contains(&learner, "wubi", "abcd", "甲乙"));
    assert_eq!(fs::read_to_string(dir.words()).unwrap(), replaced);
}

#[test]
fn a_read_only_store_keeps_the_word() {
    let dir = TestDir::new();
    let original = "wubi\t甲乙\tabcd\n";
    fs::write(dir.words(), original).unwrap();
    let mut learner = FrequencyLearner::from_path(dir.frequency()).unwrap();
    let target = learner.code_word_deletion("wubi", "甲乙", "abcd").unwrap();
    let permissions = fs::metadata(dir.words()).unwrap().permissions();
    let mut read_only = permissions.clone();
    read_only.set_readonly(true);
    fs::set_permissions(dir.words(), read_only).unwrap();
    assert!(learner.apply_code_word_edit(&target).is_err());
    assert!(contains(&learner, "wubi", "abcd", "甲乙"));
    assert_eq!(fs::read_to_string(dir.words()).unwrap(), original);
    fs::set_permissions(dir.words(), permissions).unwrap();
}

fn assert_rejected(initial: &str, current: &str) {
    let dir = TestDir::new();
    let words: &Path = &dir.words();
    fs::write(words, initial).unwrap();
    let mut learner = FrequencyLearner::from_path(dir.frequency()).unwrap();
    let target = learner.code_word_deletion("wubi", "甲乙", "abcd").unwrap();
    fs::write(words, current).unwrap();
    assert!(learner.apply_code_word_edit(&target).is_err());
    assert!(contains(&learner, "wubi", "abcd", "甲乙"));
    assert_eq!(fs::read_to_string(words).unwrap(), current);
}

fn shape_engine(dir: &TestDir, built_in: &str) -> yima_core::Engine {
    use yima_core::{CodeScheme, Engine};
    use yima_dictionary::{CodeTable, Dictionary};

    let learner = FrequencyLearner::from_path(dir.frequency()).unwrap();
    let mut engine =
        Engine::new(Dictionary::parse("你\tni\t10\n").unwrap()).with_learner(Box::new(learner));
    engine.set_code_scheme(Some(CodeScheme::new(
        "wubi".to_owned(),
        CodeTable::parse(built_in).unwrap(),
    )));
    engine.set_phonetic(false);
    engine
}

#[test]
fn engine_deletes_only_an_exact_untransformed_personal_candidate_and_undoes_it() {
    let dir = TestDir::new();
    let saved = "wubi\t甲乙\tabcd\nother\t甲乙\tzzzz\n";
    fs::write(dir.words(), saved).unwrap();
    let mut engine = shape_engine(&dir, "工\tzzzz\t100\n");
    for c in "abc".chars() {
        engine.push(c);
    }
    let prefix = engine.query().unwrap().candidates.items[0].clone();
    assert!(!engine.can_remove_exact_user_code_word(&prefix));
    assert!(
        engine
            .remove_exact_user_code_word(&prefix)
            .unwrap()
            .is_none()
    );
    engine.push('d');
    let exact = engine.query().unwrap().candidates.items[0].clone();
    engine.set_private(true);
    assert!(
        engine
            .remove_exact_user_code_word(&exact)
            .unwrap()
            .is_none()
    );
    engine.set_private(false);
    let undo = engine.remove_exact_user_code_word(&exact).unwrap().unwrap();
    assert_eq!(
        fs::read_to_string(dir.words()).unwrap(),
        "other\t甲乙\tzzzz\n"
    );
    assert!(
        engine
            .remove_exact_user_code_word(&exact)
            .unwrap()
            .is_none()
    );
    engine.set_private(true);
    assert!(!engine.restore_exact_user_code_word(&undo).unwrap());
    engine.set_private(false);
    assert!(engine.restore_exact_user_code_word(&undo).unwrap());
    assert_eq!(fs::read_to_string(dir.words()).unwrap(), saved);
    assert!(engine.restore_exact_user_code_word(&undo).is_err());
}

#[test]
fn engine_fails_closed_for_same_text_in_static_source_or_traditional_projection() {
    let dir = TestDir::new();
    let saved = "wubi\t甲乙\tabcd\n";
    fs::write(dir.words(), saved).unwrap();
    let mut merged = shape_engine(&dir, "甲乙\tabcd\t100\n");
    for c in "abcd".chars() {
        merged.push(c);
    }
    let candidate = merged.query().unwrap().candidates.items[0].clone();
    assert!(
        merged
            .remove_exact_user_code_word(&candidate)
            .unwrap()
            .is_none()
    );

    let mut transformed = shape_engine(&dir, "工\tzzzz\t100\n");
    transformed.set_traditional(yima_core::TraditionalVariant::Standard);
    for c in "abcd".chars() {
        transformed.push(c);
    }
    let candidate = transformed.query().unwrap().candidates.items[0].clone();
    assert!(
        transformed
            .remove_exact_user_code_word(&candidate)
            .unwrap()
            .is_none()
    );
    assert_eq!(fs::read_to_string(dir.words()).unwrap(), saved);
}
