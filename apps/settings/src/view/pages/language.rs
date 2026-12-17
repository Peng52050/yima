//! 「中英文」页：英文模式（开关、切换键、默认英文与按应用记住、英文候选、Shift + 字母），标点与中西文空格，悬浮状态条。

use bamboo_slip::taffy::{FlexDirection, NodeId, Style};
use bamboo_slip::{
    Branch, Button, Checkbox, RenderError, SettingRow, TextField, Ui, Visual, group, section_title,
};
use yima_platform::{DEFAULT_ENGLISH_CANDIDATES_ON, ShiftLetter, SwitchKey, ThirdInputMethod};

use crate::i18n::{tr, tr_args};
use crate::message::{FieldId, Message, Popup};
use crate::shortcut::Shortcut;
use crate::support::{Feature, Platform};
use crate::view::Page;
use crate::view::parts::actions::with_notice;
use crate::view::parts::branch::{branch, nested};
use crate::view::parts::controls::{choice, percent_slider, select, switch, toggle, toggle_info};
use crate::view::parts::menus::third_input_label;

/// 全角 / 半角两档，配置里是布尔。
const WIDTHS: [bool; 2] = [true, false];

/// 「保持半角的符号」输入框的宽度（点）：放得下十来个符号。
const SYMBOLS_WIDTH: f32 = 120.0;

