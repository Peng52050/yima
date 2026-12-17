//! 「云服务」页：云联想（开关、云端词格数、整句补全、生词本整句翻译），服务（接口地址、模型、密钥、测试连接）。

use bamboo_slip::taffy::NodeId;
use bamboo_slip::{Button, RenderError, SettingRow, Stepper, TextField, Ui, group, section_title};
use yima_platform::{DownloadConfig, DownloadMirror, DownloadProxy};

use crate::i18n::{tr, tr_args};
use crate::message::{FieldId, Message};
use crate::page_id::PageId;
use crate::support::Feature;
use crate::view::Page;
use crate::view::parts::actions::with_notice;
use crate::view::parts::controls::{pick, toggle_info};

/// 云端词最多补几格。
const MAX_SLOTS: usize = 4;

/// 输入框的宽度（点）。
const FIELD_WIDTH: f32 = 260.0;

pub fn cloud(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let predict = &page.settings.config.predict;
    let off = !predict.enabled;
    let mut out = Vec::new();

    let slots = predict.slots.min(MAX_SLOTS);
    let label = if slots == 0 {
        tr("cloud.slots_none").to_owned()
    } else {
        tr_args("cloud.slots", &[("n", &slots)])
    };
    let stepper = Stepper::new(&label)
        .limits(slots > 0, slots < MAX_SLOTS)
        .disabled(off)
        .build(
            ui,
            theme,
            "slots",
            Message::set("predict", "slots", slots.saturating_sub(1) as i64),
            Message::set("predict", "slots", (slots + 1) as i64),
        )?;
    let mut rows = vec![toggle_info(
        ui,
        page,
        tr("cloud.enabled"),
        Some(tr("cloud.enabled_info")),
        ("predict", "enabled"),
        predict.enabled,
        false,
    )?];
    if Feature::CloudRequestControls.here() {
        rows.extend([
            toggle_info(
                ui,
                page,
                tr("cloud.auto"),
                Some(tr("cloud.auto_info")),
                ("predict", "automatic"),
                predict.automatic,
                off,
            )?,
            timing(
                ui,
                page,
                "debounce_ms",
                predict.debounce_ms,
                off || !predict.automatic,
            )?,
            timing(ui, page, "min_interval_ms", predict.min_interval_ms, off)?,
        ]);
    }
    rows.extend([
        SettingRow::new(tr("cloud.cloud_words"))
            .info(if Feature::CloudRequestControls.here() {
                tr("cloud.cloud_words_info")
            } else {
                tr("cloud.cloud_words_info_slots")
            })
            .control(stepper)
            .build(ui, theme)?,
        toggle_info(
            ui,
            page,
            tr("cloud.sentence"),
            Some(tr("cloud.sentence_info")),
            ("predict", "sentence"),
            predict.sentence,
            off,
        )?,
    ]);
    rows.push(toggle_info(
        ui,
        page,
        tr("cloud.translation_enabled"),
        Some(tr("cloud.translation_enabled_info")),
        ("predict", "translation_enabled"),
        predict.translation_enabled,
        false,
    )?);
    rows.push(toggle_info(
        ui,
        page,
        tr("cloud.local_service_enabled"),
        Some(tr("cloud.local_service_enabled_info")),
        ("predict", "local_service_enabled"),
        predict.local_service_enabled,
        false,
    )?);
    if Feature::VocabularyTranslation.here() {
        rows.push(toggle_info(
            ui,
            page,
            tr("cloud.vocabulary_translation"),
            Some(tr("cloud.vocabulary_translation_info")),
            ("predict", "vocabulary_translation"),
            predict.vocabulary_translation,
            !predict.translation_enabled,
        )?);
    }
    out.push(section_title(ui, theme, tr("cloud.section_prediction"))?);
    out.push(group(ui, theme, &rows)?);

    let key_set = predict.resolve_api_key().is_some();
    let mut preset_buttons = Vec::new();
    for preset in yima_predict::LOCAL_LLM_PRESETS {
        preset_buttons.push(Button::new(preset.label).build(
            ui,
            theme,
            ("llm-preset", preset.label),
            Message::ApplyLlmPreset(preset.base_url, preset.model),
        )?);
    }
    let preset_group = ui.scene().node(
        bamboo_slip::taffy::Style {
            flex_direction: bamboo_slip::taffy::FlexDirection::Row,
            flex_wrap: bamboo_slip::taffy::FlexWrap::Wrap,
            gap: page.gap(8.0),
            ..bamboo_slip::taffy::Style::default()
        },
        bamboo_slip::Visual::Group,
        &preset_buttons,
    )?;
    let rows = vec![
        SettingRow::new(tr("cloud.local_preset"))
            .info(tr("ollama_runtime.preset_help"))
            .control(preset_group)
            .build(ui, theme)?,
        SettingRow::new(tr("cloud.local_models_row"))
            .info(tr("cloud.local_models_row_info"))
            .control(Button::new(tr("cloud.open_model_page")).build(
                ui,
                theme,
                "cloud-open-model-page",
                Message::Page(PageId::Model),
            )?)
            .build(ui, theme)?,
        field(
            ui,
            page,
            FieldId::BaseUrl,
            tr("cloud.base_url"),
            None,
            "https://api.deepseek.com",
        )?,
        field(
            ui,
            page,
            FieldId::Model,
            tr("cloud.model"),
            None,
            "deepseek-v4-flash",
        )?,
        field(
            ui,
            page,
            FieldId::ApiKey,
            tr("cloud.api_key"),
            Some(tr("cloud.api_key_info")),
            if key_set {
                tr("cloud.api_key_set")
            } else {
                tr("cloud.api_key_unset")
            },
        )?,
        {
            let running = page.settings.cloud_test.running();
            let (label, message) = if running {
                (tr("cloud_test.cancel"), Message::CancelCloudTest)
            } else {
                (tr("cloud.test"), Message::TestCloud)
            };
            let button = Button::new(label).build(ui, theme, "test-cloud", message)?;
            with_notice(
                ui,
                page,
                SettingRow::new(tr("cloud.connection")).control(button),
                "cloud",
            )?
        },
    ];
    out.push(section_title(ui, theme, tr("cloud.section_service"))?);
    out.push(group(ui, theme, &rows)?);

    out.push(section_title(ui, theme, tr("cloud.section_download"))?);
    out.push(download_source_card(ui, page)?);
    Ok(out)
}

