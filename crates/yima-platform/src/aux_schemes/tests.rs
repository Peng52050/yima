//! 扫描时用用户同名方案覆盖随包方案。
use super::{DIR, list};
use std::fs;

use crate::test_support::Scratch;

#[test]
fn user_auxiliary_table_takes_precedence_over_bundled_one() {
    let dirs = Scratch::new("aux-schemes");
    let user = dirs.0.join("user");
    let bundled = dirs.0.join("bundled");
    let user_scheme = user.join(DIR).join("demo-aux");
    for (path, name) in [(&user_scheme, "用户"), (&bundled.join("demo-aux"), "随包")] {
        fs::create_dir_all(path).unwrap();
        fs::write(
            path.join("scheme.toml"),
            format!("type = \"aux\"\nname = \"{name}\"\n"),
        )
        .unwrap();
        fs::write(path.join("table.tsv"), "你\tab\n").unwrap();
    }
    let entries = list(Some(&user), Some(&bundled));
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].label, "用户");
    assert_eq!(entries[0].table, user_scheme.join("table.tsv"));
    assert!(!entries[0].bundled);
}
