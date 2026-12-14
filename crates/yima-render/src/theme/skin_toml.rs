//! 水杉输入法（`metasequoiaime/msime-windows`）外部皮肤 `skin.toml` 兼容加载器。
//!
//! 允许用户直接把水杉皮肤目录放进 `user/themes/<id>/`（含 `skin.toml`），无需手工转换成 `theme.json`。
//! 支持字段：
//! - `[meta]` / `[skin]`：`name`、`author`、`license`
//! - `[candidate_window]`：`corner_radius_dip`（0–32）、`min_width_dip`、`[candidate_window.background]`（`image`、`opacity`）
//! - `[candidate.light]` / `[candidate.dark]`：`accent`、`selected`、`hover`、`surface`、`border`、`text`、`number`、`translation`、`faint`

use std::path::Path;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::ThemeError;

/// 水杉外部皮肤文件名。
pub const SKIN_FILE: &str = "skin.toml";

#[derive(Debug, Default, Deserialize)]
struct SkinToml {
    id: Option<String>,
    name: Option<String>,
    author: Option<String>,
    #[serde(default)]
    meta: SkinMeta,
    #[serde(default)]
    skin: SkinMeta,
    #[serde(default)]
    license: Option<toml::Value>,
    #[serde(default)]
    candidate_window: CandidateWindow,
    #[serde(default)]
    candidate: CandidateColors,
    #[serde(default)]
    toolbar: ToolbarConfig,
}

#[derive(Debug, Default, Deserialize)]
struct ToolbarConfig {
    corner_radius_dip: Option<f32>,
}

