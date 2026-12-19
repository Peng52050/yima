//! 「输入」页：方案（拼音、双拼显示按键、形码），模糊音，辅码。

use bamboo_slip::taffy::LengthPercentage;
use bamboo_slip::taffy::{Dimension, FlexDirection, FlexWrap, NodeId, Rect, Size, Style};
use bamboo_slip::{
    Branch, Button, Checkbox, RenderError, Segmented, SettingRow, TextField, Ui, Visual, group,
    paragraph, section_title,
};
use yima_core::{CodeInputMode, EmptyCodeAction, FuzzyRules};
use yima_platform::{KeyHintMode, Scheme, code_schemes, code_tables};

use super::shortcuts;
use crate::i18n::{tr, tr_args};
use crate::library::Kind;
use crate::message::{FieldId, Message, Popup, ShortcodeImportChoice};
use crate::shortcut::Shortcut;
use crate::support::Feature;
use crate::view::Page;
use crate::view::parts::actions::with_notice;
use crate::view::parts::branch::{branch, nested};
use crate::view::parts::controls::{
    percent_slider, pick, select, switch, toggle_info, toggle_with,
};
use crate::view::parts::lists::{entry_row, import_row, with_actions};
use crate::view::parts::menus::{code_options, scheme_options};

/// 自定义模糊音输入框的宽：放得下三四条规则。
const FUZZY_CUSTOM_WIDTH: f32 = 220.0;

