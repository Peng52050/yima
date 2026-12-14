//! Engine 装配错误。
use yima_dictionary::DictionaryError;
use yima_lm::LmError;
use yima_translate::GlossaryError;

/// 装配 Engine 时的错误。
#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("load dictionary: {0}")]
    Dictionary(#[from] DictionaryError),

    #[error("load glossary: {0}")]
    Glossary(#[from] GlossaryError),

    #[error("load language model: {0}")]
    LanguageModel(#[from] LmError),
}