#[derive(Debug, Default, Deserialize)]
struct SkinMeta {
    name: Option<String>,
    author: Option<String>,
    license: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct CandidateWindow {
    corner_radius_dip: Option<f32>,
    min_width_dip: Option<f32>,
    #[serde(default)]
    background: Option<WindowBackground>,
}

#[derive(Debug, Default, Deserialize)]
struct WindowBackground {
    image: Option<String>,
    opacity: Option<f32>,
}

#[derive(Debug, Default, Deserialize)]
struct CandidateColors {
    #[serde(default)]
    light: Palette,
    #[serde(default)]
    dark: Palette,
}

#[derive(Debug, Default, Deserialize)]
struct Palette {
    accent: Option<String>,
    selected: Option<String>,
    hover: Option<String>,
    surface: Option<String>,
    border: Option<String>,
    text: Option<String>,
    number: Option<String>,
    translation: Option<String>,
    faint: Option<String>,
}

/// 读取 `dir/skin.toml` 并翻译成以 `shuishan-glass` 为基座的 JSON `Value`。
pub(crate) fn read_dir(dir: &Path, id: &str) -> Result<Value, ThemeError> {
    let path = dir.join(SKIN_FILE);
    let raw = std::fs::read_to_string(&path)?;
    parse_to_value(&raw, id)
}

pub(crate) fn parse_to_value(raw: &str, id: &str) -> Result<Value, ThemeError> {
    let parsed: SkinToml = toml::from_str(raw).map_err(|err| ThemeError::Invalid {
        file: SKIN_FILE.to_owned(),
        path: "skin.toml".to_owned(),
        message: err.to_string(),
    })?;

    let resolved_id = parsed
        .id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| id.to_owned());
    let name = parsed
        .name
        .or(parsed.meta.name)
        .or(parsed.skin.name)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| resolved_id.clone());
    let author = parsed
        .author
        .or(parsed.meta.author)
        .or(parsed.skin.author)
        .unwrap_or_else(|| "community skin".to_owned());
    let license = parsed
        .license
        .as_ref()
        .and_then(|v| {
            v.as_str()
                .map(str::to_owned)
                .or_else(|| v.get("code").and_then(|c| c.as_str()).map(str::to_owned))
        })
        .or(parsed.meta.license)
        .or(parsed.skin.license)
        .unwrap_or_else(|| "MIT".to_owned());

    let mut vars = Map::new();
    let light = &parsed.candidate.light;
    let dark = &parsed.candidate.dark;

    insert_pair(&mut vars, "text", light.text.as_deref(), dark.text.as_deref());
    insert_pair(
        &mut vars,
        "gloss",
        light.translation.as_deref(),
        dark.translation.as_deref(),
    );
    insert_pair(
        &mut vars,
        "faint",
        light.faint.as_deref().or(light.number.as_deref()),
        dark.faint.as_deref().or(dark.number.as_deref()),
    );
    insert_pair(
        &mut vars,
        "surface",
        light.surface.as_deref(),
        dark.surface.as_deref(),
    );
    insert_pair(
        &mut vars,
        "accent",
        light
            .selected
            .as_deref()
            .or(light.accent.as_deref())
            .or(light.hover.as_deref()),
        dark.selected
            .as_deref()
            .or(dark.accent.as_deref())
            .or(dark.hover.as_deref()),
    );
    insert_pair(
        &mut vars,
        "border",
        light.border.as_deref(),
        dark.border.as_deref(),
    );

    let mut root = Map::new();
    root.insert("schema".into(), json!(1));
    root.insert("extends".into(), json!("shuishan-glass"));
    root.insert(
        "meta".into(),
        json!({
            "id": resolved_id,
            "name": name,
            "author": author,
            "license": license,
        }),
    );
    if !vars.is_empty() {
        root.insert("variables".into(), Value::Object(vars));
    }

    // 映射候选窗圆角 / 最小宽度 / 背景图
    let radius = parsed
        .candidate_window
        .corner_radius_dip
        .filter(|r| r.is_finite())
        .map(|r| r.clamp(0.0, 32.0));
    let min_width = parsed
        .candidate_window
        .min_width_dip
        .filter(|w| w.is_finite())
        .map(|w| w.clamp(120.0, 640.0));
    let mut win_box = Map::new();
    if let Some(r) = radius {
        win_box.insert("radius".into(), json!(r));
    }
    if let Some(w) = min_width {
        win_box.insert("min_width".into(), json!(w));
    }
    if light.border.is_some() || dark.border.is_some() {
        win_box.insert(
            "border".into(),
            json!({ "color": "$border", "width": 1.0 }),
        );
    }
    if let Some(bg) = parsed.candidate_window.background
        && let Some(image) = bg.image
    {
        let mut fill = Map::new();
        fill.insert("image".into(), json!(image));
        if let Some(op) = bg.opacity.filter(|v| v.is_finite()) {
            fill.insert("opacity".into(), json!(op.clamp(0.05, 1.0)));
        }
        win_box.insert("background".into(), Value::Object(fill));
    }
    if !win_box.is_empty() {
        root.insert(
            "window".into(),
            json!({ "box": Value::Object(win_box) }),
        );
    }
    if let Some(tr) = parsed.toolbar.corner_radius_dip.filter(|v| v.is_finite()) {
        root.insert("status".into(), json!({ "radius": tr.clamp(0.0, 32.0) }));
    }

    Ok(Value::Object(root))
}

fn insert_pair(vars: &mut Map<String, Value>, key: &str, light: Option<&str>, dark: Option<&str>) {
    match (light, dark) {
        (Some(l), Some(d)) => {
            vars.insert(key.into(), json!({ "light": l, "dark": d }));
        }
        (Some(l), None) => {
            vars.insert(key.into(), json!({ "light": l, "dark": l }));
        }
        (None, Some(d)) => {
            vars.insert(key.into(), json!({ "light": d, "dark": d }));
        }
        (None, None) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Theme;

    #[test]
    fn parses_msime_skin_toml_and_builds_theme() {
        let toml = r##"
[meta]
name = "水杉冰蓝"
author = "msime"

[candidate_window]
min_width_dip = 180
corner_radius_dip = 14

[candidate.light]
surface = "#f8fafcee"
text = "#0f172a"
accent = "#2563eb"
selected = "#dbeafe"
border = "#cbd5e1"
number = "#64748b"
translation = "#475569"

[candidate.dark]
surface = "#1e293bee"
text = "#f8fafc"
accent = "#38bdf8"
selected = "#1e3a8a"
border = "#334155"
"##;
        let value = parse_to_value(toml, "msime-ice").unwrap();
        let theme = Theme::from_value(value, &[SKIN_FILE], false).unwrap();
        assert_eq!(theme.id(), "msime-ice");
        assert_eq!(theme.name(), "水杉冰蓝");
        let dark = theme.with_dark(true);
        assert_eq!(dark.id(), "msime-ice");
    }
}
