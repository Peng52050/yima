//! 内置双拼方案的标识和常见音节可往返。
use super::{Scheme, parser};

#[test]
fn each_builtin_scheme_roundtrips_identifier_and_syllables() {
    for scheme in Scheme::ALL {
        assert_eq!(scheme.to_string().parse::<Scheme>().unwrap(), scheme);
        for syllable in ["ni", "hao", "zhong"] {
            let [first, second] = scheme.encode(syllable).unwrap();
            assert_eq!(
                scheme.syllable(first, second).as_deref(),
                Some(syllable),
                "{scheme}"
            );
        }
    }
    assert!("not-a-scheme".parse::<Scheme>().is_err());
}

#[test]
fn decoded_pairs_never_invent_non_pinyin_syllables() {
    for scheme in Scheme::ALL {
        for first in 'a'..='z' {
            for second in ('a'..='z').chain([';']) {
                if let Some(syllable) = scheme.syllable(first, second) {
                    assert!(parser::is_syllable(&syllable), "{scheme}: {syllable}");
                }
            }
        }
    }
}
