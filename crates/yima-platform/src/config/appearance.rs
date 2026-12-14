use crate::i18n::tr;
pub use yima_ipc::Appearance;

pub fn appearance_label(appearance: Appearance) -> &'static str {
    tr(appearance.label_key())
}
