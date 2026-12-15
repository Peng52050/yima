//! 重打分按上文隔离，无评分器时不生成候选。
use super::{Engine, NeuralCache};
use yima_dictionary::Dictionary;

#[test]
fn changing_context_clears_old_scores_and_pending_texts() {
    let mut cache = NeuralCache::default();
    cache.ensure_condition("旧上文", "nihao");
    cache.insert("你好", -1.0);
    cache.want("你好");
    cache.want("你号");
    cache.want("你号");
    assert_eq!(cache.take_wanted(), ["你号"]);
    cache.want("你号");
    cache.ensure_condition("新上文", "nihao");
    assert!(!cache.has_wanted());
    assert_eq!(cache.get("你好"), None);
}

#[test]
fn no_scorer_produces_no_generated_sentences() {
    let engine = Engine::new(Dictionary::parse("").unwrap());
    assert!(!engine.has_sentence_scorer());
    assert!(engine.generated_sentences("nihao").is_empty());
}
