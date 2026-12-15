//! 新安装初始化目录，用户数据与本机缓存保持分离。
use super::UserDirs;
use std::fs;

use crate::test_support::Scratch;

#[test]
fn prepare_is_idempotent_and_keeps_existing_user_files() {
    let dirs = Scratch::new("user-dirs");
    let root = dirs.0.join("roaming");
    let local = dirs.0.join("local");
    let user = UserDirs::new(root.clone(), local.clone());
    user.prepare();
    assert_eq!(user.learning(), root.join("learning"));
    assert_eq!(user.downloads(), local.join("downloads"));
    assert!(user.learning().is_dir());
    assert_eq!(fs::read_to_string(user.restore_list()).unwrap(), "");
    fs::write(user.restore_list(), "example-dictionary\n").unwrap();
    fs::write(user.learning().join("manual.txt"), "keep").unwrap();
    user.prepare();
    assert_eq!(
        fs::read_to_string(user.restore_list()).unwrap(),
        "example-dictionary\n"
    );
    assert_eq!(
        fs::read_to_string(user.learning().join("manual.txt")).unwrap(),
        "keep"
    );
}
