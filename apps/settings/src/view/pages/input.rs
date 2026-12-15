//! 「输入」页：方案（拼音、双拼显示按键、形码），模糊音，辅码。

use bamboo_slip::taffy::LengthPercentage;
use bamboo_slip::taffy::{Dimension, FlexDirection, FlexWrap, NodeId, Rect, Size, Style};
use bamboo_slip::{
    Branch, Button, Checkbox, RenderError, SettingRow, TextField, Ui, Visual, group, section_title,
};
use yima_core::{CodeInputMode, EmptyCodeAction, FuzzyRules};
use yima_platform::{KeyHintMode, Scheme, code_schemes, code_tables};

use super::shortcuts;
use crate::i18n::{tr, tr_args};
use crate::library::Kind;
use crate::message::{FieldId, Message, Popup};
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
    let control = select(ui, page, Popup::Scheme, (&current, &names), 160.0, false)?;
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
    let custom_count =
        page.settings.library.shuangpin_schemes.len() + page.settings.library.aux_schemes.len();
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

    let mut rows = vec![
        Branch::leaf(filter_row),
        if scheme.is_shuangpin() {
            branch(ui, page, "shuangpin", pinyin, |ui| shuangpin(ui, page))?
        } else {
            Branch::leaf(pinyin)
        },
    ];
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
    let sym_on = general.symbol_guide_key().is_some();
    let sym_toggle = SettingRow::new("符号引导")
        .info("Windows 下输入 /jt 选箭头。可修改引导键或导入符号表，未安装符号表时使用基本符号。")
        .control(crate::view::parts::controls::switch(page, sym_on).build(
            ui,
            theme,
            "symbol-guide-toggle",
            Message::set("general", "symbol_guide_key", if sym_on { "" } else { "/" }),
        )?)
        .build(ui, theme)?;
    rows.push(branch(ui, page, "symbol-guide", sym_toggle, |ui| {
        let import_btn = Button::new(tr("input.symbol_import")).build(
            ui,
            theme,
            "import-symbols",
            Message::ImportSymbols,
        )?;
        let guide = tr("input.symbol_import_help");
        let import_row = SettingRow::new(tr("input.symbol_import_title"))
            .detail(guide)
            .stacked()
            .control(import_btn);
        let check = bamboo_slip::Button::new(tr("input.symbol_check")).build(
            ui,
            theme,
            "check-symbols",
            Message::CheckSymbols,
        )?;
        let restore = bamboo_slip::Button::new(tr("input.symbol_restore")).build(
            ui,
            theme,
            "restore-symbols",
            Message::RestoreSymbols,
        )?;
        Ok(vec![
            shortcuts::recorder(
                ui,
                page,
                Shortcut::SymbolGuideKey,
                Some("按下任意单个半角符号键作为引导符（如 /、;、\\ 等）"),
                !sym_on,
            )?,
            crate::view::parts::actions::with_notice(ui, page, import_row, "symbol_guide")?,
            SettingRow::new(tr("input.symbol_check"))
                .info(tr("input.symbol_check_info"))
                .control(check)
                .build(ui, theme)?,
            SettingRow::new(tr("input.symbol_restore"))
                .info(tr("input.symbol_restore_info"))
                .control(restore)
                .build(ui, theme)?,
        ])
    })?);
    if Feature::SchemeShortcodes.here() {
        let busy = page.settings.shortcode_import_busy();
        let import_scheme_sc = Button::new(tr(if busy {
            "shortcodes.import_working"
        } else {
            "shortcodes.import"
        }))
        .disabled(busy)
        .build(
            ui,
            theme,
            "import-shortcodes-scheme",
            Message::ImportShortcodes,
        )?;
        let scope = config.shortcode_scope();
        let name = page.settings.shortcode_name(&scope);
        let scope_info = tr_args("shortcodes.scope", &[("name", &name), ("id", &scope)]);
        let info = format!("{scope_info} {}", tr("shortcodes.import_help"));
        rows.push(Branch::leaf(with_notice(
            ui,
            page,
            SettingRow::new(tr("shortcodes.title"))
                .detail(&info)
                .stacked()
                .control(import_scheme_sc),
            "shortcodes",
        )?));
        let undo = Button::new(tr("shortcodes.undo")).disabled(busy).build(
            ui,
            theme,
            "undo-shortcodes",
            Message::UndoShortcodes,
        )?;
        rows.push(Branch::leaf(
            SettingRow::new(tr("shortcodes.backup"))
                .detail(tr("shortcodes.backup_help"))
                .control(undo)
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

    // 拼音关着时模糊音没有意义
    let pinyin_off = scheme == Scheme::Off;
    let fuzzy = fuzzy(ui, page, pinyin_off)?;
    let custom = fuzzy_custom(ui, page)?;
    let fuzzy_note = bamboo_slip::paragraph(ui, theme, tr("input.fuzzy_note"), None)?;
    out.push(section_title(ui, theme, tr("input.section_fuzzy"))?);
    out.push(fuzzy_note);
    out.push(group(ui, theme, &[fuzzy, custom])?);

    out.push(section_title(
        ui,
        theme,
        tr("input.section_pinyin_spelling"),
    )?);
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
        toggle_info(
            ui,
            page,
            tr("input.tolerant_spelling"),
            Some(tr("input.tolerant_spelling_info")),
            ("general", "tolerant_spelling"),
            general.tolerant_spelling,
            false,
        )?,
    ];
    out.push(group(ui, theme, &pinyin_spelling)?);
    out.extend(super::spelling::rules(
        ui,
        page,
        crate::settings::spelling::SpellingKind::Tolerant,
    )?);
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
    out.push(section_title(ui, theme, tr("input.section_correction"))?);
    out.push(group(ui, theme, &[correction])?);
    out.extend(super::spelling::rules(
        ui,
        page,
        crate::settings::spelling::SpellingKind::Correction,
    )?);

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
    let control = select(ui, page, Popup::Code, (&current, &names), 160.0, false)?;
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
            "方案默认",
            "3 码定长",
            "4 码定长",
            "集合顶功 (AB)",
            "稀疏自动顶",
        ];
        let mode_sel = match entry.input_mode {
            CodeInputMode::Fixed3 => 1,
            CodeInputMode::Fixed4 => 2,
            CodeInputMode::DingSet => 3,
            CodeInputMode::DingSparse => 4,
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
                    _ => "auto",
                };
                Message::SetCodeRuleStr("mode", v)
            },
        )?;
        let mut children = vec![
            SettingRow::new("编码模式 / 顶功")
                .info("支持 3/4 码定长、大小码集合互斥顶功（《顶功·集萃》）与无前缀稀疏自动顶")
                .control(mode_ctrl)
                .build(ui, &page.theme)?,
            code_rule(ui, page, auto_key, auto_on)?,
            code_rule(ui, page, top_key, top_on)?,
        ];
        children.extend(single_code_rows(ui, page, &entry)?);
        if entry.input_mode == CodeInputMode::DingSet {
            let current_ding = &entry.ding_rule;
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
                SettingRow::new("《顶功·集萃》分类")
                    .info(
                        "兼容一码顶、二码顶、三码顶、四码顶、非连续顶功、混合顶功与前缀码全部分类",
                    )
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
                SettingRow::new("内置顶功方案预设")
                    .info("仅内置逸码 / 奕码 / 易码默认规则与配置，点击一键填入并可继续自定义")
                    .control(preset_group)
                    .build(ui, &page.theme)?,
            );
            children.push(
                SettingRow::new("无重码提前顶字")
                    .info("当前缓冲仅剩唯一候选且续敲新键无命中时立即顶出")
                    .control(switch(page, current_ding.no_conflict_top).build(
                        ui,
                        &page.theme,
                        "ding-no-conflict-top",
                        Message::SetCodeRule("no_conflict_top", !current_ding.no_conflict_top),
                    )?)
                    .build(ui, &page.theme)?,
            );
            children.push(
                SettingRow::new("禁止小码起头")
                    .info("空缓冲时小码不作为顶功首码")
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
                    "大码集合 (A)",
                    "如 bcdfghjklmnpqrstwxyz",
                    "与小码集合互斥；出现 A 时按模板决定延续或顶字",
                ),
                (
                    FieldId::DingMinorKeys,
                    "小码集合 (B)",
                    "如 aeiou",
                    "不能与大码集合重复",
                ),
                (
                    FieldId::DingPattern,
                    "逐位模板",
                    "AUB*（逸码 V20） / AUBU（兼容）",
                    "A=大码，B=小码，U=大或小；AUB* 表示 AU 后只续小码，并不限于四键",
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
        children.extend(super::ding_preview::rows(ui, page, Some(&entry))?);
        if general.scheme() == Scheme::Off {
            let empty_labels = ["保留空码", "清空错码重起", "拦截空码按键", "空码顶前字上屏"];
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
                SettingRow::new("纯形码空码策略")
                    .info("遇到无候选空码时的处理方式：保留、清空重起、拦截或自动顶出前字")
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
            children.push(shortcuts::recorder(
                ui,
                page,
                Shortcut::AuxCodeGatherKey,
                Some(tr("input.aux_gather_key_info")),
                !aux.enabled,
            )?);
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
                .placeholder("; 或 /")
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
                SettingRow::new("直接辅码分隔符")
                    .info("直接辅码方案（如 pinyin_simp）的拼音与辅码分隔符（如 ; 或 /，回车保存）")
                    .control(input)
                    .build(ui, theme)?,
            );
        }
        if let Some(edit) = page.settings.fields.get(&FieldId::AuxAlphabet) {
            let input = TextField::new(edit)
                .placeholder("留空不限，如 aeiuvo")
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
                SettingRow::new("辅码有效字母集")
                    .info("仅允许所填字符进入辅码筛选（如四角/笔画填 aeiuvo），留空沿用码表全部字符（回车保存）")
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
    let rows = with_actions(rows, vec![import]);
    out.push(section_title(ui, theme, tr("input.section_code_tables"))?);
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
    with_notice(ui, page, row.control(input), "fuzzy-custom")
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
        "启用多路反查",
        Some("兼容万象 ym_reverse.dict.yaml，在 user/reverse/ 集中管理 .ymrev 反查索引并供所有方案复用"),
        ("reverse_lookup", "enabled"),
        rev.enabled,
        false,
    )?);
    rows.push(toggle_info(
        ui,
        page,
        "回显当前主方案编码",
        Some("反查出的汉字旁同时显示当前启用形码/辅码方案的编码"),
        ("reverse_lookup", "show_main_code"),
        rev.show_main_code,
        !rev.enabled,
    )?);
    rows.push(toggle_info(
        ui,
        page,
        "回显单字带调拼音",
        Some("反查候选中自动附带声调拼音注释（含 `z` 临时拼音反查）"),
        ("reverse_lookup", "show_toned_pinyin"),
        rev.show_toned_pinyin,
        !rev.enabled,
    )?);

    for (id, title, info, placeholder) in [
        (
            FieldId::ReverseStrokePrefix,
            "独立笔画反查前缀",
            "引导五笔画（H/P/S/N/Z）反查，默认 ub",
            "ub",
        ),
        (
            FieldId::ReverseShapePrefix,
            "通用形码反查前缀",
            "引导反查词典中的形码段（如五元音 AEIOUV），默认 ux",
            "ux",
        ),
        (
            FieldId::ReversePinyinPrefix,
            "形码下临时拼音反查前缀",
            "纯形码模式下按此键引导拼音反查并回显全码与读音，默认 z",
            "z",
        ),
    ] {
        if let Some(edit) = page.settings.fields.get(&id) {
            let input = TextField::new(edit)
                .placeholder(placeholder)
                .width(100.0)
                .build(
                    ui,
                    theme,
                    ("field", id),
                    move |edit| Message::Edit(id, edit),
                    Some(Message::Commit(id)),
                    Some(Message::Cancel(id)),
                )?;
            rows.push(
                SettingRow::new(title)
                    .info(info)
                    .control(input)
                    .build(ui, theme)?,
            );
        }
    }

    let ymrev_count = page.settings.reverse_count();
    let count = ymrev_count.to_string();
    let pool_info = tr_args("input.reverse_import_help", &[("count", &count)]);
    let import_btn = Button::new(tr("input.reverse_import")).build(
        ui,
        theme,
        "import-reverse-btn",
        Message::ImportReverse,
    )?;
    rows.push(with_notice(
        ui,
        page,
        SettingRow::new(tr("input.reverse_import_title"))
            .detail(&pool_info)
            .stacked()
            .control(import_btn),
        "reverse_lookup",
    )?);

    Ok(vec![
        section_title(ui, theme, "多路反查（user/reverse 公共池）")?,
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
