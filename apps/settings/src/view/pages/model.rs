//! 「语言模型」一级页：本地神经网络（知意 / 含章·通变）、静态 N-gram / 万象 `.gram`、
//! 推理调度与阈值参数、离线模型导入，以及本地便携 Ollama 服务集成。

use std::time::SystemTime;

use bamboo_slip::taffy::{FlexDirection, FlexWrap, NodeId, Style};
use bamboo_slip::{
    Button, DownloadRow, DownloadState, FieldValue, Look, RenderError, SettingRow, Stepper, Ui,
    Visual, fields, group, paragraph, section_title, toolbar,
};
use yima_download::{IndexState, Item, Status};
#[cfg(feature = "yima-micro")]
use yima_platform::LocalModel;
use yima_platform::ZhiyiTier;

use crate::i18n::{tr, tr_args};
use crate::jobs::download::describe;
use crate::jobs::model_index::{Engine, ModelEntry};
use crate::message::Message;
use crate::page_id::PageId;
use crate::support::Feature;
use crate::view::Page;
use crate::view::parts::actions::with_notice;
use crate::view::parts::controls::{choice, pick, switch, toggle_info};
use crate::view::parts::download::{DownloadStatus, labels, megabytes};

const MAX_THREADS: usize = 8;
const MAX_NEXT_MARKS_PER_PAGE: usize = 5;

const TRIGGER_MODE_KEYS: [(&str, &str); 3] = [
    ("keystroke", "model.trigger_keystroke"),
    ("pause", "model.trigger_pause"),
    ("hybrid", "model.trigger_hybrid"),
];

const STATIC_LM_MODE_KEYS: [(&str, &str); 4] = [
    ("auto", "model.static_auto"),
    ("full", "model.static_full"),
    ("lite", "model.static_lite"),
    ("off", "model.static_off"),
];

pub fn model(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let native = theme.look != Look::Plain;
    let mut out = Vec::new();
    if let Some(("download", error)) = &page.settings.notice {
        out.push(paragraph(ui, theme, error, None)?);
    }

    if native {
        out.push(section_title(ui, theme, tr("experimental.section_models"))?);
    }
    #[cfg(feature = "yima-micro")]
    if page.settings.config.model.name == LocalModel::YimaMicro {
        out.push(paragraph(
            ui,
            theme,
            tr("experimental.micro_unavailable"),
            None,
        )?);
    }

    let index = page.settings.model_index.state();
    let text = model_index_status(&index);
    let note = paragraph(ui, theme, &text, None)?;
    let refresh = Button::new(tr("dictionaries.refresh"))
        .disabled(index.status == Status::Loading)
        .build(ui, theme, "model-index", Message::FetchModelIndex)?;
    let network = Button::new(tr("cloud.network_btn")).build(
        ui,
        theme,
        "model-open-download-source",
        Message::Page(PageId::Cloud),
    )?;
    out.push(toolbar(ui, theme, &[note, refresh, network])?);
    out.push(offline_import_card(ui, page)?);

    for entry in index
        .items
        .iter()
        .filter(|entry| !entry.deprecated || entry.installed())
    {
        if !native {
            out.push(section_title(ui, theme, &title(entry))?);
        }
        let rows = card(ui, page, entry)?;
        out.push(group(ui, theme, &rows)?);
    }

    out.push(section_title(ui, theme, tr("model.section_inference"))?);
    let controls = model_controls(ui, page)?;
    out.push(group(ui, theme, &controls)?);

    out.push(section_title(ui, theme, tr("model.section_octagram"))?);
    out.push(octagram_card(ui, page)?);

    out.extend(ollama_section(ui, page)?);
    Ok(out)
}

fn model_index_status(index: &IndexState<ModelEntry>) -> String {
    let time = index.fetched_at.map(fetched_time);
    match (&index.status, &time) {
        (Status::Loading, _) => tr("dictionaries.list_refreshing").to_owned(),
        (Status::Failed(error), Some(time)) => tr_args(
            "dictionaries.list_stale",
            &[("error", &describe(error)), ("time", time)],
        ),
        (Status::Failed(error), None) => {
            tr_args("dictionaries.index_failed", &[("error", &describe(error))])
        }
        (Status::Fetched | Status::Idle, Some(time)) => {
            tr_args("dictionaries.list_source", &[("time", time)])
        }
        (Status::Fetched | Status::Idle, None) => String::new(),
    }
}

