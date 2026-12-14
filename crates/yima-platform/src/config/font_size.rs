pub use yima_ipc::FontSize;

/// 整数写成整数（`16` 而不是 `16.0`），配置文件里好读；没填写 0。
pub fn font_size_to_toml(size: FontSize) -> toml_edit::Value {
    let size = size.get().map_or(0.0, f64::from);
    if size.fract() == 0.0 && size < i64::MAX as f64 {
        (size as i64).into()
    } else {
        size.into()
    }
}
