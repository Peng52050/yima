use crate::i18n::tr;
pub use yima_ipc::PreeditMode;

pub fn preedit_mode_label(mode: PreeditMode) -> &'static str {
    tr(mode.label_key())
}
