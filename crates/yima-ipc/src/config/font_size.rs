use serde::{Deserialize, Serialize};

/// 设置里的字号（点）：0 或不是正数为「用主题的」。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FontSize(pub f32);

impl FontSize {
    pub fn get(self) -> Option<f32> {
        (self.0.is_finite() && self.0 > 0.0).then_some(self.0)
    }

    pub fn from_input(size: Option<f64>) -> Self {
        Self(size.map_or(0.0, |size| size as f32))
    }

    pub fn edited(self, input: Option<f64>, theme: Option<f32>) -> Option<Self> {
        let next = Self::from_input(input);
        let untouched = self.get().is_none() && next.get().is_some() && next.get() == theme;
        (next != self && !untouched).then_some(next)
    }
}

impl PartialEq for FontSize {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for FontSize {}
