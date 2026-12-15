//! 辅码试打的键盘可操作卡片，宽窗并排、窄窗上下排。

use bamboo_slip::taffy::{FlexDirection, LengthPercentageAuto, NodeId, Size, Style};
use bamboo_slip::{Button, RenderError, TextField, Ui, Visual, paragraph, section_title};

use crate::i18n::{tr, tr_args};
use crate::message::Message;
use crate::settings::aux_preview::run_trial;
use crate::shortcut::Shortcut;
use crate::view::Page;

pub(super) fn cards(ui: &mut Ui<Message>, page: &Page) -> Result<Vec<NodeId>, RenderError> {
    let theme = &page.theme;
    let settings = page.settings;
    let state = &settings.aux_preview;
    let config = &settings.config;
    let table = state.table(&config.aux_code);
    let source = table.as_ref().map_or_else(
        || tr("aux_preview.demo").to_owned(),
        |(id, _)| tr_args("aux_preview.current", &[("name", id)]),
    );
    let custom_layout = config.general.custom_shuangpin().and_then(|id| {
        settings
            .library
            .shuangpin_schemes
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.layout.clone())
    });
    let mut cards = Vec::new();
    for (i, field) in state.fields.iter().enumerate() {
        let trial = run_trial(
            config,
            custom_layout.clone(),
            table.as_ref().map(|(_, table)| table.clone()),
            i == 1,
            field.text(),
        );
        let title = tr(if i == 0 {
            "aux_preview.single"
        } else {
            "aux_preview.phrase"
        });
        let title = section_title(ui, theme, title)?;
        let input = TextField::new(field)
            .raw_keys()
            .placeholder(&trial.sample)
            .stretch()
            .build(
                ui,
                theme,
                ("aux-preview-input", i),
                move |edit| Message::EditAuxPreview(i, edit),
                None,
                Some(Message::ResetAuxPreview(i)),
            )?;
        let copy = Button::new(tr("aux_preview.copy"))
            .disabled(trial.sample.is_empty())
            .build(
                ui,
                theme,
                ("aux-preview-copy", i),
                Message::CopyAuxPreview(trial.sample.clone()),
            )?;
        let reset = Button::new(tr("aux_preview.reset")).build(
            ui,
            theme,
            ("aux-preview-reset", i),
            Message::ResetAuxPreview(i),
        )?;
        let actions = ui.scene().node(
            Style {
                flex_direction: FlexDirection::Row,
                flex_wrap: bamboo_slip::taffy::FlexWrap::Wrap,
                gap: page.gap(6.0),
                ..Style::default()
            },
            Visual::Group,
            &[copy, reset],
        )?;
        let counts = tr_args(
            "aux_preview.counts",
            &[
                ("before", &trial.before.len().to_string()),
                ("after", &trial.after.len().to_string()),
            ],
        );
        let counts = paragraph(ui, theme, &counts, Some(theme.colors.text))?;
        let result = if trial.after.is_empty() {
            tr("aux_preview.no_result").to_owned()
        } else {
            tr_args(
                "aux_preview.result",
                &[
                    ("result", &trial.after.join(" · ")),
                    ("tail", &trial.matched_tail),
                ],
            )
        };
        let result = paragraph(ui, theme, &result, None)?;
        let before = paragraph(
            ui,
            theme,
            &tr_args(
                "aux_preview.baseline",
                &[("items", &trial.before.join(" · "))],
            ),
            None,
        )?;
        let mut content = vec![title, input, actions, counts, before, result];
        if !trial.active {
            content.push(paragraph(ui, theme, tr("aux_preview.disabled"), None)?);
        } else if trial.missing_example_code {
            content.push(paragraph(
                ui,
                theme,
                tr("aux_preview.missing_example"),
                None,
            )?);
        }
        if trial.ignored_key {
            content.push(paragraph(ui, theme, tr("aux_preview.ignored"), None)?);
        }
        if i == 0 {
            let key = if trial.direct {
                Shortcut::AuxCodeGatherKey
            } else {
                Shortcut::AuxCodeKey
            };
            if config.aux_code.enabled
                && let Err(problem) = key.check_conflicts(config)
            {
                content.push(paragraph(ui, theme, &problem, Some(theme.colors.text))?);
            }
        }
        if i == 0 && trial.direct {
            if let Some(keys) = trial.gather_example {
                content.push(paragraph(
                    ui,
                    theme,
                    &tr_args("aux_preview.gather", &[("keys", &keys)]),
                    None,
                )?);
            } else {
                content.push(paragraph(ui, theme, tr("aux_preview.no_gather"), None)?);
            }
        }
        cards.push(bamboo_slip::group(ui, theme, &content)?);
    }
    let mut nodes = vec![
        section_title(ui, theme, tr("aux_preview.title"))?,
        paragraph(ui, theme, &source, None)?,
        paragraph(ui, theme, tr("aux_preview.privacy"), None)?,
        column(ui, page, &cards)?,
    ];
    if let Some(("aux-preview-copy", feedback)) = settings.notice.as_ref() {
        nodes.push(paragraph(ui, theme, feedback, None)?);
    }
    Ok(nodes)
}

fn column(ui: &mut Ui<Message>, page: &Page, cards: &[NodeId]) -> Result<NodeId, RenderError> {
    // 两张卡片各有完整宽度；缩放后按实际内容宽度在两列与一列之间切换。
    let two = page.content_width >= page.px(640.0);
    let cards: Vec<_> = cards
        .iter()
        .map(|&card| {
            ui.scene().node(
                Style {
                    flex_direction: FlexDirection::Column,
                    min_size: Size {
                        width: LengthPercentageAuto::length(0.0),
                        height: LengthPercentageAuto::auto(),
                    },
                    flex_grow: 1.0,
                    flex_basis: if two {
                        bamboo_slip::taffy::Dimension::length(0.0)
                    } else {
                        bamboo_slip::taffy::Dimension::auto()
                    },
                    ..Style::default()
                },
                Visual::Group,
                &[card],
            )
        })
        .collect::<Result<_, _>>()?;
    ui.scene().node(
        Style {
            flex_direction: if two {
                FlexDirection::Row
            } else {
                FlexDirection::Column
            },
            gap: page.gap(10.0),
            ..Style::default()
        },
        Visual::Group,
        &cards,
    )
}
