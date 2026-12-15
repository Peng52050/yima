//! 「高级」页：配置文件与数据目录、设置的导入导出，日志，输入日志。

use bamboo_slip::taffy::{FlexDirection, NodeId, Style};
use bamboo_slip::{Button, RenderError, SettingRow, TextField, Ui, Visual, group, section_title};
use yima_download::webdav::WebDavAction;
use yima_platform::LogLevel;

use crate::i18n::tr;
use crate::message::{FieldId, Message};
use crate::system::action::Action;
use crate::view::Page;
use crate::view::parts::actions::{actions, with_notice};
use crate::view::parts::controls::{switch, toggle_info};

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
    let transfer = with_notice(
        ui,
        page,
        SettingRow::new(tr("advanced.transfer"))
            .detail(tr("advanced.transfer_info"))
            .info(tr("advanced.transfer_info"))
            .stacked()
            .control(transfer),
        "config-transfer",
    )?;
    out.push(section_title(ui, theme, tr("advanced.section_config"))?);
    out.push(group(ui, theme, &[row, transfer])?);

    // WebDAV 云同步（设定 + 短语 + 自造词 + 手动排序 + 符号表；密码独立存本地 .env）
    let webdav = &page.settings.config.webdav;
    let has_pwd = crate::system::paths::user_dir()
        .as_deref()
        .and_then(yima_platform::load_webdav_password)
        .is_some();
    let busy = page.settings.webdav.running();
    let dav_url = webdav_field(
        ui,
        page,
        FieldId::WebDavUrl,
        "WebDAV 目录地址",
        Some("例如坚果云 https://dav.jianguoyun.com/dav/yima/（回车保存）"),
        "https://dav.jianguoyun.com/dav/yima/",
    )?;
    let dav_user = webdav_field(
        ui,
        page,
        FieldId::WebDavUsername,
        "用户名",
        None,
        "账号 / 邮箱",
    )?;
    let dav_pass = webdav_field(
        ui,
        page,
        FieldId::WebDavPassword,
        "密码 / 应用授权码",
        Some("仅保存在本地 user\\.env，不写入 config.toml 也不会上传云端"),
        if has_pwd {
            "已保存（输入新密码可覆盖）"
        } else {
            "输入密码或应用授权码后回车"
        },
    )?;
    let dav_auto = toggle_info(
        ui,
        page,
        "定时自动双向同步",
        Some("后台只同步界面偏好和下方明确授权的数据"),
        ("webdav", "auto_sync"),
        webdav.auto_sync,
        false,
    )?;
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
    let btn_test = Button::new("测试连接").disabled(busy).build(
        ui,
        theme,
        "webdav-test",
        Message::WebDav(WebDavAction::Test),
    )?;
    let btn_upload = Button::new("立即上传").disabled(busy).build(
        ui,
        theme,
        "webdav-upload",
        Message::WebDav(WebDavAction::Upload),
    )?;
    let btn_pull = Button::new("立即拉取").disabled(busy).build(
        ui,
        theme,
        "webdav-pull",
        Message::WebDav(WebDavAction::Pull),
    )?;
    let btn_sync = Button::new("双向同步").primary().disabled(busy).build(
        ui,
        theme,
        "webdav-sync",
        Message::WebDav(WebDavAction::Sync),
    )?;
    let dav_btns = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &[btn_test, btn_upload, btn_pull, btn_sync],
    )?;
    let dav_actions = with_notice(
        ui,
        page,
        SettingRow::new("同步操作")
            .info("拉取会备份被修改的配置；旧远端配置保留，不自动迁移")
            .control(dav_btns),
        "webdav",
    )?;
    out.push(section_title(ui, theme, "WebDAV 云同步")?);
    out.push(group(
        ui,
        theme,
        &[
            dav_url,
            dav_user,
            dav_pass,
            dav_auto,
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
