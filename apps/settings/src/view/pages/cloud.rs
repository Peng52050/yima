//! 「云服务」页：云联想（开关、云端词格数、整句补全、生词本整句翻译），服务（接口地址、模型、密钥、测试连接）。

use bamboo_slip::taffy::NodeId;
use bamboo_slip::{Button, RenderError, SettingRow, Stepper, TextField, Ui, group, section_title};

use crate::i18n::{tr, tr_args};
use crate::message::{FieldId, Message};
use crate::support::Feature;
use crate::view::Page;
use crate::view::parts::actions::with_notice;
use crate::view::parts::controls::toggle_info;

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
    if Feature::VocabularyTranslation.here() {
        rows.push(toggle_info(
            ui,
            page,
            tr("cloud.vocabulary_translation"),
            Some(tr("cloud.vocabulary_translation_info")),
            ("predict", "vocabulary_translation"),
            predict.vocabulary_translation,
            off,
        )?);
    }
    out.push(section_title(ui, theme, tr("cloud.section_prediction"))?);
    out.push(group(ui, theme, &rows)?);

    // 万象 / Rime .gram（Octagram）语法模型目录与状态检测
    let octagram_summary = page.settings.octagram_status.summary();
    let octagram_dir_label = if page.settings.config.model.octagram_dir.trim().is_empty() {
        "默认探测 user/models".to_owned()
    } else {
        page.settings.config.model.octagram_dir.clone()
    };
    let oct_pick = Button::new("选择 .gram 文件夹").build(
        ui,
        theme,
        "pick-octagram-dir",
        Message::PickOctagramDir,
    )?;
    let oct_clear = Button::new("清除目录").build(
        ui,
        theme,
        "clear-octagram-dir",
        Message::ClearOctagramDir,
    )?;
    let oct_refresh = Button::new("重新检测").build(
        ui,
        theme,
        "refresh-octagram",
        Message::RefreshOllamaStatus,
    )?;
    let octagram_btns = ui.scene().node(
        bamboo_slip::taffy::Style {
            flex_direction: bamboo_slip::taffy::FlexDirection::Row,
            flex_wrap: bamboo_slip::taffy::FlexWrap::Wrap,
            gap: page.gap(8.0),
            ..bamboo_slip::taffy::Style::default()
        },
        bamboo_slip::Visual::Group,
        &[oct_pick, oct_clear, oct_refresh],
    )?;
    let octagram_info = format!("状态：{octagram_summary}｜当前目录：{octagram_dir_label}");
    let octagram_rows = vec![
        with_notice(
            ui,
            page,
            SettingRow::new("万象 .gram（Octagram）语法模型")
                .info(&octagram_info)
                .control(octagram_btns),
            "octagram",
        )?,
    ];
    out.push(section_title(ui, theme, "万象 Octagram 语法模型（.gram）")?);
    out.push(group(ui, theme, &octagram_rows)?);

    // 本地便携版 Ollama 服务集成（开关、状态启停按钮、无黑框便携目录、模型流式下载与校验）
    let model_cfg = &page.settings.config.model;
    let ollama_running = page.settings.ollama.is_running();
    let ollama_pulling = page.settings.ollama.pulling();
    let ollama_dir_text = if model_cfg.ollama_dir.trim().is_empty() {
        "未指定（使用系统 PATH 中的 ollama）".to_owned()
    } else {
        model_cfg.ollama_dir.clone()
    };
    let active_ollama_model = if !predict.model.trim().is_empty() && predict.base_url.contains("11434")
    {
        predict.model.as_str()
    } else {
        model_cfg.ollama_model.as_str()
    };
    let model_ready = ollama_running && page.settings.ollama.has_model(active_ollama_model);
    let status_btn_label = if ollama_running {
        "● 运行中（点击关闭）"
    } else {
        "○ 未启动（点击启动）"
    };
    let pull_btn_label = if ollama_pulling {
        "正在下载并校验…"
    } else if model_ready {
        "✓ 模型已就绪（重新校验/更新）"
    } else {
        "下载并校验模型"
    };
    let pull_info = page
        .settings
        .ollama
        .pull_progress()
        .unwrap_or_else(|| {
            if model_ready {
                format!("当前模型 {active_ollama_model} 已在本地 Ollama 中校验可用")
            } else {
                format!("目标模型：{active_ollama_model}（将调用 /api/pull 下载并校验 /api/tags 可用性）")
            }
        });
    let ollama_toggle_btn = Button::new(status_btn_label).build(
        ui,
        theme,
        "toggle-ollama-service",
        Message::ToggleOllamaService,
    )?;
    let ollama_refresh_btn = Button::new("刷新状态").build(
        ui,
        theme,
        "refresh-ollama-status",
        Message::RefreshOllamaStatus,
    )?;
    let ollama_status_controls = ui.scene().node(
        bamboo_slip::taffy::Style {
            flex_direction: bamboo_slip::taffy::FlexDirection::Row,
            flex_wrap: bamboo_slip::taffy::FlexWrap::Wrap,
            gap: page.gap(8.0),
            ..bamboo_slip::taffy::Style::default()
        },
        bamboo_slip::Visual::Group,
        &[ollama_toggle_btn, ollama_refresh_btn],
    )?;
    let ollama_pick_dir_btn = Button::new("选择便携目录").build(
        ui,
        theme,
        "pick-ollama-dir",
        Message::PickOllamaDir,
    )?;
    let ollama_clear_dir_btn = Button::new("清除").build(
        ui,
        theme,
        "clear-ollama-dir",
        Message::ClearOllamaDir,
    )?;
    let ollama_dir_controls = ui.scene().node(
        bamboo_slip::taffy::Style {
            flex_direction: bamboo_slip::taffy::FlexDirection::Row,
            flex_wrap: bamboo_slip::taffy::FlexWrap::Wrap,
            gap: page.gap(8.0),
            ..bamboo_slip::taffy::Style::default()
        },
        bamboo_slip::Visual::Group,
        &[ollama_pick_dir_btn, ollama_clear_dir_btn],
    )?;
    let ollama_pull_btn = Button::new(pull_btn_label)
        .disabled(ollama_pulling)
        .build(ui, theme, "pull-ollama-model", Message::PullOllamaModel)?;
    let ollama_host_info = format!(
        "服务地址：{}（点击按钮可直接静默启动或关闭）",
        model_cfg.ollama_host
    );
    let ollama_rows = vec![
        toggle_info(
            ui,
            page,
            "启用本地 Ollama 集成",
            Some("开启后可静默管理便携版 Ollama 服务（无黑色控制台弹框），离线驱动长句补全与 AI 造词"),
            ("model", "ollama_enabled"),
            model_cfg.ollama_enabled,
            false,
        )?,
        with_notice(
            ui,
            page,
            SettingRow::new("Ollama 服务状态")
                .info(&ollama_host_info)
                .control(ollama_status_controls),
            "ollama",
        )?,
        SettingRow::new("便携版 Ollama 目录")
            .info(&format!("当前路径：{ollama_dir_text}（指定后模型自动存于该目录的 models/ 下）"))
            .control(ollama_dir_controls)
            .build(ui, theme)?,
        SettingRow::new("下载本地 Ollama 模型")
            .info(&pull_info)
            .control(ollama_pull_btn)
            .build(ui, theme)?,
    ];
    out.push(section_title(ui, theme, "本地便携 Ollama 服务集成")?);
    out.push(group(ui, theme, &ollama_rows)?);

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
        SettingRow::new("本地离线大模型预设")
            .info("零安装包增量接入本地 Ollama / llama-server（127.0.0.1 免 API Key），用于异步长句补全、AI 造词与翻译")
            .control(preset_group)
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
            let button = Button::new(if running {
                tr("cloud.testing")
            } else {
                tr("cloud.test")
            })
            .disabled(running)
            .build(ui, theme, "test-cloud", Message::TestCloud)?;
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
    Ok(out)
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