fn mirror_label(mirror: DownloadMirror) -> &'static str {
    match mirror {
        DownloadMirror::Auto => tr("cloud.mirror_auto"),
        DownloadMirror::Modelscope => "ModelScope",
        DownloadMirror::Gitee => "Gitee",
        DownloadMirror::Github => "GitHub",
        DownloadMirror::Custom => tr("cloud.mirror_custom"),
    }
}

fn download_source_summary(config: &DownloadConfig) -> String {
    let proxy = match config.proxy_mode() {
        DownloadProxy::System => tr("cloud.proxy_system"),
        DownloadProxy::None => tr("cloud.proxy_none"),
        DownloadProxy::Url(url) => url,
    };
    let resume = if config.resume_enabled {
        tr("cloud.resume_on")
    } else {
        tr("cloud.resume_off")
    };
    tr_args(
        "cloud.source_summary",
        &[
            ("mirror", &mirror_label(config.mirror)),
            ("proxy", &proxy),
            ("resume", &resume),
        ],
    )
}

fn download_source_card(ui: &mut Ui<Message>, page: &Page) -> Result<NodeId, RenderError> {
    let theme = &page.theme;
    let dl = &page.settings.config.download;
    let open = page.expand_all || page.settings.download_source_open;
    let toggle_btn = Button::new(if open {
        tr("cloud.collapse")
    } else {
        tr("cloud.expand")
    })
    .build(
        ui,
        theme,
        "toggle-download-source",
        Message::ToggleDownloadSource,
    )?;
    let summary = download_source_summary(dl);
    let source_header = SettingRow::new(tr("cloud.source_proxy"))
        .info(&summary)
        .control(toggle_btn)
        .build(ui, theme)?;
    let mut rows = vec![source_header];
    if open {
        let region_key = ui.key("download-source");
        let extra = ui.region(region_key, |ui| -> Result<Vec<NodeId>, RenderError> {
            let mirror_labels: Vec<&str> = DownloadMirror::ALL
                .iter()
                .copied()
                .map(mirror_label)
                .collect();
            let mirror_idx = DownloadMirror::ALL
                .iter()
                .position(|m| *m == dl.mirror)
                .unwrap_or(0);
            let mirror_pick = pick(
                ui,
                page,
                "download-mirror",
                (&mirror_labels, mirror_idx),
                false,
                |index| Message::set("download", "mirror", DownloadMirror::ALL[index].key()),
            )?;
            Ok(vec![
                SettingRow::new(tr("cloud.download_mirror"))
                    .info(tr("cloud.download_mirror_info"))
                    .control(mirror_pick)
                    .build(ui, theme)?,
                field_with_clear(
                    ui,
                    page,
                    FieldId::DownloadCustomMirror,
                    tr("cloud.custom_mirror_url"),
                    Some(tr("cloud.custom_mirror_url_info")),
                    "https://mirror.example.com/yima",
                    crate::message::ClearTarget::DownloadMirror,
                )?,
                field_with_clear(
                    ui,
                    page,
                    FieldId::DownloadProxy,
                    tr("cloud.download_proxy"),
                    Some(tr("cloud.download_proxy_info")),
                    "system",
                    crate::message::ClearTarget::DownloadProxy,
                )?,
                toggle_info(
                    ui,
                    page,
                    tr("cloud.resume_enabled"),
                    Some(tr("cloud.resume_enabled_info")),
                    ("download", "resume_enabled"),
                    dl.resume_enabled,
                    false,
                )?,
                toggle_info(
                    ui,
                    page,
                    tr("download.signed_models_only"),
                    Some(tr("download.signed_models_info")),
                    ("download", "require_signed_models"),
                    dl.require_signed_models,
                    false,
                )?,
            ])
        })?;
        rows.extend(extra);
    }
    group(ui, theme, &rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_source_summary_formats_mirror_proxy_and_resume() {
        let mut cfg = DownloadConfig::default();
        assert_eq!(
            download_source_summary(&cfg),
            "当前：自动选源 · 系统代理 · 断点续传开"
        );
        cfg.mirror = DownloadMirror::Modelscope;
        cfg.proxy = "none".to_owned();
        cfg.resume_enabled = false;
        assert_eq!(
            download_source_summary(&cfg),
            "当前：ModelScope · 直连（禁用代理） · 断点续传关"
        );
    }
}

/// 请求节奏用步进控件，沿用 Windows 旧设置的范围；显示已保存的值，不在建页时改写配置。
fn timing(
    ui: &mut Ui<Message>,
    page: &Page,
    key: &'static str,
    value: u64,
    disabled: bool,
) -> Result<NodeId, RenderError> {
    let (title, info, minimum, maximum, step) = match key {
        "debounce_ms" => (
            tr("cloud.debounce"),
            tr("cloud.debounce_info"),
            100,
            10000,
            100,
        ),
        "min_interval_ms" => (
            tr("cloud.min_interval"),
            tr("cloud.min_interval_info"),
            1000,
            60000,
            1000,
        ),
        _ => unreachable!("unknown prediction timing"),
    };
    let label = tr_args("cloud.milliseconds", &[("n", &value)]);
    let control = Stepper::new(&label)
        .limits(value > minimum, value < maximum)
        .disabled(disabled)
        .build(
            ui,
            &page.theme,
            ("predict-timing", key),
            Message::set(
                "predict",
                key,
                value.saturating_sub(step).clamp(minimum, maximum) as i64,
            ),
            Message::set(
                "predict",
                key,
                value.saturating_add(step).clamp(minimum, maximum) as i64,
            ),
        )?;
    SettingRow::new(title)
        .info(info)
        .control(control)
        .build(ui, &page.theme)
}

fn field(
    ui: &mut Ui<Message>,
    page: &Page,
    id: FieldId,
    title: &str,
    info: Option<&str>,
    placeholder: &str,
) -> Result<NodeId, RenderError> {
    let Some(edit) = page.settings.fields.get(&id) else {
        return SettingRow::new(title).build(ui, &page.theme);
    };
    let input = TextField::new(edit)
        .placeholder(placeholder)
        .secret(id == FieldId::ApiKey)
        .width(FIELD_WIDTH)
        .build(
            ui,
            &page.theme,
            ("field", id),
            move |edit| Message::Edit(id, edit),
            Some(Message::Commit(id)),
            Some(Message::Cancel(id)),
        )?;
    let mut row = SettingRow::new(title).control(input);
    if let Some(info) = info {
        row = row.info(info);
    }
    row.build(ui, &page.theme)
}

fn field_with_clear(
    ui: &mut Ui<Message>,
    page: &Page,
    id: FieldId,
    title: &str,
    info: Option<&str>,
    placeholder: &str,
    clear_target: crate::message::ClearTarget,
) -> Result<NodeId, RenderError> {
    let Some(edit) = page.settings.fields.get(&id) else {
        return SettingRow::new(title).build(ui, &page.theme);
    };
    let input = TextField::new(edit)
        .placeholder(placeholder)
        .secret(id == FieldId::ApiKey)
        .width(FIELD_WIDTH)
        .build(
            ui,
            &page.theme,
            ("field", id),
            move |edit| Message::Edit(id, edit),
            Some(Message::Commit(id)),
            Some(Message::Cancel(id)),
        )?;
    let clear = crate::view::parts::actions::clear_button(ui, page, clear_target)?;
    let controls = ui.scene().node(
        bamboo_slip::taffy::Style {
            flex_direction: bamboo_slip::taffy::FlexDirection::Row,
            align_items: bamboo_slip::taffy::AlignItems::CENTER,
            gap: page.gap(8.0),
            ..bamboo_slip::taffy::Style::default()
        },
        bamboo_slip::Visual::Group,
        &[input, clear],
    )?;
    let mut row = SettingRow::new(title).control(controls);
    if let Some(info) = info {
        row = row.info(info);
    }
    row.build(ui, &page.theme)
}
