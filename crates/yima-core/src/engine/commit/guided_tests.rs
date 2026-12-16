use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use yima_dictionary::Dictionary;

use super::{AutoWordMode, Candidate, CandidateKind, Engine, USER_WORDS_YAML_FILE};

struct LearningDir(PathBuf);

impl LearningDir {
    fn new() -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "yima-guided-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn yaml(&self) -> PathBuf {
        self.0.join(USER_WORDS_YAML_FILE)
    }
}

impl Drop for LearningDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn word(text: &str, syllables: &[&str]) -> Candidate {
    Candidate {
        text: text.to_owned(),
        kind: CandidateKind::Chinese,
        syllables: syllables.iter().map(|s| (*s).to_owned()).collect(),
        reading: None,
        translation: None,
        aux_code: None,
    }
}

fn fixture() -> (Engine, LearningDir) {
    let dir = LearningDir::new();
    let mut engine =
        Engine::new(Dictionary::parse("你\tni\t100\n好\thao\t100\n我\two\t100\n").unwrap());
    engine.with_user_words_yaml(&dir.0);
    (engine, dir)
}

fn type_keys(engine: &mut Engine, keys: &str) {
    for c in keys.chars() {
        engine.push(c);
    }
}

#[test]
fn guided_word_saves_the_complete_selection_once_after_multiple_choices() {
    let (mut engine, dir) = fixture();
    engine.set_hold_selections(false);
    type_keys(&mut engine, "wo");
    assert_eq!(engine.commit(&word("我", &["wo"])), "我");
    assert!(engine.start_making_word());
    type_keys(&mut engine, "nihao");
    let (partial, made) = engine.commit_make_word(&word("你", &["ni"]));
    assert_eq!(partial, "");
    assert!(made.is_none());
    assert!(!dir.yaml().exists());
    assert!(engine.is_making_word());
    assert_eq!(engine.composition().text(), "hao");
    let (commit, made) = engine.commit_make_word(&word("好", &["hao"]));
    assert_eq!(commit, "你好");
    assert_eq!(made.unwrap().text, "你好");
    assert!(!engine.is_making_word());
    let file = std::fs::read_to_string(dir.yaml()).unwrap();
    assert_eq!(
        file.lines()
            .filter(|line| line.starts_with("你好\t"))
            .count(),
        1
    );
    assert!(!file.contains("我你"));
}

#[test]
fn guided_word_can_be_cancelled_and_never_persists_private_input() {
    let (mut engine, dir) = fixture();
    assert!(engine.start_making_word());
    type_keys(&mut engine, "ni");
    assert_eq!(engine.take_raw(), "ni");
    assert!(!engine.is_making_word());
    assert!(!dir.yaml().exists());

    assert!(engine.start_making_word());
    engine.set_private(true);
    assert!(!engine.is_making_word());
    assert!(!engine.start_making_word());
    type_keys(&mut engine, "nihao");
    let (commit, made) = engine.commit_make_word(&word("你好", &["ni", "hao"]));
    assert_eq!(commit, "你好");
    assert!(made.is_none());
    assert!(!dir.yaml().exists());

    engine.set_private(false);
    engine.set_auto_word_mode(AutoWordMode::Off);
    assert!(!engine.start_making_word());
}

#[test]
fn shortcut_preserves_partial_choice_then_commits_the_complete_word() {
    use super::ExplicitWordError;

    let (mut engine, dir) = fixture();
    engine.set_hold_selections(true);
    engine.set_auto_word_mode(AutoWordMode::ExplicitOnly);
    type_keys(&mut engine, "nihao");
    let first = word("你", &["ni"]);
    assert_eq!(
        engine.try_commit_explicit_word(Some(&first)),
        Err(ExplicitWordError::Incomplete)
    );
    assert_eq!(engine.composition().text(), "nihao");
    assert!(!dir.yaml().exists());

    assert_eq!(engine.commit(&first), "");
    assert_eq!(engine.composition().text(), "hao");
    let (text, receipt) = engine
        .try_commit_explicit_word(Some(&word("好", &["hao"])))
        .unwrap();
    assert_eq!(text, "你好");
    assert_eq!(receipt.text, "你好");
    assert_eq!(receipt.code, "ni hao");
    assert!(engine.composition().is_empty());
    assert!(
        std::fs::read_to_string(dir.yaml())
            .unwrap()
            .contains("你好\tni hao\t100\n")
    );
}

#[test]
fn shortcut_refuses_invalid_private_disabled_and_unwritable_words_without_updating_composition() {
    use super::ExplicitWordError;

    let (mut engine, dir) = fixture();
    type_keys(&mut engine, "nihao");
    let candidate = word("你好", &["ni", "hao"]);
    assert_eq!(
        engine.try_commit_explicit_word(None),
        Err(ExplicitWordError::NoCandidate)
    );
    assert_eq!(
        engine.try_commit_explicit_word(Some(&word("好", &["hao"]))),
        Err(ExplicitWordError::Incomplete)
    );
    engine.set_private(true);
    assert_eq!(
        engine.try_start_making_word(),
        Err(ExplicitWordError::Private)
    );
    assert_eq!(
        engine.try_commit_explicit_word(Some(&candidate)),
        Err(ExplicitWordError::Private)
    );
    assert_eq!(engine.composition().text(), "nihao");
    assert!(!dir.yaml().exists());

    engine.set_private(false);
    engine.set_auto_word_mode(AutoWordMode::Off);
    assert_eq!(
        engine.try_commit_explicit_word(Some(&candidate)),
        Err(ExplicitWordError::Disabled)
    );
    engine.set_auto_word_mode(AutoWordMode::ExplicitOnly);
    engine.set_learning(false);
    assert_eq!(
        engine.try_commit_explicit_word(Some(&candidate)),
        Err(ExplicitWordError::Disabled)
    );
    engine.set_learning(true);
    std::fs::write(dir.yaml(), [0xff]).unwrap();
    assert_eq!(
        engine.try_commit_explicit_word(Some(&candidate)),
        Err(ExplicitWordError::Storage)
    );
    assert_eq!(engine.composition().text(), "nihao");
    assert_eq!(std::fs::read(dir.yaml()).unwrap(), [0xff]);
}

#[test]
fn shortcut_does_not_persist_contact_names_within_a_held_phrase() {
    use super::ExplicitWordError;

    let (mut engine, dir) = fixture();
    assert_eq!(
        engine.set_contacts(&[crate::Contact {
            name: "你好".to_owned(),
            details: Vec::new(),
        }]),
        1
    );
    engine.set_hold_selections(true);
    type_keys(&mut engine, "nihaowo");
    assert_eq!(engine.commit(&word("你好", &["ni", "hao"])), "");
    assert_eq!(engine.held_text(), "你好");
    assert_eq!(
        engine.try_commit_explicit_word(Some(&word("我", &["wo"]))),
        Err(ExplicitWordError::ProtectedWord)
    );
    assert_eq!(engine.composition().text(), "wo");
    assert_eq!(engine.held_text(), "你好");
    assert!(!dir.yaml().exists());
}
