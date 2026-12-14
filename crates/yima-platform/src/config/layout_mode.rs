use crate::i18n::tr;
pub use yima_ipc::LayoutMode;

pub fn layout_mode_label(layout: LayoutMode) -> &'static str {
    tr(layout.label_key())
}