pub fn input(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let config = &page.settings.config;
    let general = &config.general;
    let mut out = Vec::new();

    let scheme = general.scheme();
    let options = scheme_options(page);
    let current = match general.custom_shuangpin() {
        // 配置里写的方案找不到（目录删了）时照写 id，引擎这时按全拼
        Some(id) => options.iter().find(|(_, key)| *key == id).map_or_else(
            || tr_args("input.missing", &[("id", &id)]),
            |(label, _)| label.clone(),
        ),
        None => options
            .iter()
            .find(|(_, key)| *key == scheme.key())
            .map_or_else(|| scheme.label().to_owned(), |(label, _)| label.clone()),
    };
    let names: Vec<&str> = options.iter().map(|(label, _)| label.as_str()).collect();
    let control = select(ui, page, Popup::Scheme, (&current, &names), 220.0, false)?;
    let pinyin = SettingRow::new(tr("input.pinyin"))
        .info(if Feature::Schemes.here() {
            tr("input.pinyin_info")
        } else {
            tr("input.pinyin_info_keys")
        })
        .control(control)
        .build(ui, theme)?;
    let show_builtin = general.show_builtin_schemes;
    let show_custom = general.show_custom_schemes;
    let custom_code_count = page
        .settings
        .library
        .code_schemes
        .iter()
        .filter(|e| !e.bundled)
        .count();
    let custom_count = custom_code_count
        + page.settings.library.shuangpin_schemes.len()
        + page.settings.library.aux_schemes.len();
    let builtin_cb = Checkbox::new(show_builtin, tr("input.scheme_builtin"))
        .disabled(show_builtin && !show_custom)
        .build(
            ui,
            theme,
            "scheme-filter-builtin",
            Message::set("general", "show_builtin_schemes", !show_builtin),
        )?;
    let custom_label = if custom_count > 0 {
        tr_args("input.scheme_custom_count", &[("count", &custom_count)])
    } else {
        tr("input.scheme_custom").to_owned()
    };
    let custom_cb = Checkbox::new(show_custom, &custom_label)
        .disabled(show_custom && !show_builtin)
        .build(
            ui,
            theme,
            "scheme-filter-custom",
            Message::set("general", "show_custom_schemes", !show_custom),
        )?;
    let open_dir_btn = Button::new(tr("dictionaries.scheme_open")).build(
        ui,
        theme,
        "open-schemes-dir",
        Message::OpenSchemesDir,
    )?;
    let apply_btn = Button::new(tr("input.scheme_reload")).build(
        ui,
        theme,
        "apply-reload-schemes",
        Message::ApplyAndReloadSchemes,
    )?;
    let filter_controls = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            align_items: bamboo_slip::taffy::AlignItems::CENTER,
            gap: page.gap(10.0),
            ..Style::default()
        },
        Visual::Group,
        &[builtin_cb, custom_cb, open_dir_btn, apply_btn],
    )?;
    let filter_row = with_notice(
        ui,
        page,
        SettingRow::new(tr("input.scheme_manage"))
            .detail(tr("input.scheme_manage_info"))
            .stacked()
            .control(filter_controls),
        "schemes_reload",
    )?;

    let schemes_dir_label = if general.schemes_dir.trim().is_empty() {
        tr("input.schemes_dir_default").to_owned()
    } else {
        general.schemes_dir.trim().to_owned()
    };
    let pick_schemes_btn = Button::new(tr("input.schemes_dir_pick")).build(
        ui,
        theme,
        "pick-schemes-dir",
        Message::PickSchemesDir,
    )?;
    let reset_schemes_btn = Button::new(tr("input.schemes_dir_reset"))
        .disabled(general.schemes_dir.trim().is_empty())
        .build(
            ui,
            theme,
            "clear-schemes-dir",
            Message::ClearSchemesDir,
        )?;
    let schemes_dir_controls = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &[pick_schemes_btn, reset_schemes_btn],
    )?;
    let schemes_dir_info = tr_args("input.schemes_dir_info", &[("dir", &schemes_dir_label)]);
    let schemes_dir_row = with_notice(
        ui,
        page,
        SettingRow::new(tr("input.schemes_dir"))
            .info(&schemes_dir_info)
            .stacked()
            .control(schemes_dir_controls),
        "schemes_dir",
    )?;

    let mut rows = vec![
        Branch::leaf(filter_row),
        Branch::leaf(schemes_dir_row),
    ];
    if crate::support::Platform::CURRENT == crate::support::Platform::Windows {
        let migrate = Button::new(tr("language.migrate_legacy_files")).build(
            ui,
            theme,
            "migrate-legacy-schemes",
            Message::MigrateLegacySchemes,
        )?;
        rows.push(Branch::leaf(with_notice(
            ui,
            page,
            SettingRow::new(tr("language.migrate_legacy_files")).control(migrate),
            "migrate-schemes",
        )?));
    }
    rows.push(if scheme.is_shuangpin() {
        branch(ui, page, "shuangpin", pinyin, |ui| shuangpin(ui, page))?
    } else {
        Branch::leaf(pinyin)
    });
    if Feature::Schemes.here() && custom_count > 0 {
        let head = SettingRow::new(&tr_args(
            "input.custom_discovered",
            &[("count", &custom_count)],
        ))
        .build(ui, theme)?;
        rows.push(branch(ui, page, "custom-discovered", head, |ui| {
            let active_code = general.code();
            let active_sp = general.custom_shuangpin();
            let mut custom_rows = Vec::new();
            for e in page
                .settings
                .library
                .code_schemes
                .iter()
                .filter(|e| !e.bundled)
            {
                let is_active = active_code.as_deref() == Some(e.id.as_str());
                let detail = format!("{} · {}", tr("input.custom_kind_code"), e.id);
                let btn = Button::new(tr(if is_active {
                    "input.custom_active"
                } else {
                    "input.custom_use"
                }))
                .disabled(is_active)
                .build(
                    ui,
                    theme,
                    ("activate-custom-code", e.id.clone()),
                    Message::ActivateCustomScheme {
                        id: e.id.clone(),
                        is_code: true,
                    },
                )?;
                custom_rows.push(
                    SettingRow::new(&e.label)
                        .detail(&detail)
                        .control(btn)
                        .build(ui, theme)?,
                );
            }
            let mut seen_phonetic = std::collections::HashSet::new();
            for e in &page.settings.library.shuangpin_schemes {
                seen_phonetic.insert(e.id.clone());
                let is_active = active_sp.as_deref() == Some(e.id.as_str());
                let detail = format!("{} · {}", tr("input.custom_kind_shuangpin"), e.id);
                let btn = Button::new(tr(if is_active {
                    "input.custom_active"
                } else {
                    "input.custom_use"
                }))
                .disabled(is_active)
                .build(
                    ui,
                    theme,
                    ("activate-custom-sp", e.id.clone()),
                    Message::ActivateCustomScheme {
                        id: e.id.clone(),
                        is_code: false,
                    },
                )?;
                custom_rows.push(
                    SettingRow::new(&e.label)
                        .detail(&detail)
                        .control(btn)
                        .build(ui, theme)?,
                );
            }
            for e in &page.settings.library.aux_schemes {
                if !seen_phonetic.insert(e.stem.clone()) {
                    continue;
                }
                let is_active = active_sp.as_deref() == Some(e.stem.as_str());
                let detail = format!("{} · {}", tr("input.custom_kind_rime"), e.stem);
                let btn = Button::new(tr(if is_active {
                    "input.custom_active"
                } else {
                    "input.custom_use"
                }))
                .disabled(is_active)
                .build(
                    ui,
                    theme,
                    ("activate-custom-rime", e.stem.clone()),
                    Message::ActivateCustomScheme {
                        id: e.stem.clone(),
                        is_code: false,
                    },
                )?;
                custom_rows.push(
                    SettingRow::new(&e.name)
                        .detail(&detail)
                        .control(btn)
                        .build(ui, theme)?,
                );
            }
            Ok(custom_rows)
        })?);
    }
    if Feature::Schemes.here() {
        let mut all_ids: Vec<(String, String, &'static str)> = vec![(
            "pinyin".to_owned(),
            "全拼".to_owned(),
            "内置拼音",
        )];
        for e in &page.settings.library.code_schemes {
            let kind = if e.bundled { "内置形码" } else { "自定义形码" };
            all_ids.push((format!("code:{}", e.id), e.label.clone(), kind));
        }
        for e in &page.settings.library.shuangpin_schemes {
            all_ids.push((e.id.clone(), e.label.clone(), "自定义双拼"));
        }
        let all_id_keys: Vec<String> = all_ids.iter().map(|(id, ..)| id.clone()).collect();
        let fav_count = general.favorite_schemes.len();
        let head_title = if fav_count > 0 {
            format!("方案启用与常用目录（已设 {fav_count} 个常用方案）")
        } else {
            "方案启用与常用目录（未设常用时状态栏右键显示全部已启用方案）".to_owned()
        };
        let head = SettingRow::new(&head_title).build(ui, theme)?;
        rows.push(branch(ui, page, "scheme-favorites", head, |ui| {
            let mut mgr_rows = Vec::new();
            for (id, label, kind) in &all_ids {
                let enabled = general.is_scheme_enabled(id);
                let favorite = general.is_scheme_favorite(id);
                let role = if !enabled {
                    "已停用"
                } else if favorite {
                    "常用方案（显示于状态栏右键切换）"
                } else {
                    "辅助方案（可用于辅码/反查，不占常用切换菜单）"
                };
                let detail = format!("{kind} · {role}");

                let mut next_enabled = if general.enabled_schemes.is_empty() {
                    all_id_keys.clone()
                } else {
                    general.enabled_schemes.clone()
                };
                if enabled {
                    next_enabled.retain(|x| x != id);
                } else if !next_enabled.iter().any(|x| x == id) {
                    next_enabled.push(id.clone());
                }
                let en_btn = Button::new(if enabled { "已启用" } else { "启用" }).build(
                    ui,
                    theme,
                    ("scheme-enable", id.clone()),
                    Message::SetList("general", "enabled_schemes", next_enabled),
                )?;

                let mut next_fav = general.favorite_schemes.clone();
                if favorite {
                    next_fav.retain(|x| x != id);
                } else {
                    next_fav.push(id.clone());
                }
                let fav_btn = Button::new(if favorite { "★ 常用" } else { "设为常用" })
                    .disabled(!enabled)
                    .build(
                        ui,
                        theme,
                        ("scheme-fav", id.clone()),
                        Message::SetList("general", "favorite_schemes", next_fav),
                    )?;

                let pair = ui.scene().node(
                    Style {
                        flex_direction: FlexDirection::Row,
                        gap: page.gap(8.0),
                        ..Style::default()
                    },
                    Visual::Group,
                    &[en_btn, fav_btn],
                )?;
                mgr_rows.push(
                    SettingRow::new(label)
                        .detail(&detail)
                        .control(pair)
                        .build(ui, theme)?,
                );
            }
            Ok(mgr_rows)
        })?);
    }
    if !page.settings.library.scheme_diagnostics.is_empty() {
        let diag_text = page
            .settings
            .library
            .scheme_diagnostics
            .iter()
            .map(|(folder, reason)| format!("{folder}: {reason}"))
            .collect::<Vec<_>>()
            .join("\n");
        rows.push(Branch::leaf(
            SettingRow::new(tr("input.scan_skipped_title"))
                .detail(&diag_text)
                .build(ui, theme)?,
        ));
    }
    // 零声母简写在全拼切分时生效；切换方案不限制修改设置。
    rows.push(Branch::leaf(toggle_info(
        ui,
        page,
        tr("input.zero_initial_abbreviation"),
        Some(tr("input.zero_initial_abbreviation_info")),
        ("general", "zero_initial_abbreviation"),
        general.zero_initial_abbreviation,
        false,
    )?));
    rows.push(Branch::leaf(toggle_info(
        ui,
        page,
        tr("input.hold_selections"),
        Some(tr("input.hold_selections_info")),
        ("general", "hold_selections"),
        general.hold_selections,
        false,
    )?));
    rows.push(Branch::leaf(toggle_info(
        ui,
        page,
        tr("input.letter_guide_runv"),
        Some(tr("input.letter_guide_runv_info")),
        ("general", "letter_guide_runv"),
        general.letter_guide_runv,
        false,
    )?));
    if Feature::SchemeShortcodes.here() {
        rows.push(Branch::leaf(paragraph(
            ui,
            theme,
            tr("dictionaries.priority_hint"),
            Some(theme.colors.secondary),
        )?));
        let busy = page.settings.shortcode_import_busy();
        let prompt = page.settings.shortcode_import_prompt();
        let import_scheme_sc = Button::new(tr(if busy {
            "shortcodes.import_working"
        } else {
            "shortcodes.import"
        }))
        .disabled(busy || prompt.is_some())
        .build(
            ui,
            theme,
            "import-shortcodes-scheme",
            Message::ImportShortcodes,
        )?;
        let scope_global = page.settings.shortcode_global;
        let current_scope = config.shortcode_scope();
        let current_name = page.settings.shortcode_name(&current_scope);
        let scope_labels = [
            tr("common.scope_global").to_owned(),
            tr_args("common.scope_scheme", &[("name", &current_name)]),
        ];
        let scope_refs: Vec<&str> = scope_labels.iter().map(String::as_str).collect();
        let scope_selector = Segmented::new(&scope_refs, usize::from(!scope_global)).build(
            ui,
            theme,
            "shortcode-scope-select",
            |idx| Message::ShortcodeScope(idx == 0),
        )?;
        let scope = if scope_global {
            yima_core::SYMBOLS_SHARED_DIR.to_owned()
        } else {
            current_scope
        };
        let name = page.settings.shortcode_name(&scope);
        let scope_info = tr_args("shortcodes.scope", &[("name", &name), ("id", &scope)]);
        let info = format!("{scope_info} {}", tr("shortcodes.import_help"));
        rows.push(Branch::leaf(
            SettingRow::new(tr("common.import_scope"))
                .control(scope_selector)
                .build(ui, theme)?,
        ));
        rows.push(Branch::leaf(with_notice(
            ui,
            page,
            SettingRow::new(tr("shortcodes.title"))
                .detail(&info)
                .stacked()
                .control(import_scheme_sc),
            "shortcodes",
        )?));
        if let Some((note, columns)) = prompt {
            use ShortcodeImportChoice::{Cancel, CodeFirst, Merge, Replace, WordFirst};
            let options = if columns {
                [
                    ("shortcodes.code_first", CodeFirst),
                    ("shortcodes.word_first", WordFirst),
                ]
            } else {
                [("shortcodes.merge", Merge), ("shortcodes.replace", Replace)]
            };
            let detail = paragraph(ui, theme, note, None)?;
            let buttons = options
                .into_iter()
                .chain([("shortcodes.cancel", Cancel)])
                .map(|(key, choice)| {
                    Button::new(tr(key)).build(
                        ui,
                        theme,
                        key,
                        Message::ShortcodeImportChoice(choice),
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            let buttons = ui.scene().node(
                Style {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    gap: page.gap(8.0),
                    ..Style::default()
                },
                Visual::Group,
                &buttons,
            )?;
            rows.push(Branch::leaf(group(ui, theme, &[detail, buttons])?));
        }
        let undo = Button::new(tr("shortcodes.undo"))
            .disabled(busy || prompt.is_some())
            .build(ui, theme, "undo-shortcodes", Message::UndoShortcodes)?;
        let clear_sc = crate::view::parts::actions::clear_button(
            ui,
            page,
            crate::message::ClearTarget::Shortcodes,
        )?;
        let sc_actions = ui.scene().node(
            Style {
                flex_direction: FlexDirection::Row,
                gap: page.gap(8.0),
                ..Style::default()
            },
            Visual::Group,
            &[undo, clear_sc],
        )?;
        rows.push(Branch::leaf(
            SettingRow::new(tr("shortcodes.backup"))
                .detail(tr("shortcodes.backup_help"))
                .control(sc_actions)
                .build(ui, theme)?,
        ));
        let pinned = config.shortcode_pinned();
        rows.push(Branch::leaf(
            SettingRow::new(tr("shortcodes.pin"))
                .info(tr("shortcodes.pin_info"))
                .control(switch(page, pinned).build(
                    ui,
                    theme,
                    "shortcodes-priority",
                    Message::ShortcodePriority(!pinned),
                )?)
                .build(ui, theme)?,
        ));
    }
    if Feature::Schemes.here() {
        rows.push(code(ui, page)?);
    }
    // 字根图只有 86 五笔有
    let roots = general.code().as_deref() == Some(code_schemes::WUBI86);
    if (scheme.is_shuangpin() || roots) && Feature::KeyHint.here() {
        rows.push(key_hint(ui, page)?);
    }
    out.push(section_title(ui, theme, tr("input.section_scheme"))?);
    out.push(nested(ui, page, rows)?);
    if Feature::Schemes.here()
        && let Some((scheme_id, _)) = page.settings.active_scheme_dir()
    {
        out.extend(custom_scheme_dicts(ui, page, &scheme_id)?);
    }
    if crate::support::Platform::CURRENT == crate::support::Platform::Windows {
        out.push(section_title(ui, theme, tr("language.semicolon_guide_title"))?);
        let semicolon = semicolon_guide_rows(ui, page)?;
        out.push(nested(ui, page, semicolon)?);
    }
    if Feature::AutoPhrase.here() {
        let auto_phrase = &config.auto_phrase;
        let enabled = toggle_info(
            ui,
            page,
            tr("input.auto_phrase"),
            Some(tr("input.auto_phrase_info")),
            ("auto_phrase", "enabled"),
            auto_phrase.enabled,
            false,
        )?;
        let labels: Vec<String> = (2..=10)
            .map(|n| tr_args("input.phrase_chars", &[("n", &n)]))
            .collect();
        let names: Vec<&str> = labels.iter().map(String::as_str).collect();
        let current = &labels[auto_phrase.max_chars.clamp(2, 10) - 2];
        let control = select(
            ui,
            page,
            Popup::AutoPhraseLength,
            (current, &names),
            120.0,
            !auto_phrase.enabled,
        )?;
        let length = SettingRow::new(tr("input.auto_phrase_length"))
            .info(tr("input.auto_phrase_length_info"))
            .control(control);
        let rows = vec![branch(ui, page, "auto-phrase", enabled, |ui| {
            Ok(vec![length.build(ui, theme)?])
        })?];
        out.push(section_title(ui, theme, tr("input.section_auto_phrase"))?);
        out.push(nested(ui, page, rows)?);
    }

    out.push(section_title(
        ui,
        theme,
        tr("input.section_pinyin_spelling"),
    )?);
    let import_rime_btn = Button::new(tr("input.import_rime_config_btn")).build(
        ui,
        theme,
        "import-rime-config",
        Message::ImportRimeConfig,
    )?;
    let clear_rime_btn = crate::view::parts::actions::clear_button(
        ui,
        page,
        crate::message::ClearTarget::RimeImported,
    )?;
    let mut rime_action_nodes = vec![import_rime_btn, clear_rime_btn];
    if page.settings.has_rime_backup() {
        rime_action_nodes.push(Button::new(tr("input.restore_rime_backup_btn")).build(
            ui,
            theme,
            "restore-rime-backup",
            Message::RestoreRimeBackup,
        )?);
    }
    let rime_controls = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &rime_action_nodes,
    )?;
    let mut rime_cards = vec![with_notice(
        ui,
        page,
        SettingRow::new(tr("input.import_rime_config"))
            .detail(tr("input.import_rime_config_info"))
            .stacked()
            .control(rime_controls),
        "rime-import",
    )?];
    if let Some(report) = &page.settings.rime_import {
        let mut links: Vec<(&str, crate::page_id::PageId, &'static str)> = Vec::new();
        if report.fuzzy_added > 0 {
            links.push((
                tr("input.rime_tag_fuzzy"),
                crate::page_id::PageId::Input,
                tr("input.fuzzy_custom"),
            ));
        }
        if report.tolerant_added > 0 {
            links.push((
                tr("input.rime_tag_tolerant"),
                crate::page_id::PageId::Input,
                tr("input.tolerant_spelling"),
            ));
        }
        if report.correction_added > 0 {
            links.push((
                tr("input.rime_tag_correction"),
                crate::page_id::PageId::Input,
                tr("input.spelling_correction"),
            ));
        }
        if report.super_abbrev_added > 0 {
            links.push((
                tr("input.super_abbreviation"),
                crate::page_id::PageId::Input,
                tr("input.super_abbreviation"),
            ));
        }
        if report.punctuation_count > 0 {
            links.push((
                tr("input.rime_tag_punctuation"),
                crate::page_id::PageId::Language,
                tr("language.rime_heading"),
            ));
        }
        if report.symbols_count > 0 {
            links.push((
                tr("input.rime_tag_symbols"),
                crate::page_id::PageId::Language,
                tr("language.symbols_import_title"),
            ));
        }
        if report.semicolon_added > 0 {
            links.push((
                tr("input.rime_tag_semicolon"),
                crate::page_id::PageId::Input,
                tr("language.semicolon_guide_title"),
            ));
        }
        if report.shortcodes_added > 0 {
            links.push((
                tr("input.rime_tag_shortcodes"),
                crate::page_id::PageId::Input,
                tr("shortcodes.title"),
            ));
        }
        if report.pairs_added > 0 {
            links.push((
                tr("input.rime_tag_pairs"),
                crate::page_id::PageId::Language,
                tr("language.pair_custom"),
            ));
        }
        if report.switches_applied > 0 {
            links.push((
                tr("input.rime_tag_switches"),
                crate::page_id::PageId::Language,
                tr("language.section_english"),
            ));
        }
        if report.page_size.is_some() {
            links.push((
                tr("input.rime_tag_page_size"),
                crate::page_id::PageId::Candidates,
                tr("candidates.page_size"),
            ));
        }
        if report.page_keys.is_some() {
            links.push((
                tr("input.rime_tag_page_keys"),
                crate::page_id::PageId::Shortcuts,
                tr("shortcuts.page_keys"),
            ));
        }
        if !links.is_empty() {
            let btns = links
                .iter()
                .map(|&(label, target_page, target_row)| {
                    Button::new(&tr_args("input.rime_view_btn", &[("label", &label)])).build(
                        ui,
                        theme,
                        ("rime-jump", label),
                        Message::PageAtRow(target_page, target_row),
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            let btn_row = ui.scene().node(
                Style {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    gap: page.gap(8.0),
                    ..Style::default()
                },
                Visual::Group,
                &btns,
            )?;
            let bak_note = report
                .backup_path
                .as_ref()
                .map(|p| {
                    let path = p.display().to_string();
                    tr_args("input.rime_backup_note", &[("path", &path)])
                })
                .unwrap_or_else(|| tr("input.rime_applied_note").to_owned());
            rime_cards.push(
                SettingRow::new(&bak_note)
                    .below(btn_row)
                    .build(ui, theme)?,
            );
        }
        if !report.companion_files.is_empty() {
            let files = report.companion_files.join(", ");
            rime_cards.push(paragraph(
                ui,
                theme,
                &tr_args("input.rime_companion_note", &[("files", &files)]),
                None,
            )?);
        }
        if !report.unmapped_hints.is_empty() {
            let hints = report.unmapped_hints.join("；");
            rime_cards.push(paragraph(
                ui,
                theme,
                &tr_args("input.rime_unmapped_note", &[("items", &hints)]),
                Some(theme.colors.secondary),
            )?);
        }
    }
    out.push(group(ui, theme, &rime_cards)?);

    let fuzzy_header = SettingRow::new(tr("input.section_fuzzy"))
        .detail(tr("input.fuzzy_note"))
        .build(ui, theme)?;
    let fuzzy = fuzzy(ui, page, scheme == Scheme::Off)?;
    let custom = fuzzy_custom(ui, page)?;
    out.push(group(ui, theme, &[fuzzy_header, fuzzy, custom])?);

    let pinyin_spelling = [
        toggle_info(
            ui,
            page,
            tr("input.super_abbreviation"),
            Some(tr("input.super_abbreviation_info")),
            ("general", "super_abbreviation"),
            general.super_abbreviation,
            false,
        )?,
        toggle_info(
            ui,
            page,
            tr("input.uv_equivalence"),
            Some(tr("input.uv_equivalence_info")),
            ("general", "uv_equivalence"),
            general.uv_equivalence,
            false,
        )?,
    ];
    out.push(group(ui, theme, &pinyin_spelling)?);
    let tolerant = toggle_info(
        ui,
        page,
        tr("input.tolerant_spelling"),
        Some(tr("input.tolerant_spelling_info")),
        ("general", "tolerant_spelling"),
        general.tolerant_spelling,
        false,
    )?;
    let mut tolerant_card = vec![tolerant];
    tolerant_card.extend(super::spelling::rules(
        ui,
        page,
        crate::settings::spelling::SpellingKind::Tolerant,
    )?);
    out.push(group(ui, theme, &tolerant_card)?);
    out.push(bamboo_slip::paragraph(
        ui,
        theme,
        tr("input.pinyin_spelling_only"),
        None,
    )?);

    let correction = toggle_info(
        ui,
        page,
        tr("input.spelling_correction"),
        Some(tr("input.spelling_correction_info")),
        ("general", "spelling_correction"),
        general.spelling_correction,
        false,
    )?;
    let mut correction_card = vec![correction];
    correction_card.extend(super::spelling::rules(
        ui,
        page,
        crate::settings::spelling::SpellingKind::Correction,
    )?);
    out.push(group(ui, theme, &correction_card)?);

    if Feature::AuxCode.here() {
        out.extend(aux_code(ui, page)?);
    }
    out.extend(reverse_lookup_section(ui, page)?);
    Ok(out)
}

/// 双拼的三个细项：输入框、候选窗显示按键，同时用全拼。
fn shuangpin(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<NodeId>, RenderError> {
    let general = &page.settings.config.general;
    let mut rows = vec![toggle_info(
        ui,
        page,
        tr("input.raw_preedit"),
        Some(tr("input.raw_preedit_info")),
        ("general", "shuangpin_raw_preedit"),
        general.shuangpin_raw_preedit,
        false,
    )?];
    if Feature::ShuangpinRawWindow.here() {
        rows.push(toggle_info(
            ui,
            page,
            tr("input.raw_window"),
            Some(tr("input.raw_window_info")),
            ("general", "shuangpin_raw_window"),
            general.shuangpin_raw_window,
            false,
        )?);
    }
    rows.push(toggle_info(
        ui,
        page,
        tr("input.full_pinyin"),
        Some(tr("input.full_pinyin_info")),
        ("general", "shuangpin_full_pinyin"),
        general.shuangpin_full_pinyin,
        false,
    )?);
    Ok(rows)
}

/// 形码方案，单用形码时下面带满码上屏与顶字两条规则（混输下满码后的字母可能在接着打拼音）。
fn code(ui: &mut Ui<Message>, page: &Page) -> Result<Branch, RenderError> {
    let config = &page.settings.config;
    let general = &config.general;
    let schemes = &page.settings.library.code_schemes;
    let code = general.code();
    // 配置里写的方案找不到（目录删了）时照写 id，让人知道选的是什么
    let current = match &code {
        None => tr("common.off").to_owned(),
        Some(id) => schemes.iter().find(|entry| entry.id == *id).map_or_else(
            || tr_args("input.missing", &[("id", &id)]),
            |entry| entry.label.clone(),
        ),
    };
    let options = code_options(page);
    let names: Vec<&str> = options.iter().map(|(label, _)| label.as_str()).collect();
    let control = select(ui, page, Popup::Code, (&current, &names), 220.0, false)?;
    let head = SettingRow::new(tr("input.code"))
        .info(tr("input.code_info"))
        .control(control)
        .build(ui, &page.theme)?;
    let entry = code.as_ref().and_then(|id| {
        let rules = config.code_rules(id);
        schemes
            .iter()
            .find(|entry| entry.id == *id)
            .map(|entry| entry.clone().with_rules(rules))
    });
    let Some(entry) = entry else {
        return if code.is_some() {
            branch(ui, page, "code-table-missing", head, |ui| {
                super::ding_preview::rows(ui, page, None)
            })
        } else {
            Ok(Branch::leaf(head))
        };
    };
    let (auto_key, top_key, auto_on, top_on) = if general.scheme() == Scheme::Off {
        ("auto_commit", "top", entry.auto_commit, entry.top)
    } else {
        (
            "mixed_auto_commit",
            "mixed_top",
            entry.mixed_auto_commit,
            entry.mixed_top,
        )
    };
    branch(ui, page, "code", head, |ui| {
        let mode_labels = [
            tr("input.code_mode_auto"),
            tr("input.code_mode_fixed3"),
            tr("input.code_mode_fixed4"),
            tr("input.code_mode_ding_set"),
            tr("input.code_mode_ding_sparse"),
            tr("input.code_mode_no_pattern"),
        ];
        let mode_sel = match entry.input_mode {
            CodeInputMode::Fixed3 => 1,
            CodeInputMode::Fixed4 => 2,
            CodeInputMode::DingSet => 3,
            CodeInputMode::DingSparse => 4,
            CodeInputMode::DingNoPattern => 5,
            CodeInputMode::Auto => 0,
        };
        let mode_ctrl = pick(
            ui,
            page,
            "code-mode",
            (&mode_labels, mode_sel),
            false,
            |idx| {
                let v = match idx {
                    1 => "fixed_3",
                    2 => "fixed_4",
                    3 => "ding_set",
                    4 => "ding_sparse",
                    5 => "no_pattern",
                    _ => "auto",
                };
                Message::SetCodeRuleStr("mode", v)
            },
        )?;
        let mut children = vec![
            SettingRow::new(tr("input.code_mode_title"))
                .info(tr("input.code_mode_info"))
                .control(mode_ctrl)
                .build(ui, &page.theme)?,
            code_rule(ui, page, auto_key, auto_on)?,
            code_rule(ui, page, top_key, top_on)?,
        ];
        children.extend(single_code_rows(ui, page, &entry)?);
        if matches!(
            entry.input_mode,
            CodeInputMode::DingSet | CodeInputMode::DingNoPattern
        ) {
            let current_ding = &entry.ding_rule;
            if entry.input_mode == CodeInputMode::DingSet {
                let cat_labels: Vec<&str> = yima_core::DingCategory::ALL
                    .iter()
                    .map(|c| c.label())
                    .collect();
                let cat_sel = yima_core::DingCategory::ALL
                    .iter()
                    .position(|c| *c == current_ding.category)
                    .unwrap_or(1);
                let cat_ctrl = pick(
                    ui,
                    page,
                    "ding-category",
                    (&cat_labels, cat_sel),
                    false,
                    |idx| {
                        let cat = yima_core::DingCategory::ALL[idx];
                        Message::SetCodeRuleStr("ding_category", cat.key())
                    },
                )?;
                children.push(
                    SettingRow::new(tr("input.ding_category_title"))
                        .info(tr("input.ding_category_info"))
                        .control(cat_ctrl)
                        .build(ui, &page.theme)?,
                );
                let mut preset_btns = Vec::new();
                for preset in yima_core::BUILTIN_DING_PRESETS {
                    preset_btns.push(bamboo_slip::Button::new(preset.name).build(
                        ui,
                        &page.theme,
                        ("ding-preset", preset.id),
                        Message::ApplyDingPreset(preset.id),
                    )?);
                }
                let preset_group = ui.scene().node(
                    Style {
                        flex_direction: FlexDirection::Row,
                        flex_wrap: FlexWrap::Wrap,
                        gap: page.gap(8.0),
                        ..Style::default()
                    },
                    Visual::Group,
                    &preset_btns,
                )?;
                children.push(
                    SettingRow::new(tr("input.ding_preset_title"))
                        .info(tr("input.ding_preset_info"))
                        .control(preset_group)
                        .build(ui, &page.theme)?,
                );
            }
            children.push(
                SettingRow::new(tr("input.ding_no_conflict_top"))
                    .info(tr("input.ding_no_conflict_top_info"))
                    .control(switch(page, current_ding.no_conflict_top).build(
                        ui,
                        &page.theme,
                        "ding-no-conflict-top",
                        Message::SetCodeRule("no_conflict_top", !current_ding.no_conflict_top),
                    )?)
                    .build(ui, &page.theme)?,
            );
            if entry.input_mode == CodeInputMode::DingSet {
                children.push(
                    SettingRow::new(tr("input.ding_forbid_minor_start"))
                        .info(tr("input.ding_forbid_minor_start_info"))
                        .control(switch(page, current_ding.forbid_minor_start).build(
                            ui,
                            &page.theme,
                            "ding-forbid-minor-start",
                            Message::SetCodeRule(
                                "forbid_minor_start",
                                !current_ding.forbid_minor_start,
                            ),
                        )?)
                        .build(ui, &page.theme)?,
                );
                for (id, label, placeholder, hint) in [
                    (
                        FieldId::DingMajorKeys,
                        tr("input.ding_major_keys"),
                        tr("input.ding_major_keys_ph"),
                        tr("input.ding_major_keys_info"),
                    ),
                    (
                        FieldId::DingMinorKeys,
                        tr("input.ding_minor_keys"),
                        tr("input.ding_minor_keys_ph"),
                        tr("input.ding_minor_keys_info"),
                    ),
                    (
                        FieldId::DingPattern,
                        tr("input.ding_pattern"),
                        tr("input.ding_pattern_ph"),
                        tr("input.ding_pattern_info"),
                    ),
                ] {
                    if let Some(edit) = page.settings.fields.get(&id) {
                        let input = TextField::new(edit)
                            .placeholder(placeholder)
                            .width(200.0)
                            .build(
                                ui,
                                &page.theme,
                                ("field", id),
                                move |edit| Message::Edit(id, edit),
                                Some(Message::Commit(id)),
                                Some(Message::Cancel(id)),
                            )?;
                        let row = SettingRow::new(label).info(hint).control(input);
                        if id == FieldId::DingPattern {
                            children.push(with_notice(ui, page, row, "code_ding")?);
                        } else {
                            children.push(row.build(ui, &page.theme)?);
                        }
                    }
                }
            }
        }
        children.extend(super::ding_preview::rows(ui, page, Some(&entry))?);
        if general.scheme() == Scheme::Off {
            let empty_labels = [
                tr("input.empty_action_keep"),
                tr("input.empty_action_clear"),
                tr("input.empty_action_block"),
                tr("input.empty_action_commit_prev"),
            ];
            let empty_sel = match entry.empty_action {
                EmptyCodeAction::Clear => 1,
                EmptyCodeAction::Block => 2,
                EmptyCodeAction::CommitPrev => 3,
                EmptyCodeAction::Keep => 0,
            };
            let empty_ctrl = pick(
                ui,
                page,
                "code-empty-action",
                (&empty_labels, empty_sel),
                false,
                |idx| {
                    let v = match idx {
                        1 => "clear",
                        2 => "block",
                        3 => "commit_prev",
                        _ => "keep",
                    };
                    Message::SetCodeRuleStr("empty_action", v)
                },
            )?;
            children.push(
                SettingRow::new(tr("input.empty_action_title"))
                    .info(tr("input.empty_action_info"))
                    .control(empty_ctrl)
                    .build(ui, &page.theme)?,
            );
            children.push(code_rule(ui, page, "clear_on_empty", entry.clear_on_empty)?);
        }
        children.push(code_rule(ui, page, "show_code", entry.show_code)?);
        Ok(children)
    })
}

/// 键位提示（双拼键位、五笔字根图）：什么时候弹出、键盘大小、窗口透明度（关着时后两项不能调）。
fn key_hint(ui: &mut Ui<Message>, page: &Page) -> Result<Branch, RenderError> {
    let theme = &page.theme;
    let general = &page.settings.config.general;
    let names: Vec<&str> = KeyHintMode::ALL.iter().map(|mode| mode.label()).collect();
    let control = select(
        ui,
        page,
        Popup::KeyHint,
        (general.key_hint.label(), &names),
        120.0,
        false,
    )?;
    let mode = SettingRow::new(tr("input.key_hint"))
        .info(tr("input.key_hint_info"))
        .control(control)
        .build(ui, theme)?;
    let off = general.key_hint == KeyHintMode::Off;
    branch(ui, page, "key-hint", mode, |ui| {
        let size = percent_slider(
            ui,
            page,
            (tr("input.key_hint_size"), ("general", "key_hint_size")),
            general.key_hint_size(),
            (60.0, 150.0),
            off,
        )?;
        let opacity = percent_slider(
            ui,
            page,
            (
                tr("input.key_hint_opacity"),
                ("general", "key_hint_opacity"),
            ),
            general.key_hint_opacity(),
            (30.0, 100.0),
            off,
        )?;
        Ok(vec![size, opacity])
    })
}

/// 辅码：开关、显示、触发键，再一组码表（随包的、导入的、导入按钮）。
fn aux_code(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let config = &page.settings.config;
    let general = &config.general;
    let mut out = Vec::new();
    let aux = &config.aux_code;
    let enabled = toggle_info(
        ui,
        page,
        tr("input.aux_enabled"),
        Some(tr("input.aux_enabled_info")),
        ("aux_code", "enabled"),
        aux.enabled,
        false,
    )?;
    let direct = general.aux_code_mode() == yima_core::AuxCodeMode::Direct;
    let rows = vec![branch(ui, page, "aux", enabled, |ui| {
        let mut children = vec![
            aux_mode(ui, page)?,
            toggle_with(
                ui,
                page,
                tr("input.aux_show"),
                ("general", "aux_code_show"),
                general.aux_code_show,
                !aux.enabled,
            )?,
            toggle_info(
                ui,
                page,
                tr("input.aux_weighting"),
                Some(tr("input.aux_weighting_info")),
                ("general", "aux_code_weighting"),
                general.aux_code_weighting,
                !aux.enabled,
            )?,
        ];
        if cfg!(windows) {
            children.push(toggle_info(
                ui,
                page,
                tr("input.phrase_aux"),
                Some(tr("input.phrase_aux_info")),
                ("general", "phrase_aux_enabled"),
                general.phrase_aux_enabled,
                !aux.enabled,
            )?);
        }
        if !direct {
            children.push(toggle_with(
                ui,
                page,
                tr("input.aux_keep_empty"),
                ("general", "aux_code_keep_empty"),
                general.aux_code_keep_empty,
                !aux.enabled,
            )?);
        }
        children.push(aux_scheme(ui, page)?);
        if direct {
            let gather_enabled = general.aux_code_gather_key().is_some();
            let toggle_gather = bamboo_slip::Switch::new(gather_enabled)
                .disabled(!aux.enabled)
                .build(
                    ui,
                    theme,
                    "aux_code_gather_enabled",
                    Message::set(
                        "general",
                        "aux_code_gather_key",
                        if gather_enabled {
                            String::new()
                        } else {
                            yima_core::DEFAULT_AUX_GATHER_KEY.to_string()
                        },
                    ),
                )?;
            children.push(
                SettingRow::new(tr("input.aux_gather_enabled"))
                    .info(tr("input.aux_gather_key_info"))
                    .control(toggle_gather)
                    .build(ui, theme)?,
            );
            if gather_enabled {
                children.push(shortcuts::recorder(
                    ui,
                    page,
                    Shortcut::AuxCodeGatherKey,
                    None,
                    !aux.enabled,
                )?);
            }
            if let Some(conflict_key) = yima_platform::gather_symbol_guide_conflict(config) {
                children.push(paragraph(
                    ui,
                    theme,
                    &crate::i18n::tr_args(
                        "input.gather_symbol_conflict",
                        &[("key", &conflict_key)],
                    ),
                    Some(theme.colors.accent),
                )?);
            }
        } else {
            children.push(shortcuts::recorder(
                ui,
                page,
                Shortcut::AuxCodeKey,
                Some(tr("input.aux_key_info")),
                !aux.enabled,
            )?);
        }
        if let Some(edit) = page.settings.fields.get(&FieldId::AuxSeparator) {
            let input = TextField::new(edit)
                .placeholder(tr("input.aux_separator_ph"))
                .width(120.0)
                .build(
                    ui,
                    theme,
                    ("field", FieldId::AuxSeparator),
                    |edit| Message::Edit(FieldId::AuxSeparator, edit),
                    Some(Message::Commit(FieldId::AuxSeparator)),
                    Some(Message::Cancel(FieldId::AuxSeparator)),
                )?;
            children.push(
                SettingRow::new(tr("input.aux_separator"))
                    .info(tr("input.aux_separator_info"))
                    .control(input)
                    .build(ui, theme)?,
            );
        }
        if let Some(edit) = page.settings.fields.get(&FieldId::AuxAlphabet) {
            let input = TextField::new(edit)
                .placeholder(tr("input.aux_alphabet_ph"))
                .width(180.0)
                .build(
                    ui,
                    theme,
                    ("field", FieldId::AuxAlphabet),
                    |edit| Message::Edit(FieldId::AuxAlphabet, edit),
                    Some(Message::Commit(FieldId::AuxAlphabet)),
                    Some(Message::Cancel(FieldId::AuxAlphabet)),
                )?;
            children.push(crate::view::parts::actions::with_notice(
                ui,
                page,
                SettingRow::new(tr("input.aux_alphabet"))
                    .info(tr("input.aux_alphabet_info"))
                    .control(input),
                "aux_custom",
            )?);
        }
        Ok(children)
    })?];
    out.push(section_title(ui, theme, tr("input.section_aux"))?);
    out.push(nested(ui, page, rows)?);

    if !matches!(general.scheme(), Scheme::Off | Scheme::Zhuyin) {
        out.extend(super::aux_preview::cards(ui, page)?);
    }

    let library = &page.settings.library;
    let mut rows = Vec::new();
    for (entry, removable) in library
        .bundled_codes
        .iter()
        .map(|entry| (entry, false))
        .chain(library.codes.iter().map(|entry| (entry, true)))
        .chain(library.aux_schemes.iter().map(|entry| (entry, false)))
    {
        let info =
            (!removable && entry.stem == code_tables::STROKE).then_some(tr("input.stroke_info"));
        rows.push(entry_row(
            ui,
            page,
            Kind::CodeTable,
            entry,
            None,
            removable,
            info,
        )?);
    }
    let import = import_row(
        ui,
        page,
        Kind::CodeTable,
        tr("input.import_code_table"),
        tr("input.import_code_table_info"),
    )?;
    let mut table_actions = vec![import];
    if !library.codes.is_empty() {
        let clear_btn = crate::view::parts::actions::clear_button(
            ui,
            page,
            crate::message::ClearTarget::CustomCodeTables,
        )?;
        table_actions.push(with_notice(
            ui,
            page,
            SettingRow::new(tr("input.clear_code_tables"))
                .control(clear_btn),
            "code_tables",
        )?);
    }
    let rows = with_actions(rows, table_actions);
    out.push(group(ui, theme, &rows)?);
    Ok(out)
}

/// 辅码输入模式：引导键模式或双拼万象式直接辅码（全拼自动回退引导键）。
fn aux_mode(ui: &mut Ui<Message>, page: &Page) -> Result<NodeId, RenderError> {
    let aux = &page.settings.config.aux_code;
    let current = match page.settings.config.general.aux_code_mode() {
        yima_core::AuxCodeMode::Trigger => tr("input.aux_mode_trigger"),
        yima_core::AuxCodeMode::Direct => tr("input.aux_mode_direct"),
    };
    let names = [tr("input.aux_mode_trigger"), tr("input.aux_mode_direct")];
    let control = select(
        ui,
        page,
        Popup::AuxMode,
        (current, &names),
        160.0,
        !aux.enabled,
    )?;
    SettingRow::new(tr("input.aux_mode"))
        .info(tr("input.aux_mode_info"))
        .control(control)
        .build(ui, &page.theme)
}

/// 同一时间只用一套辅码：下拉框里列随包的、导入的与方案，选的没了时显示输入法实际退回的那套。
fn aux_scheme(ui: &mut Ui<Message>, page: &Page) -> Result<NodeId, RenderError> {
    let aux = &page.settings.config.aux_code;
    let options = page.settings.library.aux_options();
    let names: Vec<&str> = options.iter().map(|entry| entry.name.as_str()).collect();
    let current = aux
        .pick(options.iter().map(|entry| entry.stem.as_str()))
        .and_then(|id| options.iter().find(|entry| entry.stem == id))
        .map_or_else(
            || tr("input.no_code_table").to_owned(),
            |entry| entry.name.clone(),
        );
    let control = select(
        ui,
        page,
        Popup::AuxScheme,
        (&current, &names),
        160.0,
        !aux.enabled || options.is_empty(),
    )?;
    SettingRow::new(tr("input.aux_scheme"))
        .control(control)
        .build(ui, &page.theme)
}

/// 内置规则与自定义规则的勾选排成三列；自定义的勾掉是记进 `custom_off`，规则本身还在。
fn fuzzy(ui: &mut Ui<Message>, page: &Page, disabled: bool) -> Result<NodeId, RenderError> {
    let rules = &page.settings.config.fuzzy;
    let mut boxes = Vec::new();
    for key in FuzzyRules::NAMES {
        let on = rules.is_on(key);
        let checkbox = Checkbox::new(on, &FuzzyRules::label(key))
            .disabled(disabled)
            .build(
                ui,
                &page.theme,
                ("fuzzy", key),
                Message::set("fuzzy", key, !on),
            )?;
        boxes.push(checkbox);
    }
    for rule in &rules.custom {
        let on = !rules.custom_off.contains(rule);
        let off: Vec<&String> = if on {
            rules.custom_off.iter().chain([rule]).collect()
        } else {
            rules.custom_off.iter().filter(|r| *r != rule).collect()
        };
        let checkbox = Checkbox::new(on, &FuzzyRules::label(rule))
            .disabled(disabled)
            .build(
                ui,
                &page.theme,
                ("fuzzy-custom", rule.as_str()),
                Message::set("fuzzy", "custom_off", toml_edit::Array::from_iter(off)),
            )?;
        boxes.push(checkbox);
    }
    let columns = if page.content_width >= page.px(520.0) {
        3.0
    } else if page.content_width >= page.px(300.0) {
        2.0
    } else {
        1.0
    };
    let mut cells = Vec::new();
    for checkbox in boxes {
        cells.push(ui.scene().node(
            Style {
                size: Size {
                    width: Dimension::percent(1.0 / columns),
                    height: Dimension::auto(),
                },
                ..Style::default()
            },
            Visual::Group,
            &[checkbox],
        )?);
    }
    let gap = LengthPercentage::length(page.px(14.0));
    ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            gap: Size {
                width: LengthPercentage::length(0.0),
                height: gap,
            },
            padding: Rect {
                top: gap,
                bottom: gap,
                ..Rect::zero()
            },
            ..Style::default()
        },
        Visual::Group,
        &cells,
    )
}

/// 自定义模糊音：几条 `音=音` 空格隔开，回车或失焦存；认不出的在下面提示。
fn fuzzy_custom(ui: &mut Ui<Message>, page: &Page) -> Result<NodeId, RenderError> {
    let id = FieldId::FuzzyCustom;
    let row = SettingRow::new(tr("input.fuzzy_custom")).info(tr("input.fuzzy_custom_info"));
    let Some(edit) = page.settings.fields.get(&id) else {
        return row.build(ui, &page.theme);
    };
    let input = TextField::new(edit)
        .placeholder("ian=iang fa=hua")
        .width(FUZZY_CUSTOM_WIDTH)
        .build(
            ui,
            &page.theme,
            ("field", id),
            move |edit| Message::Edit(id, edit),
            Some(Message::Commit(id)),
            Some(Message::Cancel(id)),
        )?;
    let clear_btn = crate::view::parts::actions::clear_button(
        ui,
        page,
        crate::message::ClearTarget::FuzzyCustom,
    )?;
    let controls = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            align_items: bamboo_slip::taffy::AlignItems::CENTER,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &[input, clear_btn],
    )?;
    with_notice(ui, page, row.control(controls), "fuzzy-custom")
}

/// 当前形码方案的一条按键规则开关，写进 `[code.<id>]`。
fn code_rule(
    ui: &mut Ui<Message>,
    page: &Page,
    key: &'static str,
    on: bool,
) -> Result<NodeId, RenderError> {
    let switch = switch(page, on).build(
        ui,
        &page.theme,
        ("code", key),
        Message::SetCodeRule(key, !on),
    )?;
    let (title, info) = match key {
        "mixed_auto_commit" => (
            "input.mixed_auto_commit",
            Some("input.mixed_auto_commit_info"),
        ),
        "mixed_top" => ("input.mixed_top", Some("input.mixed_top_info")),
        "clear_on_empty" => ("input.clear_on_empty", Some("input.clear_on_empty_info")),
        "show_code" => ("input.show_code", Some("input.show_code_info")),
        "auto_commit" => ("input.auto_commit", None),
        _ => ("input.top", None),
    };
    let mut row = SettingRow::new(tr(title)).control(switch);
    if let Some(info) = info {
        row = row.info(tr(info));
    }
    row.build(ui, &page.theme)
}

/// 万象式统一多路反查（`user/reverse/` 公共反查池 + 拆字/笔画/形码/拼音反查与双向回显）。
fn reverse_lookup_section(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let rev = &page.settings.config.reverse_lookup;
    let mut rows = Vec::new();

    rows.push(toggle_info(
        ui,
        page,
        tr("input.reverse_enabled"),
        Some(tr("input.reverse_enabled_info")),
        ("reverse_lookup", "enabled"),
        rev.enabled,
        false,
    )?);
    rows.push(toggle_info(
        ui,
        page,
        tr("input.reverse_show_main_code"),
        Some(tr("input.reverse_show_main_code_info")),
        ("reverse_lookup", "show_main_code"),
        rev.show_main_code,
        !rev.enabled,
    )?);
    rows.push(toggle_info(
        ui,
        page,
        tr("input.reverse_show_toned_pinyin"),
        Some(tr("input.reverse_show_toned_pinyin_info")),
        ("reverse_lookup", "show_toned_pinyin"),
        rev.show_toned_pinyin,
        !rev.enabled,
    )?);

    for (id, toggle_key, route_on, title, info, placeholder) in [
        (
            FieldId::ReverseChaiziPrefix,
            "chaizi_enabled",
            rev.chaizi_enabled,
            tr("input.reverse_chaizi_prefix"),
            tr("input.reverse_chaizi_prefix_info"),
            "`",
        ),
        (
            FieldId::ReverseStrokePrefix,
            "stroke_enabled",
            rev.stroke_enabled,
            tr("input.reverse_stroke_prefix"),
            tr("input.reverse_stroke_prefix_info"),
            "`b",
        ),
        (
            FieldId::ReverseShapePrefix,
            "shape_enabled",
            rev.shape_enabled,
            tr("input.reverse_shape_prefix"),
            tr("input.reverse_shape_prefix_info"),
            "`x",
        ),
        (
            FieldId::ReverseStandalonePinyinPrefix,
            "standalone_pinyin_enabled",
            rev.standalone_pinyin_enabled,
            tr("input.reverse_standalone_pinyin_prefix"),
            tr("input.reverse_standalone_pinyin_prefix_info"),
            "`y",
        ),
        (
            FieldId::ReversePinyinPrefix,
            "pinyin_enabled",
            rev.pinyin_enabled,
            tr("input.reverse_pinyin_prefix"),
            tr("input.reverse_pinyin_prefix_info"),
            "z",
        ),
    ] {
        if let Some(edit) = page.settings.fields.get(&id) {
            let input = TextField::new(edit)
                .placeholder(placeholder)
                .width(84.0)
                .disabled(!rev.enabled || !route_on)
                .build(
                    ui,
                    theme,
                    ("field", id),
                    move |edit| Message::Edit(id, edit),
                    Some(Message::Commit(id)),
                    Some(Message::Cancel(id)),
                )?;
            let toggle = switch(page, route_on)
                .disabled(!rev.enabled)
                .build(
                    ui,
                    theme,
                    ("toggle", "reverse_lookup", toggle_key),
                    Message::Set("reverse_lookup", toggle_key, (!route_on).into()),
                )?;
            let pair = ui.scene().node(
                Style {
                    flex_direction: FlexDirection::Row,
                    align_items: bamboo_slip::taffy::AlignItems::CENTER,
                    gap: page.gap(10.0),
                    ..Style::default()
                },
                Visual::Group,
                &[input, toggle],
            )?;
            rows.push(
                SettingRow::new(title)
                    .info(info)
                    .control(pair)
                    .build(ui, theme)?,
            );
        }
    }

    let (global_count, scheme_count) = page.settings.reverse_counts();
    let scope = page.settings.config.shortcode_scope();
    let pool_info = tr_args(
        "input.reverse_import_scope_help",
        &[
            ("global", &global_count),
            ("scheme", &scheme_count),
            ("scope", &scope),
        ],
    );
    let import_global_btn = Button::new(tr("input.reverse_import_global")).build(
        ui,
        theme,
        "import-reverse-global-btn",
        Message::ImportReverse { global: true },
    )?;
    let import_scheme_btn = Button::new(tr("input.reverse_import_scheme")).build(
        ui,
        theme,
        "import-reverse-scheme-btn",
        Message::ImportReverse { global: false },
    )?;
    let import_actions = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &[import_global_btn, import_scheme_btn],
    )?;
    rows.push(with_notice(
        ui,
        page,
        SettingRow::new(tr("input.reverse_import_title"))
            .detail(&pool_info)
            .stacked()
            .control(import_actions),
        "reverse_lookup",
    )?);

    Ok(vec![
        section_title(ui, theme, tr("input.reverse_section"))?,
        group(ui, theme, &rows)?,
    ])
}

fn single_code_rows(
    ui: &mut Ui<Message>,
    page: &Page,
    entry: &code_schemes::CodeSchemeEntry,
) -> Result<Vec<bamboo_slip::taffy::NodeId>, RenderError> {
    use crate::settings::SingleCodesAction;
    use code_schemes::SingleTable;
    let mut rows = Vec::new();
    for variant in [SingleTable::Primary, SingleTable::Fixed3] {
        if !variant.available(entry) {
            continue;
        }
        let label = match (entry.id.as_str(), variant) {
            ("yima_yi", SingleTable::Primary) => tr("single_codes.grand_42"),
            (_, SingleTable::Fixed3) => tr("single_codes.grand_fixed3"),
            _ => tr("single_codes.title"),
        };
        let status = if variant.override_path(entry).is_some() {
            tr("single_codes.custom")
        } else {
            tr("single_codes.factory")
        };
        let details = format!("{status} {}", tr("single_codes.help"));
        for (index, (action, key)) in [
            (SingleCodesAction::Replace, "single_codes.replace"),
            (SingleCodesAction::Export, "single_codes.export"),
            (SingleCodesAction::Restore, "single_codes.restore"),
        ]
        .into_iter()
        .enumerate()
        {
            let key_id = format!("single-codes-{variant:?}-{index}");
            let button = Button::new(tr(key)).build(
                ui,
                &page.theme,
                &key_id,
                Message::ManageSingleCodes(entry.id.clone(), variant, action),
            )?;
            let mut row = SettingRow::new(if index == 0 { label } else { tr(key) }).control(button);
            if index == 0 {
                row = row.detail(&details).stacked();
            }
            rows.push(row.build(ui, &page.theme)?);
        }
    }
    if !rows.is_empty() {
        rows.push(crate::view::parts::actions::with_notice(
            ui,
            page,
            SettingRow::new(tr("single_codes.current")),
            "single_codes",
        )?);
    }
    Ok(rows)
}

/// 自定义方案词库管理（基于 `.dict.yaml` 的 `import_tables` 引用树勾选、重排与四路部署）。
fn custom_scheme_dicts(
    ui: &mut Ui<Message>,
    page: &Page,
    scheme_id: &str,
) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let mut out = Vec::new();
    out.push(section_title(
        ui,
        theme,
        tr("dictionaries.scheme_dicts_manager_title"),
    )?);
    let Some(plan) = page.settings.scheme_dict_plan.as_ref() else {
        out.push(paragraph(
            ui,
            theme,
            &tr_args("dictionaries.scheme_dicts_empty", &[("id", &scheme_id)]),
            Some(theme.colors.secondary),
        )?);
        return Ok(out);
    };

    let mut rows = Vec::new();
    rows.push(paragraph(
        ui,
        theme,
        tr("dictionaries.scheme_dicts_manager_info"),
        Some(theme.colors.secondary),
    )?);

    let independent = SettingRow::new(tr("dictionaries.scheme_dicts_independent"))
        .info(tr("dictionaries.scheme_dicts_independent_info"))
        .control(switch(page, plan.independent_dict).build(
            ui,
            theme,
            "scheme-dicts-independent",
            Message::ToggleSchemeIndependentDict,
        )?)
        .build(ui, theme)?;
    rows.push(independent);

    if plan.items.is_empty() {
        rows.push(paragraph(
            ui,
            theme,
            &tr_args("dictionaries.scheme_dicts_empty", &[("id", &scheme_id)]),
            Some(theme.colors.secondary),
        )?);
    } else {
        for (idx, item) in plan.items.iter().enumerate() {
            let mut controls = Vec::new();
            if idx > 0 {
                controls.push(
                    Button::new(tr("dictionaries.scheme_dicts_move_up")).build(
                        ui,
                        theme,
                        ("scheme-dict-up", idx),
                        Message::MoveSchemeDictUp(idx),
                    )?,
                );
            }
            controls.push(
                Checkbox::new(item.enabled, "").build(
                    ui,
                    theme,
                    ("scheme-dict-check", idx),
                    Message::ToggleSchemeDictItem(item.rel_path.clone()),
                )?,
            );
            let control_group = ui.scene().node(
                Style {
                    flex_direction: FlexDirection::Row,
                    gap: page.gap(8.0),
                    ..Style::default()
                },
                Visual::Group,
                &controls,
            )?;
            let mut detail_parts = Vec::new();
            if !item.group.is_empty() {
                detail_parts.push(tr_args(
                    "dictionaries.scheme_dicts_group",
                    &[("group", &item.group)],
                ));
            }
            if !item.comment.is_empty() {
                detail_parts.push(item.comment.clone());
            }
            if !item.exists {
                detail_parts.push(tr("dictionaries.scheme_dicts_missing_file").to_owned());
            }
            let detail_joined = detail_parts.join(" · ");
            let mut row = SettingRow::new(&item.rel_path).control(control_group);
            if !detail_joined.is_empty() {
                row = row.detail(&detail_joined);
            }
            rows.push(row.build(ui, theme)?);
        }
    }

    let save_btn = Button::new(tr("dictionaries.scheme_dicts_save_deploy")).build(
        ui,
        theme,
        "scheme-dicts-save-deploy",
        Message::SaveAndDeploySchemeDicts,
    )?;
    let reset_btn = Button::new(tr("dictionaries.scheme_dicts_reset_default")).build(
        ui,
        theme,
        "scheme-dicts-reset-default",
        Message::ResetSchemeDictsDefault,
    )?;
    let sample_btn = Button::new(tr("dictionaries.scheme_dicts_write_sample")).build(
        ui,
        theme,
        "scheme-dicts-write-sample",
        Message::WriteYongSampleSchemeToml,
    )?;
    let action_bar = ui.scene().node(
        Style {
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &[save_btn, reset_btn, sample_btn],
    )?;
    rows.push(with_notice(
        ui,
        page,
        SettingRow::new(tr("dictionaries.scheme_dicts_save_deploy")).control(action_bar),
        "scheme_dict_mgr",
    )?);

    out.push(group(ui, theme, &rows)?);
    Ok(out)
}

fn semicolon_guide_rows(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<Branch>, RenderError> {
    let theme = &page.theme;
    let scope = page.settings.config.shortcode_scope();
    let sym_on = page.settings.config.general.symbol_guide_key().is_some();
    let sym_toggle = switch(page, sym_on).build(
        ui,
        theme,
        "symbol-guide-toggle",
        Message::set("general", "symbol_guide_key", if sym_on { "" } else { "/" }),
    )?;
    let sym_toggle_row = SettingRow::new(tr("language.symbols_guide_toggle"))
        .info(tr("language.symbols_guide_info"))
        .control(sym_toggle)
        .build(ui, theme)?;

    let (global_count, scheme_count, merged_count, has_global_bak, has_scheme_bak) =
        page.settings
            .semicolon_status
            .as_ref()
            .map_or((0, 0, 0, false, false), |s| {
                (
                    s.global_count,
                    s.scheme_count,
                    s.merged_count,
                    s.has_global_backup,
                    s.has_scheme_backup,
                )
            });
    let semicolon_summary = tr_args(
        "language.semicolon_status",
        &[
            ("global", &global_count),
            ("scope", &scope),
            ("scheme", &scheme_count),
            ("merged", &merged_count),
        ],
    );
    let guide_source_line = page.settings.symbol_guide_status.as_ref().map(|status| {
        if let Some(path) = status.scheme_path.as_ref().or(status.active_path.as_ref()) {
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
        }
    });
    let mut detail = format!("{}\n{semicolon_summary}", tr("language.semicolon_guide_info"));
    if let Some(line) = guide_source_line {
        detail.push('\n');
        detail.push_str(&line);
    }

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
            flex_wrap: FlexWrap::Wrap,
            gap: page.gap(8.0),
            ..Style::default()
        },
        Visual::Group,
        &actions,
    )?;
    let mut rows = vec![
        Branch::leaf(bamboo_slip::paragraph(
            ui,
            theme,
            tr("language.symbols_priority_hint"),
            Some(theme.colors.accent),
        )?),
        Branch::leaf(sym_toggle_row),
        Branch::leaf(with_notice(
            ui,
            page,
            SettingRow::new(tr("language.semicolon_guide_title"))
                .detail(&detail)
                .stacked()
                .control(controls),
            "semicolon-guide",
        )?),
    ];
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
    rows.push(Branch::leaf(super::shortcuts::recorder(
        ui,
        page,
        Shortcut::SymbolGuideKey,
        Some(tr("language.symbols_guide_key_info")),
        !sym_on,
    )?));
    if let Some(conflict_key) = yima_platform::gather_symbol_guide_conflict(&page.settings.config) {
        rows.push(Branch::leaf(bamboo_slip::paragraph(
            ui,
            theme,
            &tr_args("input.gather_symbol_conflict", &[("key", &conflict_key)]),
            Some(theme.colors.accent),
        )?));
    }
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
    rows.push(Branch::leaf(
        SettingRow::new(tr("input.symbol_check"))
            .info(tr("input.symbol_check_info"))
            .control(check)
            .build(ui, theme)?,
    ));
    rows.push(Branch::leaf(
        SettingRow::new(tr("input.symbol_restore"))
            .info(tr("input.symbol_restore_info"))
            .control(restore)
            .build(ui, theme)?,
    ));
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
    let clear_symbols = crate::view::parts::actions::clear_button(
        ui,
        page,
        crate::message::ClearTarget::SymbolGuide,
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
    rows.push(Branch::leaf(
        SettingRow::new(tr("language.symbols_clear"))
            .control(clear_symbols)
            .build(ui, theme)?,
    ));
    Ok(rows)
}