pub fn language(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let config = &page.settings.config;
    let general = &config.general;
    let mut out = Vec::new();

    let english_mode = toggle_info(
        ui,
        page,
        tr("language.english_mode"),
        Some(tr("language.english_mode_info")),
        ("general", "english_mode"),
        general.english_mode,
        false,
    )?;
    let mut rows = vec![branch(ui, page, "english-mode", english_mode, |ui| {
        english_mode_children(ui, page)
    })?];
    let third = general.double_shift_input;
    let third_names: Vec<&str> = ThirdInputMethod::ALL
        .iter()
        .map(|method| third_input_label(*method))
        .collect();
    let third_input = select(
        ui,
        page,
        Popup::ThirdInput,
        (third_input_label(third), &third_names),
        140.0,
        false,
    )?;
    rows.push(Branch::leaf(
        SettingRow::new(tr("language.double_shift_input"))
            .control(third_input)
            .build(ui, theme)?,
    ));
    let shift = choice(
        ui,
        page,
        "shift-letter",
        &ShiftLetter::ALL,
        general.shift_letter,
        ShiftLetter::label,
        |value| Message::set("general", "shift_letter", value.key()),
    )?;
    rows.push(Branch::leaf(
        SettingRow::new(tr("language.shift_letter"))
            .info(tr("language.shift_letter_info"))
            .control(shift)
            .build(ui, theme)?,
    ));
    out.push(section_title(ui, theme, tr("language.section_english"))?);
    out.push(nested(ui, page, rows)?);

    let windows_symbols = Platform::CURRENT == Platform::Windows;
    out.push(section_title(
        ui,
        theme,
        tr(if windows_symbols {
            "language.symbols_combined"
        } else {
            "language.section_punctuation"
        }),
    )?);
    if windows_symbols {
        out.push(section_title(ui, theme, tr("language.symbols_direct"))?);
    }

    let chinese = choice(
        ui,
        page,
        "full-width",
        &WIDTHS,
        general.full_width_punctuation,
        width_label,
        |value| Message::set("general", "full_width_punctuation", value),
    )?;
    let mut rows = vec![Branch::leaf(
        SettingRow::new(tr("language.chinese_punctuation"))
            .control(chinese)
            .build(ui, theme)?,
    )];
    if Feature::EnglishPunctuation.here() {
        let english = choice(
            ui,
            page,
            "english-full-width",
            &[false, true],
            general.english_full_width_punctuation,
            width_label,
            |value| Message::set("general", "english_full_width_punctuation", value),
        )?;
        rows.push(Branch::leaf(
            SettingRow::new(tr("language.english_punctuation"))
                .control(english)
                .build(ui, theme)?,
        ));
    }
    rows.push(Branch::leaf(half_width_symbols(ui, page)?));
    rows.push(Branch::leaf(toggle_info(
        ui,
        page,
        tr("language.punct_commits"),
        Some(tr("language.punct_commits_info")),
        ("general", "punct_commits"),
        general.punct_commits,
        false,
    )?));
    if Feature::PairPunctuation.here() {
        let pair = toggle_info(
            ui,
            page,
            tr("language.pair_punctuation"),
            Some(tr("language.pair_punctuation_info")),
            ("general", "pair_punctuation"),
            general.pair_punctuation,
            false,
        )?;
        rows.push(branch(ui, page, "pair", pair, |ui| {
            let mut sub = vec![toggle_info(
                ui,
                page,
                tr("language.english_pair_punctuation"),
                Some(tr("language.english_pair_punctuation_info")),
                ("general", "english_pair_punctuation"),
                general.english_pair_punctuation,
                !general.pair_punctuation,
            )?];
            for (fid, title, info, ph) in [
                (
                    FieldId::PairDisabled,
                    tr("language.pair_disabled"),
                    tr("language.pair_disabled_info"),
                    "( [",
                ),
                (
                    FieldId::PairCustom,
                    tr("language.pair_custom"),
                    tr("language.pair_custom_info"),
                    "《|》 「|」",
                ),
            ] {
                if let Some(edit) = page.settings.fields.get(&fid) {
                    let input = TextField::new(edit)
                        .placeholder(ph)
                        .width(180.0)
                        .build(
                            ui,
                            theme,
                            ("field", fid),
                            move |edit| Message::Edit(fid, edit),
                            Some(Message::Commit(fid)),
                            Some(Message::Cancel(fid)),
                        )?;
                    sub.push(SettingRow::new(title).info(info).control(input).build(ui, theme)?);
                }
            }
            Ok(sub)
        })?);
        for row in punctuation_editor(ui, page, windows_symbols)? {
            rows.push(Branch::leaf(row));
        }
    }
    if Feature::AutoSpace.here() {
        rows.push(Branch::leaf(toggle_info(
            ui,
            page,
            tr("language.auto_space"),
            Some(tr("language.auto_space_info")),
            ("general", "auto_space"),
            general.auto_space,
            false,
        )?));
    }
    out.push(nested(ui, page, rows)?);
    if windows_symbols {
        out.push(section_title(ui, theme, tr("language.symbols_guide"))?);
        let guide = symbol_guide_rows(ui, page)?;
        out.push(nested(ui, page, guide)?);
        out.push(section_title(ui, theme, tr("language.semicolon_guide_title"))?);
        let semicolon = semicolon_guide_rows(ui, page)?;
        out.push(nested(ui, page, semicolon)?);
    }

    if Feature::StatusBar.here() {
        let status = toggle(
            ui,
            page,
            tr("language.status_bar"),
            ("status_bar", "enabled"),
            config.status_bar.enabled,
        )?;
        let rows = vec![branch(ui, page, "status-bar", status, |ui| {
            Ok(vec![percent_slider(
                ui,
                page,
                (tr("language.status_bar_size"), ("status_bar", "size")),
                config.status_bar.size(),
                (60.0, 150.0),
                !config.status_bar.enabled,
            )?])
        })?];
        out.push(section_title(ui, theme, tr("language.section_status_bar"))?);
        out.push(nested(ui, page, rows)?);
    }
    if Feature::MenubarIndicator.here() {
        let indicator = toggle_info(
            ui,
            page,
            tr("language.menubar_indicator"),
            Some(tr("language.menubar_indicator_info")),
            ("general", "menubar_indicator"),
            general.menubar_indicator,
            false,
        )?;
        out.push(section_title(ui, theme, tr("language.section_menubar"))?);
        out.push(group(ui, theme, &[indicator])?);
    }
    Ok(out)
}

fn punctuation_editor(
    ui: &mut Ui<Message>,
    page: &Page,
    combined: bool,
) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let open = Button::new(tr("language.rime_open")).build(
        ui,
        theme,
        "rime-punctuation-open",
        Message::OpenRimePunctuation,
    )?;
    let clear_rime = crate::view::parts::actions::clear_button(
        ui,
        page,
        crate::message::ClearTarget::RimePunctuation,
    )?;
    let rime_controls = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &[open, clear_rime],
    )?;
    let mut content = vec![with_notice(
        ui,
        page,
        SettingRow::new(tr("language.rime_heading"))
            .detail(tr("language.rime_info"))
            .stacked()
            .control(rime_controls),
        "rime-punctuation",
    )?];
    if let Some(edit) = &page.settings.rime_punctuation_editor {
        content.push(
            TextField::new(edit)
                .placeholder("full_shape:")
                .rows(6)
                .max_rows(12)
                .build(
                    ui,
                    theme,
                    "rime-punctuation-editor",
                    Message::EditRimePunctuation,
                    None,
                    Some(Message::CloseRimePunctuation),
                )?,
        );
        let mut buttons = Vec::new();
        if !combined {
            buttons.push(Button::new(tr("language.rime_choose")).build(
                ui,
                theme,
                "rime-punctuation-browse",
                Message::ChooseRimePunctuation,
            )?);
        }
        buttons.push(Button::new(tr("language.rime_save")).build(
            ui,
            theme,
            "rime-punctuation-save",
            Message::SaveRimePunctuation,
        )?);
        buttons.push(Button::new(tr("language.rime_close")).build(
            ui,
            theme,
            "rime-punctuation-close",
            Message::CloseRimePunctuation,
        )?);
        content.push(bamboo_slip::paragraph(
            ui,
            theme,
            tr(if combined {
                "language.symbols_paste_info"
            } else {
                "language.rime_choose_info"
            }),
            None,
        )?);
        content.push(bamboo_slip::toolbar(ui, theme, &buttons)?);
    }
    Ok(content)
}

