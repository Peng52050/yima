//! 从真实候选合成位图取样，防止透明材质、调色或选中框改动降低对比度。

use bamboo_slip::FontLibrary;
use yima_render::{Frame, HitTarget, Layout, Rendered, Renderer, Row, Theme, Tone};

type Rgb = [u8; 3];

fn luminance(color: Rgb) -> f64 {
    let linear = color.map(|channel| {
        let c = f64::from(channel) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    linear[0] * 0.2126 + linear[1] * 0.7152 + linear[2] * 0.0722
}

fn ratio(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn sampled(rendered: &Rendered, color: Rgb, candidate: Option<usize>) -> Rgb {
    let bounds = candidate.map(|index| {
        rendered
            .hits
            .iter()
            .find(|hit| hit.target == HitTarget::Candidate(index))
            .unwrap()
    });
    let exact = [color[0], color[1], color[2], 255];
    let pixels = rendered.pixmap.data().as_chunks::<4>().0;
    let stride = rendered.pixmap.width() as usize;
    let sample = pixels.iter().enumerate().find(|(index, pixel)| {
        if **pixel != exact {
            return false;
        }
        match bounds {
            None => true,
            Some(hit) => {
                let x = (*index % stride) as f32 - rendered.content_x as f32;
                let y = (*index / stride) as f32 - rendered.content_y as f32;
                hit.contains(x, y)
            }
        }
    });
    assert!(
        sample.is_some(),
        "missing opaque {color:?} in candidate {candidate:?}"
    );
    let pixel = sample.unwrap().1;
    [pixel[0], pixel[1], pixel[2]]
}

#[test]
fn candidate_text_gloss_and_focus_contrast_in_composited_presets() {
    let frame = Frame {
        rows: (0..2)
            .map(|index| {
                let mut row = Row::plain(index, "Candidate");
                row.annotation = vec![("Explanation".into(), Tone::Gloss)];
                row
            })
            .collect(),
        highlighted: Some(0),
        ..Frame::default()
    };
    for (dark, panel, selected, body, selected_body, gloss, selected_gloss, outline) in [
        (
            false,
            [255, 255, 255],
            [22, 78, 99],
            [17, 24, 39],
            [255, 255, 255],
            [52, 65, 84],
            [226, 243, 250],
            [148, 148, 148],
        ),
        (
            true,
            [17, 24, 39],
            [125, 211, 252],
            [248, 250, 252],
            [8, 47, 73],
            [203, 213, 225],
            [23, 55, 74],
            [104, 104, 104],
        ),
    ] {
        let id = if dark {
            "high-contrast-dark"
        } else {
            "high-contrast-light"
        };
        // 偏好与系统外观相反时，该预设仍保留明确选择的明暗配色。
        let theme = Theme::builtin(id, !dark).unwrap().with_animations(false);
        let mut renderer = Renderer::new(FontLibrary::system("en").unwrap());
        renderer.set_material_support(true);
        for layout in [Layout::Vertical, Layout::Horizontal, Layout::Strip] {
            let rendered = renderer.render(&frame, layout, &theme, 2.0).unwrap();
            assert!(rendered.material.is_none());
            assert!(rendered.next_frame.is_none());
            let panel = sampled(&rendered, panel, None);
            let selected = sampled(&rendered, selected, Some(0));
            let body = sampled(&rendered, body, Some(1));
            let selected_body = sampled(&rendered, selected_body, Some(0));
            let outline = sampled(&rendered, outline, None);
            assert!(ratio(panel, body) >= 4.5);
            assert!(ratio(selected, selected_body) >= 4.5);
            assert!(ratio(outline, panel) >= 3.0);
            assert!(ratio(outline, selected) >= 3.0);
            if matches!(layout, Layout::Horizontal) {
                // 横排译文在独立面板行，底色不是选中候选的色块。
                assert!(ratio(panel, sampled(&rendered, gloss, None)) >= 4.5);
            } else {
                assert!(ratio(panel, sampled(&rendered, gloss, Some(1))) >= 4.5);
                assert!(ratio(selected, sampled(&rendered, selected_gloss, Some(0))) >= 4.5);
            }
        }
    }
}
