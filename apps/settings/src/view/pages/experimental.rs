//! 「实验功能」页：模型仓库清单里的本地模型，以及逸码剪贴板（总开关没开时下面几项灰掉）。
//! 清单里一个模型一张卡片（竹青一个一节，两种原生外观共一节「整句模型」），按清单的顺序；弃用的只在装着时列出来。
//! 没下载给「下载」，下着给进度条与「取消」，下好了才有开关与「删除」；同一时间只开一个，开了这个就关掉别的，都关着就是不用模型（只按词库）。
//! 开着的是知意（哪一版都一样）时下面出三档。

use std::time::SystemTime;

use bamboo_slip::taffy::{FlexDirection, NodeId, Style};
use bamboo_slip::{
    Button, DownloadRow, DownloadState, FieldValue, Look, RenderError, SettingRow, Stepper,
    TextField, Ui, Visual, fields, group, paragraph, section_title, toolbar,
};
use yima_download::{IndexState, Item, Status};
use yima_platform::{
    CLIPBOARD_HISTORY_LIMITS, ClipboardEdge, DownloadConfig, DownloadMirror, DownloadProxy,
    LocalModel, ZhiyiTier,
};

use crate::i18n::{tr, tr_args};
use crate::jobs::download::describe;
use crate::jobs::model_index::{Engine, ModelEntry};
use crate::message::{FieldId, Message};
use crate::shortcut::Shortcut;
use crate::support::Feature;
use crate::system::action::Action;
use crate::view::Page;
use crate::view::pages::shortcuts::recorder;
use crate::view::parts::actions::with_notice;
use crate::view::parts::controls::{choice, pick, switch, toggle_info};
use crate::view::parts::download::{DownloadStatus, labels, megabytes};
use crate::view::parts::lists::with_actions;

const DOWNLOAD_FIELD_WIDTH: f32 = 240.0;
const MAX_THREADS: usize = 8;
const MAX_NEXT_MARKS_PER_PAGE: usize = 5;

const TRIGGER_MODES: [(&str, &str); 3] = [
    ("keystroke", "每次按键"),
    ("pause", "停顿触发"),
    ("hybrid", "混合模式"),
];

const STATIC_LM_MODES: [(&str, &str); 4] = [
    ("auto", "自动"),
    ("full", "完整版"),
    ("lite", "轻量版"),
    ("off", "关闭"),
];

pub fn experimental(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let mut out = Vec::new();
    if let Some(("download", error)) = &page.settings.notice {
        out.push(paragraph(ui, theme, error, None)?);
    }
    if Feature::ExperimentalModels.here() {
        // 竹青一个模型一节、推荐的标题写「…（推荐）」；两种原生外观共一节「整句模型」，「推荐」是名字旁的小标签
        let native = theme.look != Look::Plain;
        if native {
            out.push(section_title(ui, theme, tr("experimental.section_models"))?);
        }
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
        out.push(toolbar(ui, theme, &[note, refresh])?);
        out.push(offline_and_download_card(ui, page)?);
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
        out.push(section_title(ui, theme, "模型推理与排序")?);
        let controls = model_controls(ui, page)?;
        out.push(group(ui, theme, &controls)?);
    }
    if Feature::Clipboard.here() {
        out.push(section_title(ui, theme, tr("experimental.clipboard"))?);
        out.extend(clipboard(ui, page)?);
    }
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

fn edge_label(edge: ClipboardEdge) -> &'static str {
    match edge {
        ClipboardEdge::Top => tr("experimental.edge_top"),
        ClipboardEdge::Bottom => tr("experimental.edge_bottom"),
        ClipboardEdge::Left => tr("experimental.edge_left"),
        ClipboardEdge::Right => tr("experimental.edge_right"),
    }
}