fn symbol_guide_rows(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<Branch>, RenderError> {
    let theme = &page.theme;
    let sym_on = page.settings.config.general.symbol_guide_key().is_some();
    let toggle = switch(page, sym_on).build(
        ui,
        theme,
        "symbol-guide-toggle",
        Message::set("general", "symbol_guide_key", if sym_on { "" } else { "/" }),
    )?;
    let toggle = SettingRow::new(tr("language.symbols_guide_toggle"))
        .info(tr("language.symbols_guide_info"))
        .control(toggle)
        .build(ui, theme)?;
    let scheme_import = Button::new(tr("input.symbol_import")).build(
        ui,
        theme,
        "import-scheme-symbols",
        Message::ImportSchemeSymbols,
    )?;
    let scope = page.settings.config.shortcode_scope();
    let scheme_help = crate::i18n::tr_args("language.symbols_scheme_help", &[("scope", &scope)]);
    let global_import = Button::new(tr("input.symbol_import")).build(
        ui,
        theme,
        "import-symbols",
        Message::ImportSymbols,
    )?;
    let global_row = with_notice(
        ui,
        page,
        SettingRow::new(tr("language.symbols_import_title"))
            .detail(tr("language.symbols_import_help"))
            .stacked()
            .control(global_import),
        "symbol_guide",
    )?;
    let scheme_row = with_notice(
        ui,
        page,
        SettingRow::new(tr("language.symbols_scheme_import"))
            .detail(&scheme_help)
            .stacked()
            .control(scheme_import),
        "symbol_scheme",
    )?;
    let check = Button::new(tr("input.symbol_check")).build(
        ui,
        theme,
        "check-symbols",
        Message::CheckSymbols,
    )?;
    let restore = Button::new(tr("input.symbol_restore")).build(
        ui,
        theme,
        "restore-symbols",
        Message::RestoreSymbols,
    )?;
    let clear_symbols = crate::view::parts::actions::clear_button(
        ui,
        page,
        crate::message::ClearTarget::SymbolGuide,
    )?;
    let mut symbol_children = vec![
        Branch::leaf(toggle),
        Branch::leaf(global_row),
        Branch::leaf(scheme_row),
    ];
    if let Some(schemes) = crate::system::paths::user_dir().map(|d| d.join("schemes")) {
        let status = yima_core::symbol_guide_status(&schemes, &scope);
        let source_text = if let Some(path) = status.scheme_path.as_ref().or(status.active_path.as_ref()) {
            let p = path.display().to_string();
            tr_args(
                "language.symbols_source_path",
                &[("path", &p), ("count", &status.entry_count)],
            )
        } else {
            tr_args(
                "language.symbols_source_builtin",
                &[("count", &status.entry_count)],
            )
        };
        symbol_children.push(Branch::leaf(bamboo_slip::paragraph(
            ui,
            theme,
            &source_text,
            Some(theme.colors.secondary),
        )?));
    }
    symbol_children.push(Branch::leaf(super::shortcuts::recorder(
        ui,
        page,
        Shortcut::SymbolGuideKey,
        Some(tr("language.symbols_guide_key_info")),
        !sym_on,
    )?));
    if let Some(conflict_key) = yima_platform::gather_symbol_guide_conflict(&page.settings.config) {
        symbol_children.push(Branch::leaf(bamboo_slip::paragraph(
            ui,
            theme,
            &tr_args("input.gather_symbol_conflict", &[("key", &conflict_key)]),
            Some(theme.colors.accent),
        )?));
    }
    symbol_children.extend([
        Branch::leaf(
            SettingRow::new(tr("input.symbol_check"))
                .info(tr("input.symbol_check_info"))
                .control(check)
                .build(ui, theme)?,
        ),
        Branch::leaf(
            SettingRow::new(tr("input.symbol_restore"))
                .info(tr("input.symbol_restore_info"))
                .control(restore)
                .build(ui, theme)?,
        ),
        Branch::leaf(
            SettingRow::new(tr("language.symbols_clear"))
                .control(clear_symbols)
                .build(ui, theme)?,
        ),
    ]);
    Ok(symbol_children)
}

fn semicolon_guide_rows(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<Branch>, RenderError> {
    let theme = &page.theme;
    let scope = page.settings.config.shortcode_scope();
    let status = crate::system::paths::user_dir()
        .map(|d| yima_core::semicolon_status(&d.join("schemes"), &scope));
    let (global_count, scheme_count, merged_count, has_global_bak, has_scheme_bak) =
        status.as_ref().map_or((0, 0, 0, false, false), |s| {
            (
                s.global_count,
                s.scheme_count,
                s.merged_count,
                s.has_global_backup,
                s.has_scheme_backup,
            )
        });
    let summary = tr_args(
        "language.semicolon_status",
        &[
            ("global", &global_count),
            ("scope", &scope),
            ("scheme", &scheme_count),
            ("merged", &merged_count),
        ],
    );
    let import_global = Button::new(tr("language.semicolon_import_global")).build(
        ui,
        theme,
        "import-semicolon-global",
        Message::ImportSemicolon { global: true },
    )?;
    let import_scheme = Button::new(tr("language.semicolon_import_scheme")).build(
        ui,
        theme,
        "import-semicolon-scheme",
        Message::ImportSemicolon { global: false },
    )?;
    let mut actions = vec![import_global, import_scheme];
    if has_global_bak {
        actions.push(Button::new(tr("language.semicolon_restore_global")).build(
            ui,
            theme,
            "restore-semicolon-global",
            Message::RestoreSemicolon { global: true },
        )?);
    }
    if has_scheme_bak {
        actions.push(Button::new(tr("language.semicolon_restore_scheme")).build(
            ui,
            theme,
            "restore-semicolon-scheme",
            Message::RestoreSemicolon { global: false },
        )?);
    }
    let controls = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            flex_wrap: bamboo_slip::taffy::FlexWrap::Wrap,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &actions,
    )?;
    let mut rows = vec![Branch::leaf(with_notice(
        ui,
        page,
        SettingRow::new(tr("language.semicolon_guide_title"))
            .detail(&format!("{}\n{summary}", tr("language.semicolon_guide_info")))
            .stacked()
            .control(controls),
        "semicolon-guide",
    )?)];
    if let Some((_, _, count)) = &page.settings.semicolon_split_shortcodes {
        let split_btn =
            Button::new(&tr_args("language.semicolon_split_shortcodes", &[("n", count)])).build(
                ui,
                theme,
                "import-semicolon-split-shortcodes",
                Message::ImportSemicolonShortcodesSplit,
            )?;
        rows.push(Branch::leaf(
            SettingRow::new(tr("shortcodes.title"))
                .control(split_btn)
                .build(ui, theme)?,
        ));
    }
    let clear_global = crate::view::parts::actions::clear_button(
        ui,
        page,
        crate::message::ClearTarget::SemicolonGlobal,
    )?;
    let clear_scheme = crate::view::parts::actions::clear_button(
        ui,
        page,
        crate::message::ClearTarget::SemicolonScheme,
    )?;
    rows.push(Branch::leaf(
        SettingRow::new(tr("language.semicolon_clear_global"))
            .control(clear_global)
            .build(ui, theme)?,
    ));
    rows.push(Branch::leaf(
        SettingRow::new(tr("language.semicolon_clear_scheme"))
            .control(clear_scheme)
            .build(ui, theme)?,
    ));
    Ok(rows)
}

/// 「英文模式」开关下面的细项：切换键、默认英文与按应用记、英文模式也给候选（下面挂「只在写字的应用里给」）。
fn english_mode_children(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let config = &page.settings.config;
    let general = &config.general;
    let mut rows = Vec::new();
    if Feature::SwitchKeys.here() {
        rows.push(switch_keys(ui, page)?);
    }
    let requires_shift = Platform::CURRENT.mode_policy_requires_shift();
    let mode_policy_disabled =
        !general.english_mode || (requires_shift && !config.shortcut.switch_mode.shift);
    if Feature::DefaultEnglish.here() {
        rows.push(toggle_info(
            ui,
            page,
            tr("language.default_english"),
            Some(if requires_shift {
                tr("language.default_english_info_shift")
            } else if Feature::RememberModePerApp.here() {
                tr("language.default_english_info")
            } else {
                tr("language.default_english_info_new_window")
            }),
            ("general", "default_english"),
            general.default_english,
            mode_policy_disabled,
        )?);
    }
    if Feature::RememberModePerApp.here() {
        rows.push(toggle_info(
            ui,
            page,
            tr("language.remember_per_app"),
            Some(if requires_shift {
                tr("language.remember_per_app_info_shift")
            } else {
                tr("language.remember_per_app_info")
            }),
            ("general", "remember_mode_per_app"),
            general.remember_mode_per_app,
            mode_policy_disabled,
        )?);
    }
    let only_in_apps = !config.apps.english_candidates_everywhere();
    let apps = if only_in_apps {
        vec!["*".to_owned()]
    } else {
        DEFAULT_ENGLISH_CANDIDATES_ON
            .iter()
            .map(|&app| app.to_owned())
            .collect()
    };
    let only = Checkbox::new(only_in_apps, tr("language.english_only_in_apps"))
        .disabled(!general.english_candidates)
        .build(
            ui,
            theme,
            "english-only-in-apps",
            Message::SetList("apps", "english_candidates_on", apps),
        )?;
    let switch = switch(page, general.english_candidates).build(
        ui,
        theme,
        "english-candidates",
        Message::set("general", "english_candidates", !general.english_candidates),
    )?;
    rows.push(
        SettingRow::new(tr("language.english_candidates"))
            .info(tr("language.english_candidates_info"))
            .control(switch)
            .below(only)
            .build(ui, theme)?,
    );
    Ok(rows)
}

fn width_label(full: bool) -> &'static str {
    if full {
        tr("language.full_width")
    } else {
        tr("language.half_width")
    }
}

