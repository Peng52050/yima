#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuriganaSegment {
    pub text: String,
    pub reading: Option<String>,
}
