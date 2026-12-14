/// 壳从应用读到的光标附近文本。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SurroundingText {
    pub before: String,
    pub after: String,
}
