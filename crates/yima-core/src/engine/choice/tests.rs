//! 输入条件的缓存隔离和模型概率归一化。
use super::{compose_key, log_softmax};
use yima_dictionary::SyllablePattern;

#[test]
fn cached_char_distributions_distinguish_context_and_complete_syllables() {
    let exact = [SyllablePattern::complete("ni")];
    let mut partial = exact;
    partial[0].complete = false;
    assert_ne!(compose_key("早上", &exact), compose_key("晚上", &exact));
    assert_ne!(compose_key("早上", &exact), compose_key("早上", &partial));
}

#[test]
fn large_logits_still_normalize() {
    let scores = log_softmax(&[10_000.0, 9_999.0, 9_998.0]);
    assert!(scores.windows(2).all(|pair| pair[0] > pair[1]));
    let mass: f64 = scores.iter().map(|score| score.exp()).sum();
    assert!((mass - 1.0).abs() < 1e-12);
}

struct PreferLast;

impl super::ChoiceModel for PreferLast {
    fn align(&self, _keys: &str, syllables: &[String]) -> Option<Vec<u32>> {
        (!syllables.is_empty()).then(|| vec![1])
    }

    fn letter_units(&self, _keys: &str) -> Vec<u32> {
        vec![1]
    }

    fn score(&self, _context: &str, _typed: &[u32], texts: &[&str]) -> Vec<f32> {
        (0..texts.len()).map(|i| 20.0 * i as f32).collect()
    }

    fn supports_next_marks(&self) -> bool {
        true
    }
}

fn test_engine() -> crate::Engine {
    let mut engine = crate::Engine::new(
        yima_dictionary::Dictionary::parse("你\tni\t100\n泥\tni\t10\n").unwrap(),
    );
    engine.set_choice_model(Some(std::sync::Arc::new(PreferLast)));
    engine
}

struct PreferLearnedShape;

impl crate::Learner for PreferLearnedShape {
    fn record(&mut self, _: &crate::Candidate) {}
    fn weight(&self, text: &str) -> u32 {
        if text == "乙" { 1000 } else { 0 }
    }
    fn choice_weight(&self, _: &str, text: &str) -> u32 {
        self.weight(text)
    }
}

#[test]
fn shape_only_keeps_order_without_requesting_neural_models() {
    let mut engine = test_engine().with_learner(Box::new(PreferLearnedShape));
    let table = yima_dictionary::CodeTable::parse("甲\tab\t50\n乙\tab\t10\n丙\tabc\t20\n").unwrap();
    engine.set_code_scheme(Some(crate::CodeScheme::new("test", table)));
    engine.set_phonetic(false);
    assert!(engine.uses_shape_only());
    for (key, expected) in [('a', None), ('b', Some("甲")), ('c', Some("丙"))] {
        engine.push(key);
        let query = engine.query();
        if let Some(expected) = expected {
            assert_eq!(query.unwrap().candidates.items[0].text, expected);
        }
        assert!(!engine.rescoring_pending());
        assert!(!engine.request_rescoring());
    }
    engine.set_private(true);
    assert!(!engine.request_rescoring());
}

#[test]
fn mixed_choice_only_moves_eligible_slots_and_respects_manual_selection() {
    use crate::{Candidate, CandidateKind};

    let mut engine = test_engine();
    for key in "ni".chars() {
        engine.push(key);
    }
    engine.recent_picks.note("ni", "拟");
    let candidate = |text: &str, kind| Candidate {
        text: text.to_string(),
        kind,
        syllables: vec!["ni".to_owned()],
        reading: None,
        translation: None,
        aux_code: None,
    };
    let mut candidates = [
        candidate("你", CandidateKind::Chinese),
        candidate("码", CandidateKind::Code),
        candidate("拟", CandidateKind::Chinese),
        candidate("泥", CandidateKind::Chinese),
    ];
    let request = engine.rerank_choices(&mut candidates).unwrap();
    assert_eq!(request.texts, ["你", "泥"]);
    let choice = engine.choice.as_ref().unwrap();
    *choice.scored.borrow_mut() = Some((request, vec![0.0, 100.0], 1));
    engine.rerank_choices(&mut candidates);
    assert_eq!(candidates.map(|c| c.text), ["泥", "码", "拟", "你"]);
}

#[test]
fn keystrokes_and_privacy_drop_work_from_the_previous_query() {
    let mut engine = test_engine();
    for key in "ni".chars() {
        engine.push(key);
    }
    let _ = engine.query();
    assert!(engine.rescoring_pending());
    assert!(engine.request_rescoring());
    engine.push('h');
    assert!(!engine.rescoring_pending());
    engine.clear();
    engine.set_private(true);
    for key in "ni".chars() {
        engine.push(key);
    }
    let _ = engine.query();
    assert!(!engine.rescoring_pending());
    assert!(!engine.request_rescoring());
    assert!(!engine.poll_rescoring());
}
