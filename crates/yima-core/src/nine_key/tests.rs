//! 两种并键布局都保留正确的拼音读法。
use super::{Keypad, complete_syllables, segment};

#[test]
fn layout_codes_recover_original_complete_syllables() {
    for keypad in [Keypad::Nine, Keypad::Fourteen] {
        for syllable in ["ni", "hao", "zhong"] {
            assert!(
                complete_syllables(&keypad.codes(syllable), keypad)
                    .iter()
                    .any(|value| value == syllable)
            );
        }
    }
}

#[test]
fn segment_keeps_trailing_non_keys_out_of_composition() {
    let (shapes, remaining) = segment("64426#", Keypad::Nine);
    assert!(!shapes.is_empty());
    assert_eq!(remaining, "#");
}
