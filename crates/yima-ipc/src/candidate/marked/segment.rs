use super::kind::MarkedKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkedSegment {
    pub text: String,
    pub kind: MarkedKind,
}

impl MarkedSegment {
    pub fn new(text: impl Into<String>, kind: MarkedKind) -> Self {
        Self {
            text: text.into(),
            kind,
        }
    }
}
