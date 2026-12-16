//! Windows Router 上的两个主动造词入口与重新启动后的用户词。
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use yima_core::{AutoWordMode, Engine};
use yima_dictionary::Dictionary;
use yima_learning::FrequencyLearner;
use yima_platform::protocol::{
    ClientMessage, KeyModifiers, KeyOutcome, PROTOCOL_VERSION, SessionId,
};

use super::{Router, RouterConfig, compose, key};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "yima-router-make-word-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn router(&self, private: bool) -> Router {
        let mut engine =
            Engine::new(Dictionary::parse("泥\tni\t100\n壕\thao\t100\n好\thao\t90\n").unwrap())
                .with_learner(Box::new(FrequencyLearner::default()));
        engine.set_auto_word_mode(AutoWordMode::ExplicitOnly);
        engine.with_user_words_yaml(&self.0);
        let mut router = Router::new(engine, RouterConfig::default());
        let session = SessionId(1);
        router.handle(ClientMessage::OpenSession {
            session,
            app: None,
            protocol: PROTOCOL_VERSION,
        });
        router.handle(ClientMessage::Privacy { session, private });
        router
    }

    fn yaml(&self) -> PathBuf {
        self.0.join("user_words.dict.yaml")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn shift() -> KeyModifiers {
    KeyModifiers {
        shift: true,
        ..KeyModifiers::default()
    }
}

#[test]
fn shift_space_receives_a_receipt_and_learner_retrieves_the_word_after_restart() {
    let fixture = Fixture::new();
    let mut router = fixture.router(false);
    let plain = KeyModifiers::default();
    compose(&mut router, "nihao", plain);
    // 选「泥」作为暂存的第一字，最后再选「好」组合成词；不依赖模型是否生成「泥好」。
    let lead = (0..router.candidate_count())
        .find(|i| router.layout_candidate(*i).is_some_and(|c| c.text == "泥"))
        .unwrap();
    router.highlight = lead;
    let (_, rejected, frame) = key(&mut router, 0x20, None, shift());
    assert!(rejected.is_none());
    assert!(frame.notice.as_deref().unwrap().contains("整段末尾"));
    assert_eq!(router.engine.composition().text(), "nihao");
    assert!(!fixture.yaml().exists());
    assert_eq!(key(&mut router, 0x20, Some(' '), plain).1, None);
    let last = (0..router.candidate_count())
        .find(|i| router.layout_candidate(*i).is_some_and(|c| c.text == "好"))
        .unwrap();
    router.highlight = last;
    let (outcome, text, frame) = key(&mut router, 0x20, None, shift());
    assert_eq!(outcome, KeyOutcome::Consumed);
    assert_eq!(text.as_deref(), Some("泥好"));
    assert_eq!(frame.notice.as_deref(), Some("已造词：泥好 [ni hao]"));
    assert!(frame.is_empty(), "回执不能变成一段新的 TSF 组句");
    let saved = std::fs::read_to_string(fixture.yaml()).unwrap();
    assert_eq!(
        saved
            .lines()
            .filter(|line| line.starts_with("泥好\t"))
            .count(),
        1
    );

    drop(router);
    let mut restarted = fixture.router(false);
    compose(&mut restarted, "nihao", plain);
    assert!(restarted.engine.learner().user_words().is_some());
    assert!((0..restarted.candidate_count()).any(|idx| {
        restarted
            .layout_candidate(idx)
            .is_some_and(|c| c.text == "泥好" && c.kind == yima_core::CandidateKind::Chinese)
    }));
}

#[test]
fn private_hook_and_disabled_shortcut_do_not_commit_or_save() {
    let fixture = Fixture::new();
    let mut router = fixture.router(true);
    router.set_hook_without_inline_host();
    let plain = KeyModifiers::default();
    key(&mut router, 0xC0, Some('`'), plain);
    assert!(!router.engine.is_making_word());
    compose(&mut router, "nihao", plain);
    let before = router.current_frame().preedit;
    let (outcome, text, frame) = key(&mut router, 0x20, None, shift());
    assert_eq!(outcome, KeyOutcome::Consumed);
    assert!(text.is_none());
    assert_eq!(frame.preedit, before);
    assert!(frame.notice.as_deref().unwrap().contains("私密"));
    assert!(!fixture.yaml().exists());

    let mut router = fixture.router(false);
    router.engine.set_auto_word_mode(AutoWordMode::Off);
    compose(&mut router, "nihao", plain);
    let before = router.current_frame().preedit;
    let (_, text, frame) = key(&mut router, 0x20, None, shift());
    assert!(text.is_none());
    assert_eq!(frame.preedit, before);
    assert!(frame.notice.as_deref().unwrap().contains("关闭"));
    assert!(!fixture.yaml().exists());
}