/// 逸码剪贴板：设置一张卡片，后面跟「不记录这些程序」一节。
fn clipboard(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let config = &page.settings.config.clipboard;
    let on = config.enabled;
    let switch = switch(page, on).build(
        ui,
        theme,
        "clipboard-enabled",
        Message::set("clipboard", "enabled", !on),
    )?;
    let enabled = SettingRow::new(tr("experimental.clipboard_enabled"))
        .detail(tr("experimental.clipboard_description"))
        .control(switch)
        .build(ui, theme)?;
    let hotkey = recorder(
        ui,
        page,
        Shortcut::Clipboard,
        Some(tr("experimental.clipboard_hotkey_info")),
        !on,
    )?;
    let labels = ClipboardEdge::ALL.map(edge_label);
    let selected = ClipboardEdge::ALL
        .iter()
        .position(|edge| *edge == config.edge)
        .unwrap_or(0);
    let edges = pick(
        ui,
        page,
        "clipboard-edge",
        (&labels, selected),
        !on,
        |index| Message::set("clipboard", "edge", ClipboardEdge::ALL[index].key()),
    )?;
    let edge = SettingRow::new(tr("experimental.clipboard_edge"))
        .control(edges)
        .build(ui, theme)?;
    let limits: Vec<String> = CLIPBOARD_HISTORY_LIMITS
        .iter()
        .map(|limit| limit.to_string())
        .collect();
    let limit_labels: Vec<&str> = limits.iter().map(String::as_str).collect();
    let limit_index = CLIPBOARD_HISTORY_LIMITS
        .iter()
        .position(|limit| *limit == config.history_limit)
        .unwrap_or(2);
    let limit = pick(
        ui,
        page,
        "clipboard-limit",
        (&limit_labels, limit_index),
        !on,
        |index| {
            Message::set(
                "clipboard",
                "history_limit",
                i64::from(CLIPBOARD_HISTORY_LIMITS[index]),
            )
        },
    )?;
    let limit = SettingRow::new(tr("experimental.clipboard_limit"))
        .info(tr("experimental.clipboard_limit_info"))
        .control(limit)
        .build(ui, theme)?;
    let paused = toggle_info(
        ui,
        page,
        tr("experimental.clipboard_paused"),
        Some(tr("experimental.clipboard_paused_info")),
        ("clipboard", "paused"),
        config.paused,
        !on,
    )?;
    let sync = toggle_info(
        ui,
        page,
        tr("experimental.clipboard_sync"),
        Some(tr("experimental.clipboard_sync_info")),
        ("clipboard", "sync_enabled"),
        config.sync_enabled,
        !on,
    )?;
    let neon = toggle_info(
        ui,
        page,
        tr("experimental.clipboard_neon"),
        Some(tr("experimental.clipboard_neon_info")),
        ("clipboard", "sync_neon"),
        config.sync_neon,
        !on || !config.sync_enabled,
    )?;
    let mut rows = vec![enabled, hotkey, edge, limit, paused, sync, neon];
    // 总开关关着也能清：关掉之后想把留下的历史删了，是最常见的情况
    let armed = page.settings.armed == Some(Action::ClearClipboard);
    let mut clear = Button::new(if armed {
        tr("experimental.clipboard_clear_confirm")
    } else {
        tr("experimental.clipboard_clear")
    });
    if armed {
        clear = clear.primary();
    }
    let clear = clear.build(
        ui,
        theme,
        "clipboard-clear",
        Message::Run(Action::ClearClipboard),
    )?;
    rows.push(with_notice(
        ui,
        page,
        SettingRow::new(tr("experimental.clipboard_history")).control(clear),
        Action::ClearClipboard.slot(),
    )?);
    let mut out = vec![group(ui, theme, &rows)?];
    out.extend(excluded_apps(ui, page, on)?);
    Ok(out)
}

/// 不记录的程序：自成一节，标题下一行说明，再是加过的程序，一个一行带「移除」。
/// 竹青把「添加程序」放在说明右边；照系统设置画时它是列表最上面的一行（[`with_actions`]）。
fn excluded_apps(ui: &mut Ui<Message>, page: &Page, on: bool) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let config = &page.settings.config.clipboard;
    let mut out = vec![section_title(
        ui,
        theme,
        tr("experimental.clipboard_excluded"),
    )?];
    let note = paragraph(ui, theme, tr("experimental.clipboard_excluded_info"), None)?;
    let add = Button::new(tr("experimental.clipboard_add_app"))
        .disabled(!on)
        .build(ui, theme, "clipboard-add-app", Message::ExcludeClipboardApp)?;
    let mut rows = Vec::new();
    for app in &config.excluded_apps {
        let kept: Vec<String> = config
            .excluded_apps
            .iter()
            .filter(|other| *other != app)
            .cloned()
            .collect();
        let remove = Button::new(tr("experimental.clipboard_remove_app"))
            .disabled(!on)
            .build(
                ui,
                theme,
                ("clipboard-remove-app", app.as_str()),
                Message::SetList("clipboard", "excluded_apps", kept),
            )?;
        rows.push(SettingRow::new(app).control(remove).build(ui, theme)?);
    }
    if theme.look == Look::Plain {
        out.push(toolbar(ui, theme, &[note, add])?);
        if !rows.is_empty() {
            out.push(group(ui, theme, &rows)?);
        }
        return Ok(out);
    }
    out.push(note);
    let action = SettingRow::new(tr("experimental.clipboard_apps"))
        .control(add)
        .build(ui, theme)?;
    let rows = with_actions(rows, vec![action]);
    out.push(group(ui, theme, &rows)?);
    Ok(out)
}

