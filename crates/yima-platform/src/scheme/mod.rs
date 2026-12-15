//! 形码与双拼方案共用的部分：`scheme.toml` 的元信息，与壳手里「现在装着哪套方案」。

mod meta;
mod prepared;
mod slot;

pub use meta::SchemeMeta;
pub use prepared::PreparedScheme;
pub use slot::SchemeSlot;

/// 快捷轮切的结果。失败时旧方案与当前输入保持不变。
pub fn scheme_switch_notice(label: Option<&str>) -> String {
    match label {
        Some(label) => crate::i18n::tr_args("scheme.switch_committed", &[("label", &label)]),
        None => crate::i18n::tr("scheme.switch_not_committed").to_owned(),
    }
}
