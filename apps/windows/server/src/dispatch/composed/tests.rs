//! 组句与云联想的光标前文。

use crate::dispatch::{Router, RouterConfig};
use yima_core::Engine;
use yima_dictionary::Dictionary;
use yima_platform::protocol::PROTOCOL_VERSION;
use yima_platform::protocol::{ClientMessage, KeyEvent, KeyModifiers, SessionId};

fn router() -> Router {
    let mut router = Router::new(
        Engine::new(Dictionary::parse("你\tni\t100\n").unwrap()),
        RouterConfig::default(),
    );
    router.handle(ClientMessage::OpenSession {
        session: SessionId(1),
        app: None,
        protocol: PROTOCOL_VERSION,
    });
    router
}

fn compose(router: &mut Router, text: &str) {
    for c in text.chars() {
        router
            .handle(ClientMessage::Key {
                session: SessionId(1),
                event: KeyEvent::new(c as u32, Some(c), KeyModifiers::default()),
            })
            .unwrap();
    }
}

/// DLL 报来的光标前文只用于本地重排；
/// 没前文时不带上下文，空文本不算上下文，组句结束即作废。
#[test]
fn local_surrounding_context_clears_on_reset() {
    let mut router = router();
    compose(&mut router, "ni");
    assert!(router.surrounding_before.is_empty());

    router.handle(ClientMessage::Surrounding {
        session: SessionId(1),
        text: "这个文件权限有问题，".to_owned(),
    });
    assert_eq!(router.surrounding_before, "这个文件权限有问题，");

    // 空文本不算上下文（Engine 只靠拼音猜，不猜错的）
    router.handle(ClientMessage::Surrounding {
        session: SessionId(1),
        text: String::new(),
    });
    assert!(router.surrounding_before.is_empty());

    // 组句结束：前文作废，等下一段组句 DLL 再送
    router.handle(ClientMessage::Surrounding {
        session: SessionId(1),
        text: "别的内容".to_owned(),
    });
    router.stop_rescoring();
    assert!(router.surrounding_before.is_empty());
}

/// 不是聚焦会话的前文不收，防止换应用后把 A 应用的文字带进 B 的本地重排。
#[test]
fn surrounding_from_unfocused_session_is_dropped() {
    let mut router = router();
    compose(&mut router, "ni");
    router.handle(ClientMessage::Surrounding {
        session: SessionId(99),
        text: "别的应用的前文".to_owned(),
    });
    assert!(router.surrounding_before.is_empty());
}

#[test]
fn candidate_diff_highlight_config_controls_frame_differs() {
    let dict = Dictionary::parse(
        "今天天气不错\tjin tian tian qi bu cuo\t9000\n今天天气不措\tjin tian tian qi bu cuo\t5000\n",
    )
    .unwrap();
    let mut router = Router::new(Engine::new(dict), RouterConfig::default());
    router.handle(ClientMessage::OpenSession {
        session: SessionId(1),
        app: None,
        protocol: PROTOCOL_VERSION,
    });
    compose(&mut router, "jintiantianqibucuo");
    let frame_on = router.current_frame();
    assert!(
        frame_on.differs.iter().any(|ranges| !ranges.is_empty()),
        "differs should be populated when candidate_diff_highlight is enabled"
    );

    router.config.candidate_diff_highlight = false;
    let frame_off = router.current_frame();
    assert!(
        frame_off.differs.is_empty(),
        "differs should be empty when candidate_diff_highlight is disabled"
    );
}

#[test]
fn inline_candidate_modes_keep_lead_and_blind_never_reveals_a_page() {
    use yima_platform::PreeditMode;
    let dict = Dictionary::parse("你\tni\t1000\n泥\tni\t900\n拟\tni\t800\n妮\tni\t700\n").unwrap();
    let mut router = Router::new(
        Engine::new(dict),
        RouterConfig {
            page_size: 2,
            preedit: PreeditMode::Embedded,
            ..RouterConfig::default()
        },
    );
    router.handle(ClientMessage::OpenSession {
        session: SessionId(1),
        app: None,
        protocol: PROTOCOL_VERSION,
    });
    compose(&mut router, "ni");
    let shown = router.current_frame();
    assert_eq!(shown.preedit[0].text, "你");
    assert_eq!(shown.candidates.items[0].text, "泥");
    assert!(shown.windows_candidate_window_visible());
    assert!(!shown.windows_candidate_chrome());

    router.config.preedit = PreeditMode::Blind;
    router.navigated = true;
    router.highlight = 2;
    let hidden = router.self_drawn_frame();
    assert_eq!(hidden.preedit[0].text, "你");
    assert!(hidden.page_count > 1);
    assert!(hidden.candidates.items.is_empty());
    assert!(!hidden.windows_candidate_window_visible());

    router.set_hook_without_inline_host();
    assert_eq!(router.config.preedit, PreeditMode::Blind);
    assert!(!router.self_drawn_frame().windows_candidate_window_visible());
    router.config.preedit = PreeditMode::Embedded;
    router.highlight = 0;
    let hook = router.self_drawn_frame();
    assert_eq!(
        hook.candidates.items[0].text, "你",
        "Hook 没有可显示首选的行内宿主"
    );
    assert!(!hook.windows_candidate_chrome());
}