/// 竹青的节标题：推荐的那个带「（推荐）」。
fn title(entry: &ModelEntry) -> String {
    if entry.recommended {
        tr_args("experimental.recommended_title", &[("name", &entry.name)])
    } else {
        entry.name.clone()
    }
}

/// 卡片上的说明：认得的模型用界面语言的译文，清单新加的用清单里写的。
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

/// 硬件配置建议标签：帮助按设备性能挑合适的知意模型。
fn hardware_guidance(id: &str) -> Option<&'static str> {
    match id {
        "zhiyi-feather" => Some("轻量级（约 40 MB），低功耗 / 核显 / 轻薄本 / 入门设备流畅"),
        "zhiyi-flash" => Some("均衡推荐（约 175 MB），主流桌面 CPU / 4 核及以上流畅"),
        "zhiyi-pumpkin" => Some("高精度长上下文（约 200 MB），建议中高端多核 CPU / 8 GB+ 内存"),
        "zhiyi" => Some("经典旧版（ONNX / Safetensors），兼容老配置升级，新装建议改用轻量或均衡版"),
        _ => None,
    }
}

fn mirror_label(mirror: DownloadMirror) -> &'static str {
    match mirror {
        DownloadMirror::Auto => "自动选源",
        DownloadMirror::Modelscope => "ModelScope",
        DownloadMirror::Gitee => "Gitee",
        DownloadMirror::Github => "GitHub",
        DownloadMirror::Custom => "自定义",
    }
}

fn download_source_summary(config: &DownloadConfig) -> String {
    let proxy = match config.proxy_mode() {
        DownloadProxy::System => "系统代理",
        DownloadProxy::None => "直连（禁用代理）",
        DownloadProxy::Url(url) => url,
    };
    let resume = if config.resume_enabled {
        "断点续传开"
    } else {
        "断点续传关"
    };
    format!(
        "当前：{} · {} · {}",
        mirror_label(config.mirror),
        proxy,
        resume
    )
}

fn download_field(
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
        .width(DOWNLOAD_FIELD_WIDTH)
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

/// 离线模型导入、打开模型目录，以及可折叠的下载源与代理设置。
fn offline_and_download_card(ui: &mut Ui<Message>, page: &Page) -> Result<NodeId, RenderError> {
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
    let offline_controls = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &[import_pkg, import_dir, open_dir],
    )?;
    let offline_row = with_notice(
        ui,
        page,
        SettingRow::new(tr("experimental.offline_import_title"))
            .detail(tr("experimental.offline_import_help"))
            .stacked()
            .control(offline_controls),
        "offline_model",
    )?;

    let dl = &page.settings.config.download;
    let open = page.expand_all || page.settings.download_source_open;
    let toggle_btn = Button::new(if open { "收起" } else { "展开" }).build(
        ui,
        theme,
        "toggle-download-source",
        Message::ToggleDownloadSource,
    )?;
    let summary = download_source_summary(dl);
    let source_header = SettingRow::new("下载源与代理")
        .info(&summary)
        .control(toggle_btn)
        .build(ui, theme)?;

    let mut rows = vec![offline_row, source_header];
    if open {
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
        rows.push(
            SettingRow::new("下载镜像源")
                .info(
                    "自动选源会依次尝试 ModelScope、Gitee 与 GitHub；国内建议保持自动或 ModelScope",
                )
                .control(mirror_pick)
                .build(ui, theme)?,
        );
        rows.push(download_field(
            ui,
            page,
            FieldId::DownloadCustomMirror,
            "自定义镜像地址",
            Some("当镜像源选择「自定义」时生效，回车保存"),
            "https://mirror.example.com/yima",
        )?);
        rows.push(download_field(
            ui,
            page,
            FieldId::DownloadProxy,
            "下载代理",
            Some("填 system（跟随系统）、none（直连）或代理地址（如 http://127.0.0.1:7890），回车保存"),
            "system",
        )?);
        rows.push(toggle_info(
            ui,
            page,
            "断点续传",
            Some("分块下载中断后保留已校验进度，下次继续下载"),
            ("download", "resume_enabled"),
            dl.resume_enabled,
            false,
        )?);
        rows.push(toggle_info(
            ui,
            page,
            tr("download.signed_models_only"),
            Some(tr("download.signed_models_info")),
            ("download", "require_signed_models"),
            dl.require_signed_models,
            false,
        )?);
    }
    group(ui, theme, &rows)
}

