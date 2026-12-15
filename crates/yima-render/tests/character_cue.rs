//! 单字标记真实位图：只改变目标字下方几行，不动候选文本、排布或点击区域。

use yima_render::{CharacterCue, FontLibrary, Frame, HitTarget, Layout, Renderer, Row, Theme};

fn target(row: usize, scalar: usize) -> Option<CharacterCue> {
    Some(CharacterCue::Candidate { row, scalar })
}

#[test]
fn marker_is_a_single_glyph_underline_and_preserves_text_and_hit_geometry() {
    let mut frame = Frame {
        rows: vec![Row::plain(0, "你好世界"), Row::plain(1, "世界你好")],
        highlighted: Some(0),
        ..Frame::default()
    };
    let original = frame.rows.clone();
    let mut renderer = Renderer::new(FontLibrary::system("zh-CN").unwrap());
    for (id, ink) in [
        ("high-contrast-light", [255, 255, 255, 255]),
        ("high-contrast-dark", [8, 47, 73, 255]),
    ] {
        let theme = Theme::builtin(id, false).unwrap().with_animations(false);
        for (layout, reversed) in [
            (Layout::Vertical, false),
            (Layout::Vertical, true),
            (Layout::Horizontal, false),
            (Layout::Strip, false),
        ] {
            frame.reversed = reversed;
            let no_cue = renderer.render(&frame, layout, &theme, 2.0).unwrap();
            let with_cue = renderer
                .render_with_character_cue(&frame, layout, &theme, 2.0, target(0, 1))
                .unwrap();
            assert_eq!(frame.rows, original);
            assert_eq!(no_cue.content_size_points(), with_cue.content_size_points());
            assert_eq!(no_cue.hits, with_cue.hits);
            assert_eq!(
                (no_cue.pixmap.width(), no_cue.pixmap.height()),
                (with_cue.pixmap.width(), with_cue.pixmap.height())
            );
            let hit = with_cue
                .hits
                .iter()
                .find(|item| item.target == HitTarget::Candidate(0))
                .unwrap();
            let width = with_cue.pixmap.width() as usize;
            let mut bounds = (usize::MAX, usize::MAX, 0, 0);
            for (offset, (plain, marked)) in no_cue
                .pixmap
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .zip(with_cue.pixmap.data().as_chunks::<4>().0)
                .enumerate()
            {
                if plain != marked {
                    assert_eq!(*marked, ink);
                    let (x, y) = (offset % width, offset / width);
                    assert!(hit.contains(
                        x as f32 - with_cue.content_x as f32,
                        y as f32 - with_cue.content_y as f32,
                    ));
                    bounds = (
                        bounds.0.min(x),
                        bounds.1.min(y),
                        bounds.2.max(x),
                        bounds.3.max(y),
                    );
                }
            }
            assert!(bounds.2 > bounds.0 + 10, "{layout:?}: {bounds:?}");
            assert_eq!(bounds.3 - bounds.1 + 1, 3, "{layout:?}: {bounds:?}");
            // 选下一字时线条应随 glyph 向右移动，而不是一直标整条候选。
            let next = renderer
                .render_with_character_cue(&frame, layout, &theme, 2.0, target(0, 2))
                .unwrap();
            let width = next.pixmap.width() as usize;
            let min_x = no_cue
                .pixmap
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .zip(next.pixmap.data().as_chunks::<4>().0)
                .enumerate()
                .filter_map(|(i, (a, b))| (a != b).then_some(i % width))
                .min()
                .unwrap();
            assert!(min_x > bounds.2, "{layout:?}: {min_x} {bounds:?}");
        }
    }
}

#[test]
fn omitted_invalid_non_han_and_clipped_cues_never_mark_a_different_glyph() {
    let mut renderer = Renderer::new(FontLibrary::system("zh-CN").unwrap());
    let theme = Theme::builtin("high-contrast-light", false)
        .unwrap()
        .with_animations(false);
    for (text, columns, cue) in [
        ("你好", 0, None),
        ("你好", 0, target(1, 0)),
        ("你好", 0, target(0, 2)),
        ("A你", 0, target(0, 0)),
        ("你\r\n好", 0, target(0, 3)),
        ("一二三四五", 1, target(0, 3)),
    ] {
        let frame = Frame {
            rows: vec![Row::plain(0, text)],
            columns,
            column_ems: vec![3.0],
            highlighted: Some(0),
            ..Frame::default()
        };
        let plain = renderer
            .render(&frame, Layout::Horizontal, &theme, 1.0)
            .unwrap();
        let marked = renderer
            .render_with_character_cue(&frame, Layout::Horizontal, &theme, 1.0, cue)
            .unwrap();
        assert_eq!(
            marked.pixmap.data(),
            plain.pixmap.data(),
            "{text:?}, {cue:?}"
        );
    }
}
