//! 小词库的逐键查询与清理，不依赖产品数据。
use super::{Dictionary, Engine};

#[test]
fn pinyin_query_can_find_exact_word_in_minimal_dictionary() {
    let dictionary = Dictionary::parse("你\tni\t100\n好\thao\t100\n你好\tni hao\t200\n").unwrap();
    let mut engine = Engine::new(dictionary);
    for key in "nihao".chars() {
        engine.push(key);
    }
    let query = engine.query().unwrap();
    assert_eq!(query.text, "nihao");
    assert!(
        query
            .candidates
            .items
            .iter()
            .any(|candidate| candidate.text == "你好")
    );

    engine.clear();
    assert!(matches!(engine.query(), Err(crate::ParseError::Empty)));
}

#[test]
fn prediction_only_completes_sentences_on_explicit_current_scope_and_translation_is_independent() {
    use crate::{
        NoPredictor, Prediction, PredictionPolicy, PredictionRequest, Predictor, SurroundingText,
    };
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Vec<PredictionRequest>>>);
    impl Predictor for Recorder {
        fn policy(&self) -> PredictionPolicy {
            PredictionPolicy::default()
        }
        fn submit(&mut self, request: PredictionRequest) {
            self.0.lock().unwrap().push(request);
        }
        fn poll(&mut self) -> Option<Prediction> {
            None
        }
    }

    let prediction = Recorder::default();
    let translation = Recorder::default();
    let dictionary = Dictionary::parse(
        "你	ni	100
好	hao	100
你好	ni hao	200
",
    )
    .unwrap();
    let mut engine = Engine::new(dictionary).with_predictor(Box::new(prediction.clone()));
    engine.set_translation_predictor(Some(Box::new(NoPredictor)));
    for key in "nihao".chars() {
        engine.push(key);
    }
    let unrelated = SurroundingText {
        before: "UNRELATED BEFORE".into(),
        after: "UNRELATED AFTER".into(),
    };
    assert!(
        engine
            .request_prediction(Some(unrelated.clone()), &[])
            .is_some()
    );
    assert!(
        engine
            .request_manual_prediction(Some(unrelated), &[])
            .is_some()
    );
    assert!(engine.request_translation("synthetic sample").is_none());
    {
        let sent = prediction.0.lock().unwrap();
        assert_eq!(sent.len(), 2);
        assert!(!sent[0].want_sentence);
        assert!(sent[0].before.is_empty() && sent[0].after.is_empty());
        assert!(sent[1].want_sentence);
        assert!(sent[1].before.is_empty() && sent[1].after.is_empty());
        assert_eq!(sent[1].letters, "nihao");
    }
    engine.set_predictor(Box::new(NoPredictor));
    engine.set_translation_predictor(Some(Box::new(translation.clone())));
    assert!(engine.request_translation("synthetic sample").is_some());
    assert_eq!(translation.0.lock().unwrap()[0].text, "synthetic sample");
    assert!(engine.request_translation(&"x".repeat(501)).is_none());
    engine.set_private(true);
    assert!(engine.request_translation("synthetic private").is_none());
    assert_eq!(translation.0.lock().unwrap().len(), 1);
}