/// `[model]` 推理与排序核心参数。
fn model_controls(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let model = &page.settings.config.model;

    let trigger_labels: Vec<&str> = TRIGGER_MODES.iter().map(|(_, label)| *label).collect();
    let trigger_idx = TRIGGER_MODES
        .iter()
        .position(|(key, _)| *key == model.normalized_trigger_mode())
        .unwrap_or(0);
    let trigger_pick = pick(
        ui,
        page,
        "model-trigger-mode",
        (&trigger_labels, trigger_idx),
        false,
        |index| Message::set("model", "trigger_mode", TRIGGER_MODES[index].0),
    )?;
    let trigger_row = SettingRow::new("模型触发时机")
        .info("每次按键实时重排、停顿后触发或智能混合调度")
        .control(trigger_pick)
        .build(ui, theme)?;

    let threads = model.threads.min(MAX_THREADS);
    let threads_label = if threads == 0 {
        "自动".to_owned()
    } else {
        format!("{threads} 线程")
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
    let threads_row = SettingRow::new("推理线程数")
        .info("0 为自动按 CPU 核心数分配，非零可手动限制（1-8 线程，修改后重载模型生效）")
        .control(threads_stepper)
        .build(ui, theme)?;

    let lm_labels: Vec<&str> = STATIC_LM_MODES.iter().map(|(_, label)| *label).collect();
    let lm_idx = STATIC_LM_MODES
        .iter()
        .position(|(key, _)| *key == model.normalized_static_lm())
        .unwrap_or(0);
    let lm_pick = pick(
        ui,
        page,
        "model-static-lm",
        (&lm_labels, lm_idx),
        false,
        |index| Message::set("model", "static_lm", STATIC_LM_MODES[index].0),
    )?;
    let lm_row = SettingRow::new("静态语言模型")
        .info("内置三元统计语言模型档位（自动优先加载完整版，内存紧张时可改轻量版或关闭）")
        .control(lm_pick)
        .build(ui, theme)?;

    let rerank_row = toggle_info(
        ui,
        page,
        "标记模型重排候选",
        Some("在被本地模型重排置顶的候选旁显示微弱 ✦ 标记"),
        ("model", "mark_reranked"),
        model.mark_reranked,
        false,
    )?;

    let marks = model.next_marks_per_page.min(MAX_NEXT_MARKS_PER_PAGE);
    let marks_label = if marks == 0 {
        "关闭".to_owned()
    } else {
        format!("{marks} 个")
    };
    let marks_stepper = Stepper::new(&marks_label)
        .limits(marks > 0, marks < MAX_NEXT_MARKS_PER_PAGE)
        .build(
            ui,
            theme,
            "model-next-marks",
            Message::set(
                "model",
                "next_marks_per_page",
                marks.saturating_sub(1) as i64,
            ),
            Message::set(
                "model",
                "next_marks_per_page",
                (marks + 1).min(MAX_NEXT_MARKS_PER_PAGE) as i64,
            ),
        )?;
    let marks_row = SettingRow::new("每页标点预测数量")
        .info("知意模型根据上下文推荐后续标点的每页上限（0 为关闭）")
        .control(marks_stepper)
        .build(ui, theme)?;

    Ok(vec![
        trigger_row,
        threads_row,
        lm_row,
        rerank_row,
        marks_row,
    ])
}

/// 一个模型一张卡片：下载项一行（装好后右边多一个开关），开着知意时下面再一行选档位。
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
                items.push(("适用硬件", FieldValue::Text(guide)));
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