fn fetched_time(at: SystemTime) -> String {
    jiff::Timestamp::try_from(at)
        .map(|stamp| {
            stamp
                .to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

fn title(entry: &ModelEntry) -> String {
    if entry.recommended {
        tr_args("experimental.recommended_title", &[("name", &entry.name)])
    } else {
        entry.name.clone()
    }
}

fn description(entry: &ModelEntry) -> &str {
    match entry.id.as_str() {
        "zhiyi" => tr("experimental.zhiyi_description"),
        "zhiyi-feather" => tr("experimental.feather_description"),
        "zhiyi-flash" => tr("experimental.flash_description"),
        "zhiyi-pumpkin" => tr("experimental.pumpkin_description"),
        "hanzhang-tongbian" => tr("experimental.tongbian_description"),
        _ => entry.description.trim_end_matches(['。', '.']),
    }
}

fn hardware_guidance(id: &str) -> Option<&'static str> {
    match id {
        "zhiyi-feather" => Some(tr("model.hw_feather")),
        "zhiyi-flash" => Some(tr("model.hw_flash")),
        "zhiyi-pumpkin" => Some(tr("model.hw_pumpkin")),
        "zhiyi" => Some(tr("model.hw_classic")),
        _ => None,
    }
}

fn offline_import_card(ui: &mut Ui<Message>, page: &Page) -> Result<NodeId, RenderError> {
    let theme = &page.theme;
    let importing = page.settings.offline_import.running();
    let import_pkg = Button::new(if importing {
        tr("lists.importing")
    } else {
        tr("experimental.offline_import_package")
    })
    .disabled(importing)
    .build(
        ui,
        theme,
        "import-offline-model",
        Message::ImportOfflineModel,
    )?;
    let import_dir = Button::new(tr("experimental.offline_import_directory"))
        .disabled(importing)
        .build(
            ui,
            theme,
            "import-offline-model-dir",
            Message::ImportOfflineModelDir,
        )?;
    let open_dir = Button::new(tr("experimental.offline_open_directory")).build(
        ui,
        theme,
        "open-models-dir",
        Message::OpenModelsDir,
    )?;
    let controls = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &[import_pkg, import_dir, open_dir],
    )?;
    let row = with_notice(
        ui,
        page,
        SettingRow::new(tr("experimental.offline_import_title"))
            .detail(tr("experimental.offline_import_help"))
            .stacked()
            .control(controls),
        "offline_model",
    )?;
    group(ui, theme, &[row])
}

fn model_controls(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let model = &page.settings.config.model;

    let enabled_row = toggle_info(
        ui,
        page,
        tr("candidates.local_model"),
        Some(tr("candidates.local_model_info")),
        ("model", "enabled"),
        model.enabled,
        false,
    )?;

    let trigger_labels: Vec<&str> = TRIGGER_MODE_KEYS.iter().map(|(_, key)| tr(key)).collect();
    let trigger_idx = TRIGGER_MODE_KEYS
        .iter()
        .position(|(key, _)| *key == model.normalized_trigger_mode())
        .unwrap_or(0);
    let trigger_pick = pick(
        ui,
        page,
        "model-trigger-mode",
        (&trigger_labels, trigger_idx),
        false,
        |index| Message::set("model", "trigger_mode", TRIGGER_MODE_KEYS[index].0),
    )?;
    let trigger_row = SettingRow::new(tr("model.trigger_mode"))
        .info(tr("model.trigger_mode_info"))
        .control(trigger_pick)
        .build(ui, theme)?;

    let pause_ms = model.pause_delay_ms.clamp(60, 1000);
    let pause_stepper = Stepper::new(&format!("{pause_ms} ms"))
        .limits(pause_ms > 60, pause_ms < 1000)
        .disabled(model.normalized_trigger_mode() == "keystroke")
        .build(
            ui,
            theme,
            "model-pause-delay",
            Message::set("model", "pause_delay_ms", pause_ms.saturating_sub(20).max(60) as i64),
            Message::set("model", "pause_delay_ms", (pause_ms + 20).min(1000) as i64),
        )?;
    let pause_row = SettingRow::new(tr("model.pause_delay"))
        .info(tr("model.pause_delay_info"))
        .control(pause_stepper)
        .build(ui, theme)?;

    let max_ctx = model.max_context_chars.min(128);
    let ctx_label = if max_ctx == 0 {
        tr("model.context_off").to_owned()
    } else {
        tr_args("model.context_chars", &[("n", &max_ctx)])
    };
    let ctx_stepper = Stepper::new(&ctx_label)
        .limits(max_ctx > 0, max_ctx < 128)
        .build(
            ui,
            theme,
            "model-max-context",
            Message::set("model", "max_context_chars", max_ctx.saturating_sub(16) as i64),
            Message::set("model", "max_context_chars", (max_ctx + 16).min(128) as i64),
        )?;
    let ctx_row = SettingRow::new(tr("model.max_context"))
        .info(tr("model.max_context_info"))
        .control(ctx_stepper)
        .build(ui, theme)?;

    let gate_steps = (model.confidence_gate.0.clamp(0.0, 10.0) * 2.0).round() as i64;
    let gate_label = if gate_steps == 0 {
        tr("model.gate_off").to_owned()
    } else {
        format!("{:.1}", gate_steps as f64 / 2.0)
    };
    let gate_stepper = Stepper::new(&gate_label)
        .limits(gate_steps > 0, gate_steps < 20)
        .build(
            ui,
            theme,
            "model-confidence-gate",
            Message::set("model", "confidence_gate", (gate_steps - 1).max(0) as f64 / 2.0),
            Message::set("model", "confidence_gate", (gate_steps + 1).min(20) as f64 / 2.0),
        )?;
    let gate_row = SettingRow::new(tr("model.confidence_gate"))
        .info(tr("model.confidence_gate_info"))
        .control(gate_stepper)
        .build(ui, theme)?;

    let threads = model.threads.min(MAX_THREADS);
    let threads_label = if threads == 0 {
        tr("model.threads_auto").to_owned()
    } else {
        tr_args("model.threads_count", &[("n", &threads)])
    };
    let threads_stepper = Stepper::new(&threads_label)
        .limits(threads > 0, threads < MAX_THREADS)
        .build(
            ui,
            theme,
            "model-threads",
            Message::set("model", "threads", threads.saturating_sub(1) as i64),
            Message::set("model", "threads", (threads + 1).min(MAX_THREADS) as i64),
        )?;
    let threads_row = SettingRow::new(tr("model.threads"))
        .info(tr("model.threads_info"))
        .control(threads_stepper)
        .build(ui, theme)?;

    let lm_labels: Vec<&str> = STATIC_LM_MODE_KEYS.iter().map(|(_, key)| tr(key)).collect();
    let lm_idx = STATIC_LM_MODE_KEYS
        .iter()
        .position(|(key, _)| *key == model.normalized_static_lm())
        .unwrap_or(0);
    let lm_pick = pick(
        ui,
        page,
        "model-static-lm",
        (&lm_labels, lm_idx),
        false,
        |index| Message::set("model", "static_lm", STATIC_LM_MODE_KEYS[index].0),
    )?;
    let lm_row = SettingRow::new(tr("model.static_lm"))
        .info(tr("model.static_lm_info"))
        .control(lm_pick)
        .build(ui, theme)?;

    let rerank_row = toggle_info(
        ui,
        page,
        tr("model.mark_reranked"),
        Some(tr("model.mark_reranked_info")),
        ("model", "mark_reranked"),
        model.mark_reranked,
        false,
    )?;

    let marks = model.next_marks_per_page.min(MAX_NEXT_MARKS_PER_PAGE);
    let marks_label = if marks == 0 {
        tr("model.marks_off").to_owned()
    } else {
        tr_args("model.marks_count", &[("n", &marks)])
    };
    let marks_stepper = Stepper::new(&marks_label)
        .limits(marks > 0, marks < MAX_NEXT_MARKS_PER_PAGE)
        .build(
            ui,
            theme,
            "model-next-marks",
            Message::set("model", "next_marks_per_page", marks.saturating_sub(1) as i64),
            Message::set("model", "next_marks_per_page", (marks + 1).min(MAX_NEXT_MARKS_PER_PAGE) as i64),
        )?;
    let marks_row = SettingRow::new(tr("model.next_marks"))
        .info(tr("model.next_marks_info"))
        .control(marks_stepper)
        .build(ui, theme)?;

    Ok(vec![
        enabled_row,
        trigger_row,
        pause_row,
        ctx_row,
        gate_row,
        threads_row,
        lm_row,
        rerank_row,
        marks_row,
    ])
}

fn card(ui: &mut Ui<Message>, page: &Page, entry: &ModelEntry) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let settings = page.settings;
    let id = entry.id.as_str();
    let on = settings.model_on(entry);
    let item = Item::Model(entry.id.clone());
    let status = DownloadStatus::of(page, &item);
    let installed = entry.installed();
    let switch = if installed {
        Some(switch(page, on).build(
            ui,
            theme,
            ("use", id),
            Message::UseModel((!on).then(|| entry.id.clone())),
        )?)
    } else {
        None
    };
    let state = status.state(installed.then(|| entry.outdated()));
    let native = theme.look != Look::Plain;
    let size = megabytes(entry.bytes());
    let row = DownloadRow::new(&entry.name, state, labels())
        .detail(description(entry))
        .highlight((native && entry.recommended).then(|| tr("experimental.recommended")))
        .badge(entry.deprecated.then(|| tr("experimental.deprecated")))
        .caption(|ui| {
            let mut items = vec![(tr("dictionaries.size"), FieldValue::Text(&size))];
            if let Some(guide) = hardware_guidance(id) {
                items.push((tr("model.hw_label"), FieldValue::Text(guide)));
            }
            fields(ui, theme, &items)
        })
        .blocked(entry.needs_newer_app())
        .armed(settings.remove_armed.as_deref() == Some(id))
        .extra(switch)
        .build(
            ui,
            theme,
            ("model", id),
            (
                Message::DownloadModel(entry.id.clone()),
                Message::CancelDownload(item.clone()),
                Message::RemoveModel(entry.id.clone()),
            ),
        )?;
    let mut rows = vec![row];
    if installed && let Some(reason) = status.failed_reason() {
        rows.push(paragraph(ui, theme, reason, None)?);
    }
    if matches!(state, DownloadState::Installed { .. }) && on && entry.engine == Engine::Zhiyi {
        let model = &settings.config.model;
        let tier_options: &[ZhiyiTier] =
            if Feature::ZhiyiAutoTier.here() || model.zhiyi_tier == ZhiyiTier::Auto {
                &ZhiyiTier::ALL
            } else {
                &ZhiyiTier::MANUAL
            };
        let tier_info = if Feature::ZhiyiAutoTier.here() {
            tr("experimental.tier_info_auto")
        } else {
            tr("experimental.tier_info")
        };
        let tiers = choice(
            ui,
            page,
            "zhiyi-tier",
            tier_options,
            model.zhiyi_tier,
            ZhiyiTier::label,
            |tier| Message::set("model", "zhiyi_tier", tier.key()),
        )?;
        rows.push(
            SettingRow::new(tr("experimental.tier"))
                .info(tier_info)
                .control(tiers)
                .build(ui, theme)?,
        );
    }
    Ok(rows)
}

