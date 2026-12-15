//! 输入键冲突前的合法性和用户配置范围。
use super::GeneralConfig;

#[test]
fn guide_keys_accept_only_a_single_ascii_punctuation_character() {
    let mut config = GeneralConfig::default();
    assert_eq!(config.symbol_guide_key(), Some('/'));
    for invalid in ["", "//", "a", "／", "！"] {
        config.symbol_guide_key = invalid.to_owned();
        config.word_making_key = invalid.to_owned();
        assert_eq!(config.symbol_guide_key(), None, "{invalid:?}");
        assert_eq!(config.word_making_key(), None, "{invalid:?}");
    }
    config.symbol_guide_key = " ! ".to_owned();
    assert_eq!(config.symbol_guide_key(), Some('!'));
}

#[test]
fn opacity_is_clamped_to_safe_range() {
    let low = GeneralConfig {
        glass_opacity: 0,
        ..GeneralConfig::default()
    };
    let high = GeneralConfig {
        glass_opacity: 100,
        ..GeneralConfig::default()
    };
    assert_eq!(low.glass_opacity(), 20);
    assert_eq!(high.glass_opacity(), 95);
}
