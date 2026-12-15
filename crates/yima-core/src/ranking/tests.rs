//! 选择次数加分及拆词路径的加分约束。
use super::{WEIGHT_CAP, path_weight_bonus, weight_bonus};

#[test]
fn learning_bonus_increases_but_caps() {
    assert_eq!(weight_bonus(0), 0.0);
    assert!(weight_bonus(2) > weight_bonus(1));
    assert_eq!(weight_bonus(u32::MAX), weight_bonus(WEIGHT_CAP));
}

#[test]
fn splitting_a_word_does_not_multiply_the_learning_bonus() {
    let count = 10;
    assert!(path_weight_bonus(count, 2) >= path_weight_bonus(count, 1));
    assert!(path_weight_bonus(count, 2) <= 2.0 * path_weight_bonus(count, 1));
}