fn octagram_card(ui: &mut Ui<Message>, page: &Page) -> Result<NodeId, RenderError> {
    let theme = &page.theme;
    let octagram_summary = page.settings.octagram_status.summary();
    let octagram_dir_label = if page.settings.config.model.octagram_dir.trim().is_empty() {
        tr("model.octagram_default_dir").to_owned()
    } else {
        page.settings.config.model.octagram_dir.clone()
    };
    let oct_pick = Button::new(tr("model.octagram_pick")).build(
        ui,
        theme,
        "pick-octagram-dir",
        Message::PickOctagramDir,
    )?;
    let oct_clear = Button::new(tr("common.clear")).build(
        ui,
        theme,
        "clear-octagram-dir",
        Message::ClearOctagramDir,
    )?;
    let oct_refresh = Button::new(tr("model.octagram_refresh")).build(
        ui,
        theme,
        "refresh-octagram",
        Message::RefreshOctagramStatus,
    )?;
    let octagram_btns = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &[oct_pick, oct_clear, oct_refresh],
    )?;
    let octagram_info = tr_args(
        "model.octagram_status",
        &[("summary", &octagram_summary), ("dir", &octagram_dir_label)],
    );
    let row = with_notice(
        ui,
        page,
        SettingRow::new(tr("model.octagram_title"))
            .info(&octagram_info)
            .control(octagram_btns),
        "octagram",
    )?;
    group(ui, theme, &[row])
}

