//! 个人词转移计数从记录到存盘、撤销及衰减。
use super::{Context, UserNgram};

#[test]
fn records_persists_and_undoes_the_exact_trigram() {
    let context = Context::after_two("他们", "正在");
    let mut ngram = UserNgram::default();
    ngram.record_times(context, "整理", 4);
    ngram.record(Context::after_two("我们", "正在"), "整理");

    let mut reloaded = UserNgram::parse(&ngram.to_tsv()).unwrap();
    assert_eq!(reloaded.pair(Some("正在"), "整理"), 5);
    assert_eq!(reloaded.triple(Some("他们"), "正在", "整理"), 4);
    reloaded.unrecord(context, "整理", 4);
    assert_eq!(reloaded.triple(Some("他们"), "正在", "整理"), 0);
    assert_eq!(reloaded.triple(Some("我们"), "正在", "整理"), 1);
    assert_eq!(reloaded.count("整理"), 1);
}

#[test]
fn one_half_life_updates_counts_and_transition_indexes() {
    let context = Context::after_two("他们", "正在");
    let mut ngram = UserNgram::default();
    ngram.record_times(context, "整理", 8);
    ngram.apply_time_decay(30, 30.0);
    assert_eq!(ngram.count("整理"), 4);
    assert_eq!(ngram.triple(Some("他们"), "正在", "整理"), 4);
    assert_eq!(ngram.successors("正在"), [("整理", 4)]);
}
