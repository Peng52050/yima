//! 符号面板的空格不占点击区，缩放后仍命中正确的条目。

use super::{HitTarget, PanelHit, Renderer, Theme};
use crate::{FontLibrary, sample};

#[test]
fn scaled_panel_hits_ignore_empty_cells_without_changing_dimensions() {
    let mut renderer = Renderer::new(FontLibrary::system("zh-CN").unwrap());
    let mut frame = sample::panel();
    let theme = Theme::light();
    let populated = renderer.render_panel(&frame, &theme, 1.5).unwrap();
    assert!(
        populated
            .hits
            .iter()
            .any(|region| region.target == HitTarget::Panel(PanelHit::Cell(0)))
    );
    frame.cells[0] = None;
    let rendered = renderer.render_panel(&frame, &theme, 1.5).unwrap();

    assert_eq!(
        populated.content_size_points(),
        rendered.content_size_points()
    );
    assert!(
        !rendered
            .hits
            .iter()
            .any(|region| region.target == HitTarget::Panel(PanelHit::Cell(0)))
    );
    for target in [PanelHit::Cell(1), PanelHit::Group(0), PanelHit::Close] {
        let expected = HitTarget::Panel(target);
        let region = rendered
            .hits
            .iter()
            .find(|region| region.target == expected)
            .unwrap();
        let x = (region.x + region.width / 2.0) / rendered.scale;
        let y = (region.y + region.height / 2.0) / rendered.scale;
        assert_eq!(rendered.hit_at(x, y), Some(expected));
    }
}
