//! 用户双拼可以从内置方案继承，错误的底子不会进入列表。
use super::from_dir;
use std::fs;

use crate::test_support::Scratch;

#[test]
fn a_custom_scheme_can_inherit_builtin_key_layout() {
    let dirs = Scratch::new("shuangpin-schemes");
    let scheme = dirs.0.join("custom-double");
    fs::create_dir(&scheme).unwrap();
    let descriptor = scheme.join("scheme.toml");
    fs::write(
        &descriptor,
        "type = \"shuangpin\"\nbase = \"xiaohe\"\nname = \"  示例  \"\n",
    )
    .unwrap();
    let entry = from_dir(&scheme).unwrap();
    assert_eq!(entry.id, "custom-double");
    assert_eq!(entry.label, "示例");
    fs::write(
        descriptor,
        "type = \"shuangpin\"\nbase = \"unknown-base\"\n",
    )
    .unwrap();
    assert!(from_dir(&scheme).is_none());
}
