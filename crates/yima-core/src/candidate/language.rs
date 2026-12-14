use crate::i18n::tr;
pub use yima_ipc::LEARNING_LANGUAGE_OFF;

/// 设置里列的学习语言：配置写法与界面名（随界面语言），按这个顺序列出；最后一项是不显示译文。
pub fn learning_languages() -> [(&'static str, &'static str); 6] {
    [
        ("en", tr("languages.en")),
        ("ja", tr("languages.ja")),
        ("es", tr("languages.es")),
        ("vi", tr("languages.vi")),
        ("de", tr("languages.de")),
        (LEARNING_LANGUAGE_OFF, tr("languages.off")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Language;

    #[test]
    fn parses_language_codes_case_insensitively() {
        assert_eq!("es".parse::<Language>().unwrap(), Language::Spanish);
        assert_eq!("ES".parse::<Language>().unwrap(), Language::Spanish);
        assert_eq!(" es-ES ".parse::<Language>().unwrap(), Language::Spanish);
        assert_eq!("Spanish".parse::<Language>().unwrap(), Language::Spanish);
        assert_eq!("vi-VN".parse::<Language>().unwrap(), Language::Vietnamese);
        assert_eq!(
            "Vietnamese".parse::<Language>().unwrap(),
            Language::Vietnamese
        );
        assert_eq!("zh-cn".parse::<Language>().unwrap(), Language::Chinese);
        assert_eq!("de".parse::<Language>().unwrap(), Language::German);
        assert_eq!("DE".parse::<Language>().unwrap(), Language::German);
        assert_eq!(" de ".parse::<Language>().unwrap(), Language::German);
        assert_eq!("German".parse::<Language>().unwrap(), Language::German);
    }

    #[test]
    fn rejects_unknown_codes() {
        let error = "fr".parse::<Language>().unwrap_err();
        assert_eq!(error.0, "fr");
    }

    #[test]
    fn codes_are_iso_639_1() {
        assert_eq!(Language::Spanish.code(), "es");
        assert_eq!(Language::Japanese.code(), "ja");
        assert_eq!(Language::Vietnamese.code(), "vi");
        assert_eq!(Language::German.code(), "de");
    }

    #[test]
    fn learning_languages_parse_except_off() {
        let languages = learning_languages();
        let (off, rest) = languages.split_last().unwrap();
        assert_eq!(off.0, LEARNING_LANGUAGE_OFF);
        for (code, _) in rest {
            assert_eq!(code.parse::<Language>().unwrap().code(), *code);
        }
    }
}
