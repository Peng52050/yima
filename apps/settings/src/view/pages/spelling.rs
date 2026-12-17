//! 拼写纠错下的单向、整串全拼规则编辑器。

use bamboo_slip::taffy::{FlexDirection, FlexWrap, NodeId, Style};
use bamboo_slip::{Button, RenderError, SettingRow, TextField, Ui, Visual, paragraph};
use yima_platform::Scheme;

use crate::i18n::tr;
use crate::message::Message;
use crate::settings::spelling::{SpellingKind, error_label};
use crate::view::Page;
use crate::view::parts::actions::with_notice;
use crate::view::parts::branch::{branch, nested};
use crate::view::parts::controls::switch;

pub(super) fn rules(
    ui: &mut Ui<Message>,
    page: &Page,
    kind: SpellingKind,
) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let config = &page.settings.config;
    let rules = kind.config(config);
    let editor = page.settings.spelling_editor(kind);
    let tolerant = kind == SpellingKind::Tolerant;
    let ids = if tolerant {
        [
            "tolerant-spelling-enabled",
            "tolerant-spelling-rules",
            "tolerant-spelling-text",
            "tolerant-spelling-save",
            "tolerant-spelling-restore",
        ]
    } else {
        [
            "custom-spelling-enabled",
            "custom-spelling-rules",
            "custom-spelling-text",
            "custom-spelling-save",
            "custom-spelling-restore",
        ]
    };
    let edit: fn(bamboo_slip::Edit) -> Message = if tolerant {
        Message::EditTolerantSpellingRules
    } else {
        Message::EditSpellingRules
    };
    let save = if tolerant {
        Message::SaveTolerantSpellingRules
    } else {
        Message::SaveSpellingRules
    };
    let restore = if tolerant {
        Message::RestoreTolerantSpellingRules
    } else {
        Message::RestoreSpellingRules
    };
    // 开关只管生效，不清除已保存或正在编辑的规则。
    let enabled = switch(page, rules.enabled).build(
        ui,
        theme,
        ids[0],
        if tolerant {
            Message::EnableTolerantSpellingRules(!rules.enabled)
        } else {
            Message::EnableSpellingRules(!rules.enabled)
        },
    )?;
    let mut row = SettingRow::new(tr(if tolerant {
        "spelling.tolerant_title"
    } else {
        "spelling.title"
    }))
    .info(tr(if tolerant {
        "spelling.tolerant_info"
    } else {
        "spelling.info"
    }))
    .control(enabled);
    if !(if tolerant {
        config.general.tolerant_spelling
    } else {
        config.general.spelling_correction
    }) || config.general.scheme() != Scheme::Pinyin
        || config.general.code().is_some()
    {
        row = row.below(paragraph(
            ui,
            theme,
            tr(if tolerant {
                "spelling.tolerant_inactive"
            } else {
                "spelling.inactive"
            }),
            None,
        )?);
    }
    let head = with_notice(ui, page, row, kind.notice())?;
    let editor_branch = branch(ui, page, ids[1], head, |ui| {
        let hint = paragraph(
            ui,
            theme,
            tr(if tolerant {
                "spelling.tolerant_syntax"
            } else {
                "spelling.syntax"
            }),
            None,
        )?;
        let input = TextField::new(&editor.draft)
            .raw_keys()
            .placeholder(if tolerant {
                "chuen = chun"
            } else {
                "nihooma = nihaoma"
            })
            .stretch()
            .rows(4)
            .max_rows(10)
            .build(ui, theme, ids[2], edit, None, Some(restore.clone()))?;
        let save = Button::new(tr("spelling.save"))
            .disabled(!editor.dirty())
            .build(ui, theme, ids[3], save)?;
        let reset = Button::new(tr("spelling.restore")).build(ui, theme, ids[4], restore)?;
        let clear = crate::view::parts::actions::clear_button(
            ui,
            page,
            if tolerant {
                crate::message::ClearTarget::TolerantSpelling
            } else {
                crate::message::ClearTarget::SpellingCorrection
            },
        )?;
        let actions = ui.scene().node(
            Style {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                gap: page.gap(8.0),
                ..Style::default()
            },
            Visual::Group,
            &[save, reset, clear],
        )?;
        let mut content = vec![hint, input, actions];
        if let Some(error) = editor.saved_error {
            let detail = error_label(kind, error);
            content.push(paragraph(
                ui,
                theme,
                tr(if tolerant {
                    "spelling.tolerant_invalid"
                } else {
                    "spelling.invalid_saved"
                }),
                None,
            )?);
            content.push(paragraph(ui, theme, &detail, Some(theme.colors.text))?);
        }
        Ok(content)
    })?;
    Ok(vec![nested(ui, page, vec![editor_branch])?])
}
