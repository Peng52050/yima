//! 生词本词条按语种隔离与汇总的可见行为。

use jiff::civil::Date;
use yima_core::Language;

use super::VocabularyBook;

#[test]
fn same_spelling_keeps_its_own_counts_and_known_state_per_language() {
    let mut book = VocabularyBook::default();
    let first: Date = "2026-12-04".parse().unwrap();
    let last: Date = "2026-12-06".parse().unwrap();
    book.record_exposure_on(Language::English, "chat", first);
    book.record_commit_on(Language::English, "chat", true, last);
    book.record_exposure_on(Language::German, "chat", last);
    assert!(book.set_known(Language::English, "chat", true));
    let entry = book.get(Language::English, "chat").unwrap();
    assert_eq!((entry.seen, entry.committed, entry.used), (1, 1, 1));
    assert_eq!((entry.first, entry.last), (first, last));
    assert_eq!(book.summary_on(Language::English, last).familiar, 1);
    assert_eq!(book.summary_on(Language::German, last).familiar, 0);
    assert!(book.remove(Language::English, "chat"));
    assert!(book.get(Language::English, "chat").is_none());
    assert!(book.get(Language::German, "chat").is_some());
}
