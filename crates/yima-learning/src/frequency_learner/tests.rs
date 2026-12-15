//! 词频、选择键与上下文记录的行为约束。

use super::{Candidate, Context, FrequencyLearner, Learner};
use yima_core::CandidateKind;

#[test]
fn undo_reverts_recorded_choice_and_transition_without_touching_other_words() {
    let mut learner = FrequencyLearner::parse("乙丙\t3\n");
    learner.set_half_life_days(0.0);
    let word = Candidate {
        text: "甲乙".into(),
        kind: CandidateKind::Chinese,
        syllables: vec![],
        reading: None,
        translation: None,
        aux_code: None,
    };
    learner.record(&word);
    learner.record_choice("jy", "jiayi", &word.text);
    let context = Context::after("以前");
    learner.record_transition(context, &word.text, 2);
    assert_eq!(learner.weight(&word.text), 1);
    assert_eq!(learner.choice_weight("jy", &word.text), 1);
    assert_eq!(learner.choice_weight("jiayi", &word.text), 1);
    assert_eq!(
        learner.user_ngram().unwrap().pair(Some("以前"), &word.text),
        2
    );
    learner.unrecord(&word.text);
    learner.unrecord_choice("jy", "jiayi", &word.text);
    learner.unrecord_transition(context, &word.text, 2);
    assert_eq!(learner.weight(&word.text), 0);
    assert_eq!(learner.weight("乙丙"), 3);
    assert_eq!(learner.choice_weight("jy", &word.text), 0);
    assert_eq!(learner.choice_weight("jiayi", &word.text), 0);
    assert!(learner.user_ngram().is_none());
}

#[test]
fn unsaved_scene_retries_even_if_shared_statistics_are_already_saved() {
    let mut learner = FrequencyLearner::parse("");
    assert!(!learner.has_unsaved());
    for i in 0..learner.profile_ngram_dirty.len() {
        learner.profile_ngram_dirty[i] = true;
        assert!(learner.has_unsaved());
        learner.profile_ngram_dirty[i] = false;
        assert!(!learner.has_unsaved());
    }
}

#[test]
fn strict_profiles_do_not_write_or_read_pooled_counts_and_persist_independently() {
    use std::time::{SystemTime, UNIX_EPOCH};
    use yima_core::AppProfile;

    let temp = std::env::temp_dir().join(format!(
        "yima-scene-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&temp).unwrap();
    let frequency = temp.join("user-freq.tsv");
    let pooled = temp.join(super::USER_NGRAM_FILE);
    std::fs::write(&pooled, "此前\t旧合并\t8\n").unwrap();
    std::fs::write(
        temp.join(super::LEGACY_PROFILE_NGRAM_FILES[2]),
        "此前\t旧公文\t4\n",
    )
    .unwrap();

    let ctx = Context::after("此前");
    let mut learner = FrequencyLearner::from_path(&frequency).unwrap();
    assert!(learner.user_ngram().is_none());
    learner.record_transition(ctx, "通用词", 3);
    learner.set_app_profile(AppProfile::Dev);
    assert!(learner.user_ngram().is_none());
    learner.record_transition(ctx, "代码词", 4);
    learner.set_app_profile(AppProfile::Chat);
    assert!(learner.user_ngram().is_none());
    assert!(learner.set_scene_global_fallback(true));
    assert_eq!(
        learner.user_ngram().unwrap().pair(Some("此前"), "旧合并"),
        8
    );
    learner.set_scene_global_fallback(false);
    learner.record_transition(ctx, "聊天词", 2);
    learner.set_app_profile(AppProfile::Doc);
    assert_eq!(
        learner.user_ngram().unwrap().pair(Some("此前"), "旧公文"),
        4
    );
    learner.record_transition(ctx, "公文词", 1);
    let doc_output = temp.join(super::PROFILE_NGRAM_FILES[2]);
    std::fs::create_dir(&doc_output).unwrap();
    learner.flush();
    assert!(learner.has_unsaved());
    assert!(learner.profile_ngram_dirty[2]);
    assert!(!learner.profile_ngram_dirty[0]);
    std::fs::remove_dir(&doc_output).unwrap();
    learner.flush();
    assert!(!learner.has_unsaved());
    assert_eq!(
        std::fs::read_to_string(&pooled).unwrap(),
        "此前\t旧合并\t8\n"
    );

    let mut loaded = FrequencyLearner::from_path(&frequency).unwrap();
    for (scene, own, other) in [
        (AppProfile::Dev, "代码词", "公文词"),
        (AppProfile::Doc, "公文词", "聊天词"),
        (AppProfile::Chat, "聊天词", "通用词"),
        (AppProfile::General, "通用词", "代码词"),
    ] {
        loaded.set_app_profile(scene);
        let model = loaded.user_ngram().unwrap();
        assert!(model.pair(Some("此前"), own) > 0);
        assert_eq!(model.pair(Some("此前"), other), 0);
        assert_eq!(model.pair(Some("此前"), "旧合并"), 0);
    }
    loaded.set_app_profile(AppProfile::Dev);
    assert!(loaded.forget_pair("此前", "代码词"));
    loaded.flush();
    let mut final_read = FrequencyLearner::from_path(&frequency).unwrap();
    final_read.set_app_profile(AppProfile::Dev);
    assert!(final_read.user_ngram().is_none());
    final_read.set_app_profile(AppProfile::Doc);
    assert_eq!(
        final_read
            .user_ngram()
            .unwrap()
            .pair(Some("此前"), "公文词"),
        1
    );
    let clear_paths = FrequencyLearner::files(&frequency);
    for file in super::PROFILE_NGRAM_FILES
        .into_iter()
        .chain(super::LEGACY_PROFILE_NGRAM_FILES)
    {
        assert!(clear_paths.contains(&temp.join(file)));
    }
    std::fs::remove_dir_all(temp).unwrap();
}
