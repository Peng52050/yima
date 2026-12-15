//! 通讯录保存有效姓名，按姓名合并并清理联系人详情。
use super::{Contact, ContactBook};

#[test]
fn merges_same_name_without_exposing_invalid_entries() {
    let contacts = [
        Contact {
            name: "张 三".into(),
            details: vec![" example@example.test ".into(), "".into()],
        },
        Contact {
            name: "张三".into(),
            details: vec!["example@example.test".into(), "5550100".into()],
        },
        Contact {
            name: "Alice".into(),
            details: vec!["unrelated@example.test".into()],
        },
    ];
    let book = ContactBook::build(&contacts, |_, _| false, |_| None);
    assert_eq!(book.len(), 1);
    assert!(book.mentioned_in("请联系张三"));
    assert_eq!(book.details("张三"), ["example@example.test", "5550100"]);
    assert!(book.details("Alice").is_empty());
}
