//! 走 TSF 与 Hook 共用的 Windows Router，不接真实窗口或外部词库。

use std::sync::Arc;

use yima_core::Engine;
use yima_dictionary::{AuxCodeTable, Dictionary};
use yima_platform::protocol::{
    ClientMessage, Frame, KeyEvent, KeyModifiers, PROTOCOL_VERSION, ServerMessage, SessionId,
};

use crate::dispatch::key::codes;
use crate::dispatch::{Router, RouterConfig};

const SESSION: SessionId = SessionId(801);

fn router(enabled: bool, page_size: usize) -> Router {
    let dictionary = Dictionary::parse(
        "权力局\tquan li ju\t1000\n权利局\tquan li ju\t800\n全力居\tquan li ju\t500\n权\tquan\t200\n全\tquan\t100\n利\tli\t200\n力\tli\t100\n局\tju\t200\n居\tju\t100\n",
    )
    .unwrap();
    let mut engine = Engine::new(dictionary);
    engine.set_aux_codes(vec![Arc::new(
        AuxCodeTable::parse("权\tw\n全\tq\n利\tp\n力\tl\n局\tj\n居\ti\n").unwrap(),
    )]);
    engine.set_aux_enabled(true);
    engine.set_phrase_aux_enabled(enabled);
    let mut router = Router::new(
        engine,
        RouterConfig {
            page_size,
            ..Default::default()
        },
    );
    router.handle(ClientMessage::OpenSession {
        session: SESSION,
        app: None,
        protocol: PROTOCOL_VERSION,
    });
    router
}

fn key(router: &mut Router, vk: u32, character: Option<char>, shift: bool) -> Frame {
    let message = router.handle(ClientMessage::Key {
        session: SESSION,
        event: KeyEvent::new(
            vk,
            character,
            KeyModifiers {
                shift,
                ..Default::default()
            },
        ),
    });
    let Some(ServerMessage::KeyResult { frame, commit, .. }) = message else {
        panic!("expected key result");
    };
    assert!(
        commit.is_none(),
        "navigation inadvertently committed {commit:?}"
    );
    frame
}

fn type_phrase(router: &mut Router) {
    for c in "quanliju".chars() {
        key(router, c.to_ascii_uppercase() as u32, Some(c), false);
    }
    assert!(
        router
            .layout_candidate(router.highlight)
            .unwrap()
            .text
            .chars()
            .count()
            >= 3,
        "key entry must produce an aligned pending phrase",
    );
}

#[test]
fn shift_arrows_select_a_han_index_without_editing_or_committing_and_freeze_after_code() {
    let mut r = router(true, 9);
    type_phrase(&mut r);
    let original = r.engine.composition().text().to_owned();
    let selected = r.layout_candidate(r.highlight).unwrap().text;
    let frame = key(&mut r, codes::LEFT, None, true);
    assert_eq!(frame.phrase_aux_index, Some(1));
    assert_eq!(r.engine.phrase_aux_focus(), Some(1));
    key(&mut r, codes::LEFT, None, true);
    key(&mut r, codes::LEFT, None, true);
    assert_eq!(r.engine.phrase_aux_focus(), Some(0));
    assert_eq!(r.engine.composition().text(), original);
    assert!(!r.engine.in_aux());
    assert_eq!(r.layout_candidate(r.highlight).unwrap().text, selected);

    key(&mut r, 0xBA, Some(';'), false);
    assert!(r.engine.in_aux());
    assert_eq!(r.engine.phrase_aux_focus(), Some(0));
    assert_eq!(r.layout_candidate(r.highlight).unwrap().text, selected);
    key(&mut r, codes::RIGHT, None, true);
    assert_eq!(r.engine.phrase_aux_focus(), Some(1));
    key(&mut r, b'P' as u32, Some('p'), false);
    assert_eq!(r.engine.aux_code(), "p");
    assert_eq!(r.engine.composition().text(), original);
    assert_eq!(r.layout_candidate(r.highlight).unwrap().text, "权利局");
    key(&mut r, codes::LEFT, None, true);
    assert_eq!(r.engine.phrase_aux_focus(), Some(1));
    assert_eq!(r.engine.aux_code(), "p");

    key(&mut r, codes::ESCAPE, None, false);
    assert!(!r.engine.in_aux());
    assert_eq!(r.engine.phrase_aux_focus(), None);
    assert_eq!(r.engine.composition().text(), original);
}

#[test]
fn escape_and_tab_keep_normal_composition_and_disabled_shift_left_keeps_the_caret_behavior() {
    let mut r = router(true, 1);
    type_phrase(&mut r);
    key(&mut r, codes::LEFT, None, true);
    assert_eq!(r.engine.phrase_aux_focus(), Some(1));
    key(&mut r, codes::ESCAPE, None, false);
    assert_eq!(r.engine.phrase_aux_focus(), None);
    assert_eq!(r.engine.composition().text(), "quanliju");

    key(&mut r, codes::LEFT, None, true);
    assert_eq!(r.engine.phrase_aux_focus(), Some(1));
    let frame = key(&mut r, codes::TAB, None, false);
    assert_eq!(frame.page, 1);
    assert_eq!(r.engine.phrase_aux_focus(), None);
    assert_eq!(r.engine.composition().text(), "quanliju");

    let mut disabled = router(false, 9);
    type_phrase(&mut disabled);
    let cursor = disabled.engine.composition().cursor();
    key(&mut disabled, codes::LEFT, None, true);
    assert_eq!(disabled.engine.phrase_aux_focus(), None);
    assert!(disabled.engine.composition().cursor() < cursor);
}

#[test]
fn microsoft_owns_semicolon_and_blind_does_not_create_a_hidden_focus() {
    let mut microsoft = router(true, 9);
    microsoft
        .engine
        .set_shuangpin(Some(yima_core::ShuangpinScheme::Microsoft));
    key(&mut microsoft, b'X' as u32, Some('x'), false);
    key(&mut microsoft, 0xBA, Some(';'), false);
    assert_eq!(microsoft.engine.composition().text(), "x;");
    assert!(!microsoft.engine.in_aux());
    assert_eq!(microsoft.engine.phrase_aux_focus(), None);

    let mut blind = router(true, 9);
    blind.config.preedit = yima_platform::PreeditMode::Blind;
    type_phrase(&mut blind);
    let cursor = blind.engine.composition().cursor();
    key(&mut blind, codes::LEFT, None, true);
    assert_eq!(blind.engine.phrase_aux_focus(), None);
    assert!(blind.engine.composition().cursor() < cursor);
}

#[test]
fn embedded_restores_lead_and_candidate_focus_for_numbered_selection() {
    use yima_core::candidate::arrows::Focus;
    use yima_platform::{HighlightKeys, LayoutMode, PreeditMode};

    let mut r = router(true, 9);
    r.config.preedit = PreeditMode::Embedded;
    r.config.layout = LayoutMode::Horizontal;
    r.config.highlight_keys = HighlightKeys::LeftRight;
    type_phrase(&mut r);
    r.focus = Focus::Pinyin;
    assert_eq!(r.slot_index(1), Some(1));
    let frame = key(&mut r, codes::LEFT, None, true);
    assert_eq!(frame.phrase_aux_index, Some(1));
    assert_eq!(
        frame.candidates.items[0].text,
        r.layout_candidate(0).unwrap().text
    );
    assert_eq!(r.focus, Focus::Candidates);
    assert_eq!(r.engine.phrase_aux_focus(), Some(1));
    assert_eq!(r.slot_index(1), Some(0));
}
