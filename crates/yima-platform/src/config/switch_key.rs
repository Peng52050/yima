use crate::i18n::tr;
pub use yima_ipc::{SwitchKey, SwitchKeys};

pub fn switch_key_label(key: SwitchKey) -> &'static str {
    match key {
        SwitchKey::Shift => tr("switch_key.shift"),
        SwitchKey::Control => tr("switch_key.control"),
        SwitchKey::CtrlAltSpace => "Ctrl + Alt + Space",
    }
}

pub fn switch_keys_describe(keys: SwitchKeys) -> String {
    let labels: Vec<&str> = keys.keys().map(switch_key_label).collect();
    if labels.is_empty() {
        tr("switch_key.none").to_owned()
    } else {
        labels.join(tr("switch_key.separator"))
    }
}
