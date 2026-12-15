//! 整句路径可从小词库找出，不重复返回同文候选。
use super::{NoModel, Personal, SearchInput, SpanCache, SyllablePattern, convert_paths};
use yima_dictionary::Dictionary;

#[test]
fn returns_unique_scored_paths_and_can_reuse_span_cache() {
    let dictionary =
        Dictionary::parse("你\tni\t100\n好\thao\t100\n你好\tni hao\t200\n拟\tni\t10\n").unwrap();
    let dictionaries = [&dictionary];
    let input = SearchInput::new(&dictionaries, &NoModel, Personal::NONE, |_| 0, |_, _| 0.0);
    let positions = vec![
        vec![SyllablePattern::complete("ni")],
        vec![SyllablePattern::complete("hao")],
    ];
    let mut cache = SpanCache::default();
    let paths = convert_paths(&input, &positions, true, 4, &mut cache);
    assert_eq!(paths[0].text, "你好");
    assert_eq!(paths.iter().filter(|path| path.text == "你好").count(), 1);
    assert!(paths.windows(2).all(|pair| pair[0].score >= pair[1].score));
    assert_eq!(
        convert_paths(&input, &positions, true, 1, &mut cache)[0].text,
        "你好"
    );
}