/// 中英切换键可以多选，一个都不勾就只剩按钮能切；最后一个是 Windows 自己的 Ctrl + Space，改的是系统设置。
/// macOS 只有单击 Shift 一项，勾上后 Caps Lock 只管大小写。
fn switch_keys(ui: &mut Ui<Message>, page: &Page) -> Result<NodeId, RenderError> {
    let keys = page.settings.config.shortcut.switch_mode;
    let combos = Feature::SwitchKeyCombos.here();
    let mut boxes = Vec::new();
    for key in SwitchKey::ALL {
        if !combos && key != SwitchKey::Shift {
            continue;
        }
        let on = keys.contains(key);
        let values = keys
            .with(key, !on)
            .config_values()
            .into_iter()
            .map(str::to_owned)
            .collect();
        boxes.push(Checkbox::new(on, key.label()).build(
            ui,
            &page.theme,
            ("switch-key", key.key()),
            Message::SetList("shortcut", "switch_mode", values),
        )?);
    }
    if Feature::SystemCtrlSpace.here() {
        let system = page.settings.ctrl_space;
        boxes.push(
            Checkbox::new(system, tr("language.system_ctrl_space")).build(
                ui,
                &page.theme,
                "switch-key-system",
                Message::SystemCtrlSpace(!system),
            )?,
        );
    }
    let column = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Column,
            align_items: bamboo_slip::taffy::AlignItems::FLEX_START,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &boxes,
    )?;
    with_notice(
        ui,
        page,
        // 能多选时不写说明（自明）；只有 Caps Lock 一项时说清它管什么
        if combos {
            SettingRow::new(tr("language.switch_keys"))
        } else {
            SettingRow::new(tr("language.switch_keys")).info(tr("language.switch_keys_caps"))
        }
        .control(column),
        "switch-keys",
    )
}

/// 中文标点开着也保持半角的符号（#893）：几个符号连写，失焦或回车存。
fn half_width_symbols(ui: &mut Ui<Message>, page: &Page) -> Result<NodeId, RenderError> {
    let id = FieldId::HalfWidthSymbols;
    let row = SettingRow::new(tr("language.half_width_symbols"))
        .info(tr("language.half_width_symbols_info"));
    let Some(edit) = page.settings.fields.get(&id) else {
        return row.build(ui, &page.theme);
    };
    let input = TextField::new(edit)
        .placeholder("`")
        .width(SYMBOLS_WIDTH)
        .build(
            ui,
            &page.theme,
            ("field", id),
            move |edit| Message::Edit(id, edit),
            Some(Message::Commit(id)),
            Some(Message::Cancel(id)),
        )?;
    row.control(input).build(ui, &page.theme)
}
