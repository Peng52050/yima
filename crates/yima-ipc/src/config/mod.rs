mod appearance;
mod font_size;
mod key_combo;
mod layout_mode;
mod modifiers;
mod preedit_mode;
mod switch_key;
mod third_input_method;

pub use appearance::Appearance;
pub use font_size::FontSize;
pub use key_combo::KeyCombo;
pub use layout_mode::LayoutMode;
pub use modifiers::Modifiers;
pub use preedit_mode::PreeditMode;
pub use switch_key::{SwitchKey, SwitchKeys};
pub use third_input_method::ThirdInputMethod;

/// 每页最多几个候选：数字键 1–9 之外，`0` 代表第 10 个。
pub const MAX_PAGE_SIZE: usize = 10;

/// 当前页第 `position` 格（从 0 数）的角标：与数字键一致，第 10 格写 `0`。
pub fn slot_label(position: usize) -> String {
    if position + 1 == MAX_PAGE_SIZE {
        "0".to_owned()
    } else {
        (position + 1).to_string()
    }
}