fn ollama_section(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let model_cfg = &page.settings.config.model;
    let busy = page.settings.ollama.busy();
    let (reachable, installed, inference) = page
        .settings
        .ollama
        .status(&model_cfg.ollama_host, &model_cfg.ollama_model);
    let ollama_dir_text = if model_cfg.ollama_dir.trim().is_empty() {
        tr("ollama_runtime.path_default").to_owned()
    } else {
        model_cfg.ollama_dir.clone()
    };
    let status_btn_label = if reachable == Some(true) || page.settings.ollama.owns_child() {
        tr("ollama_runtime.stop_action")
    } else {
        tr("ollama_runtime.start_action")
    };
    let status_text = |value| match value {
        Some(true) => tr("ollama_runtime.yes"),
        Some(false) => tr("ollama_runtime.no"),
        None => tr("ollama_runtime.unchecked"),
    };
    let toggled = Button::new(status_btn_label).disabled(busy).build(
        ui,
        theme,
        "toggle-ollama-service",
        Message::ToggleOllamaService,
    )?;
    let refresh = Button::new(tr("ollama_runtime.refresh_action"))
        .disabled(busy)
        .build(
            ui,
            theme,
            "refresh-ollama-status",
            Message::RefreshOllamaStatus,
        )?;
    let (button, message) = if busy {
        (tr("ollama_runtime.cancel_action"), Message::CancelOllamaJob)
    } else {
        (
            tr("ollama_runtime.inference_action"),
            Message::ProbeOllamaInference,
        )
    };
    let probe = Button::new(button).build(ui, theme, "probe-ollama-inference", message)?;
    let ollama_status_controls = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &[toggled, refresh, probe],
    )?;
    let ollama_pick_dir_btn =
        Button::new(tr("model.ollama_pick_dir")).build(ui, theme, "pick-ollama-dir", Message::PickOllamaDir)?;
    let ollama_clear_dir_btn =
        Button::new(tr("common.clear")).build(ui, theme, "clear-ollama-dir", Message::ClearOllamaDir)?;
    let ollama_dir_controls = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &[ollama_pick_dir_btn, ollama_clear_dir_btn],
    )?;
    let ollama_pull_btn = Button::new(tr("ollama_runtime.pull_action"))
        .disabled(busy)
        .build(ui, theme, "pull-ollama-model", Message::PullOllamaModel)?;
    let ollama_host_info = tr_args(
        "ollama_runtime.status",
        &[
            ("host", &model_cfg.ollama_host),
            ("reachable", &status_text(reachable)),
            ("model", &status_text(installed)),
            ("inference", &status_text(inference)),
        ],
    );
    let pull_info = page
        .settings
        .ollama
        .pull_progress()
        .map(str::to_owned)
        .unwrap_or_else(|| {
            tr_args(
                "ollama_runtime.model_target",
                &[("model", &model_cfg.ollama_model)],
            )
        });
    let rows = vec![
        toggle_info(
            ui,
            page,
            tr("model.ollama_enable"),
            Some(tr("ollama_runtime.integration_help")),
            ("model", "ollama_enabled"),
            model_cfg.ollama_enabled,
            false,
        )?,
        with_notice(
            ui,
            page,
            SettingRow::new(tr("model.ollama_service_status"))
                .info(&ollama_host_info)
                .control(ollama_status_controls),
            "ollama",
        )?,
        SettingRow::new(tr("model.ollama_dir"))
            .info(&tr_args("model.ollama_dir_info", &[("dir", &ollama_dir_text)]))
            .control(ollama_dir_controls)
            .build(ui, theme)?,
        SettingRow::new(tr("model.ollama_download"))
            .info(&pull_info)
            .control(ollama_pull_btn)
            .build(ui, theme)?,
    ];
    Ok(vec![
        section_title(ui, theme, tr("model.section_ollama"))?,
        group(ui, theme, &rows)?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_guidance_covers_all_zhiyi_models() {
        for id in ["zhiyi", "zhiyi-feather", "zhiyi-flash", "zhiyi-pumpkin"] {
            assert!(hardware_guidance(id).is_some(), "{id} should have guidance");
        }
        assert!(hardware_guidance("unknown-model").is_none());
    }
}
