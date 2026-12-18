//! 「高级」页：配置文件与数据目录、设置的导入导出，日志，输入日志。

use bamboo_slip::taffy::{FlexDirection, NodeId, Style};
use bamboo_slip::{
    Button, Checkbox, RenderError, SettingRow, TextField, Ui, Visual, group, paragraph,
    section_title,
};
use yima_download::webdav::WebDavAction;
use yima_platform::LogLevel;

use crate::i18n::{tr, tr_args};
use crate::message::{FieldId, Message};
use crate::system::action::Action;
use crate::view::Page;
use crate::view::parts::actions::{actions, with_notice};
use crate::view::parts::controls::{dropdown, switch, toggle_info};

pub fn advanced(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let general = &page.settings.config.general;
    let mut out = Vec::new();

    let buttons = actions(
        ui,
        page,
        &[
            (tr("advanced.open_in_editor"), Action::OpenConfig),
            (tr("advanced.open_data_dir"), Action::OpenDataDir),
        ],
    )?;
    let row = SettingRow::new(tr("advanced.config_file"))
        .control(buttons)
        .build(ui, theme)?;
    let import = Button::new(tr("advanced.import")).build(
        ui,
        theme,
        "import-config",
        Message::ImportConfig,
    )?;
    let export = Button::new(tr("advanced.export")).build(
        ui,
        theme,
        "export-config",
        Message::ExportConfig,
    )?;
    let transfer = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &[import, export],
    )?;
    let layer_core = Checkbox::new(
        page.settings.backup_layers[0],
        tr("advanced.backup_layer_core"),
    )
    .build(ui, theme, "backup-layer-core", Message::ToggleBackupLayer(0))?;
    let layer_personal = Checkbox::new(
        page.settings.backup_layers[1],
        tr("advanced.backup_layer_personal"),
    )
    .build(
        ui,
        theme,
        "backup-layer-personal",
        Message::ToggleBackupLayer(1),
    )?;
    let layer_resources = Checkbox::new(
        page.settings.backup_layers[2],
        tr("advanced.backup_layer_resources"),
    )
    .build(
        ui,
        theme,
        "backup-layer-resources",
        Message::ToggleBackupLayer(2),
    )?;
    let env_note = paragraph(
        ui,
        theme,
        tr("advanced.backup_env_excluded"),
        Some(theme.colors.secondary),
    )?;
    let layers_group = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Column,
            gap: page.gap(6.0),
            ..Style::default()
        },
        Visual::Group,
        &[layer_core, layer_personal, layer_resources, env_note],
    )?;
    let transfer = with_notice(
        ui,
        page,
        SettingRow::new(tr("advanced.transfer"))
            .detail(tr("advanced.transfer_info"))
            .info(tr("advanced.transfer_info"))
            .stacked()
            .control(transfer)
            .below(layers_group),
        "config-transfer",
    )?;
    let snap_now = Button::new(tr("advanced.backup_snapshot_now")).build(
        ui,
        theme,
        "create-backup-snapshot",
        Message::CreateBackupSnapshot,
    )?;
    let snap_restore = Button::new(tr("advanced.backup_snapshot_restore"))
        .disabled(page.settings.backup_snapshots.is_empty())
        .build(
            ui,
            theme,
            "restore-backup-snapshot",
            Message::RestoreBackupSnapshot,
        )?;
    let snap_labels: Vec<String> = if page.settings.backup_snapshots.is_empty() {
        vec![tr("advanced.backup_snapshot_empty").to_owned()]
    } else {
        page.settings
            .backup_snapshots
            .iter()
            .map(|s| s.label.clone())
            .collect()
    };
    let snap_refs: Vec<&str> = snap_labels.iter().map(String::as_str).collect();
    let snap_idx = page
        .settings
        .backup_selected
        .min(snap_refs.len().saturating_sub(1));
    let snap_select = dropdown(
        ui,
        page,
        "backup-snapshot",
        (&snap_refs, snap_idx),
        page.settings.backup_snapshots.is_empty(),
        Message::SelectBackupSnapshot,
    )?;
    let snap_controls = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            flex_wrap: bamboo_slip::taffy::FlexWrap::Wrap,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &[snap_now, snap_select, snap_restore],
    )?;
    let snapshots_row = SettingRow::new(tr("advanced.backup_snapshot_select"))
        .stacked()
        .control(snap_controls)
        .build(ui, theme)?;
    out.push(section_title(ui, theme, tr("advanced.section_config"))?);
    out.push(group(ui, theme, &[row, transfer, snapshots_row])?);

    // WebDAV 云同步（设定 + 短语 + 自造词 + 手动排序 + 符号表；密码独立存本地 .env）
    let webdav = &page.settings.config.webdav;
    let has_pwd = page.settings.has_webdav_password;
    let busy = page.settings.webdav.running();
    let dav_url = webdav_field(
        ui,
        page,
        FieldId::WebDavUrl,
        tr("advanced.webdav_url"),
        Some(tr("advanced.webdav_url_info")),
        "https://dav.jianguoyun.com/dav/yima/",
    )?;
    let dav_user = webdav_field(
        ui,
        page,
        FieldId::WebDavUsername,
        tr("advanced.webdav_username"),
        None,
        tr("advanced.webdav_username_ph"),
    )?;
    let dav_pass = webdav_field(
        ui,
        page,
        FieldId::WebDavPassword,
        tr("advanced.webdav_password"),
        Some(tr("advanced.webdav_password_info")),
        if has_pwd {
            tr("advanced.webdav_password_saved")
        } else {
            tr("advanced.webdav_password_prompt")
        },
    )?;
    let dav_auto = toggle_info(
        ui,
        page,
        tr("advanced.webdav_auto_sync"),
        Some(tr("advanced.webdav_auto_sync_info")),
        ("webdav", "auto_sync"),
        webdav.auto_sync,
        false,
    )?;
    let dav_interval_mins = webdav.effective_interval_minutes().min(240);
    let dav_interval_label =
        tr_args("advanced.webdav_interval_mins", &[("n", &dav_interval_mins)]);
    let dav_interval = SettingRow::new(tr("advanced.webdav_interval"))
        .info(tr("advanced.webdav_interval_info"))
        .control(
            bamboo_slip::Stepper::new(&dav_interval_label)
                .limits(dav_interval_mins > 5, dav_interval_mins < 240)
                .disabled(!webdav.auto_sync || busy)
                .build(
                    ui,
                    theme,
                    "webdav-interval",
                    Message::set(
                        "webdav",
                        "interval_minutes",
                        dav_interval_mins.saturating_sub(5).max(5) as i64,
                    ),
                    Message::set(
                        "webdav",
                        "interval_minutes",
                        (dav_interval_mins + 5).min(240) as i64,
                    ),
                )?,
        )
        .build(ui, theme)?;
    let dav_words = toggle_info(
        ui,
        page,
        tr("advanced.sync_user_words"),
        None,
        ("webdav", "sync_user_words"),
        webdav.sync_user_words,
        busy,
    )?;
    let dav_frequency = toggle_info(
        ui,
        page,
        tr("advanced.sync_frequency"),
        None,
        ("webdav", "sync_frequency"),
        webdav.sync_frequency,
        busy,
    )?;
    let dav_scenes = toggle_info(
        ui,
        page,
        tr("advanced.sync_scenes"),
        None,
        ("webdav", "sync_scenes"),
        webdav.sync_scenes,
        busy,
    )?;
    let btn_test = Button::new(tr("advanced.webdav_test")).disabled(busy).build(
        ui,
        theme,
        "webdav-test",
        Message::WebDav(WebDavAction::Test),
    )?;
    let btn_upload = Button::new(tr("advanced.webdav_upload")).disabled(busy).build(
        ui,
        theme,
        "webdav-upload",
        Message::WebDav(WebDavAction::Upload),
    )?;
    let btn_pull = Button::new(tr("advanced.webdav_pull")).disabled(busy).build(
        ui,
        theme,
        "webdav-pull",
        Message::WebDav(WebDavAction::Pull),
    )?;
    let btn_sync = Button::new(tr("advanced.webdav_sync"))
        .primary()
        .disabled(busy)
        .build(
            ui,
            theme,
            "webdav-sync",
            Message::WebDav(WebDavAction::Sync),
        )?;
    let btn_clear = crate::view::parts::actions::clear_button(
        ui,
        page,
        crate::message::ClearTarget::WebDav,
    )?;
    let dav_btns = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &[btn_test, btn_upload, btn_pull, btn_sync, btn_clear],
    )?;
    let dav_actions = with_notice(
        ui,
        page,
        SettingRow::new(tr("advanced.webdav_actions"))
            .info(tr("advanced.webdav_actions_info"))
            .control(dav_btns),
        "webdav",
    )?;
    out.push(section_title(ui, theme, tr("advanced.webdav_section"))?);
    out.push(group(
        ui,
        theme,
        &[
            dav_url,
            dav_user,
            dav_pass,
            dav_auto,
            dav_interval,
            dav_words,
            dav_frequency,
            dav_scenes,
            dav_actions,
        ],
    )?);

    let verbose = general.log_level == LogLevel::Debug;
    let next = if verbose {
        LogLevel::Info
    } else {
        LogLevel::Debug
    };
    let switch = switch(page, verbose).build(
        ui,
        theme,
        "verbose-log",
        Message::set("general", "log_level", next.key()),
    )?;
    let buttons = actions(
        ui,
        page,
        &[
            (tr("advanced.open_log_dir"), Action::OpenLogDir),
            (tr("advanced.export_logs"), Action::ExportLogs),
        ],
    )?;
    let rows = vec![
        SettingRow::new(tr("advanced.verbose_log"))
            .info(tr("advanced.verbose_log_info"))
            .control(switch)
            .build(ui, theme)?,
        with_notice(
            ui,
            page,
            SettingRow::new(tr("advanced.log_files")).control(buttons),
            "logs",
        )?,
    ];
    out.push(section_title(ui, theme, tr("advanced.section_logs"))?);
    out.push(group(ui, theme, &rows)?);

    let armed = page.settings.armed == Some(Action::ClearInputLog);
    let mut clear = Button::new(if armed {
        tr("advanced.clear_confirm")
    } else {
        tr("advanced.clear")
    });
    if armed {
        clear = clear.primary();
    }
    let clear = clear.build(
        ui,
        theme,
        "clear-input-log",
        Message::Run(Action::ClearInputLog),
    )?;
    let rows = vec![
        toggle_info(
            ui,
            page,
            tr("advanced.input_log"),
            Some(tr("advanced.input_log_info")),
            ("general", "input_log"),
            general.input_log,
            false,
        )?,
        with_notice(
            ui,
            page,
            SettingRow::new(tr("advanced.clear_input_log")).control(clear),
            "input-log",
        )?,
    ];
    out.push(section_title(ui, theme, tr("advanced.section_input_log"))?);
    out.push(group(ui, theme, &rows)?);

    if cfg!(windows) && yima_platform::dirs::portable_root().is_some() {
        let portable_buttons = actions(
            ui,
            page,
            &[
                (tr("advanced.start_server"), Action::StartPortableServer),
                (tr("advanced.register_portable"), Action::RegisterPortable),
                (
                    tr("advanced.unregister_portable"),
                    Action::UnregisterPortable,
                ),
            ],
        )?;
        let portable_row = with_notice(
            ui,
            page,
            SettingRow::new(tr("advanced.portable_service"))
                .info(tr("advanced.portable_service_info"))
                .control(portable_buttons),
            "portable",
        )?;
        out.push(section_title(ui, theme, tr("advanced.section_portable"))?);
        out.push(group(ui, theme, &[portable_row])?);
    }
    Ok(out)
}

fn webdav_field(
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
        .secret(id == FieldId::WebDavPassword)
        .width(260.0)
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
