//! 会话：DLL 每个应用线程一条，Server 记宿主应用；焦点在哪个会话，组句就属于谁。

mod info;

use yima_core::InputPrivacy;
use yima_platform::protocol::SessionId;

pub(super) use self::info::SessionInfo;
use super::Router;

impl Router {
    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    /// 聚焦会话所在应用的 exe 名；DLL 没报时为 `None`。
    pub(super) fn focused_app(&self) -> Option<&str> {
        self.focused
            .and_then(|session| self.sessions.get(&session))
            .and_then(|info| info.app.as_deref())
    }

    pub(super) fn ensure_focus(&mut self, session: SessionId) {
        if self.focused != Some(session) {
            self.reset_composition();
            self.focused = Some(session);
            let app = self.focused_app().map(str::to_owned);
            self.engine.set_application(app);
            let privacy = self.focused_privacy();
            self.engine.set_privacy(privacy);
        }
    }

    /// 当前聚焦的会话处于无痕或密码私密隔离态（Engine 不写后台日志/云端/自动记录）。
    pub fn is_private(&self) -> bool {
        self.engine.is_private()
    }

    fn focused_privacy(&self) -> InputPrivacy {
        self.focused
            .and_then(|session| self.sessions.get(&session))
            .map_or(InputPrivacy::Password, |info| info.privacy)
    }

    /// DLL / Hook 报来该会话的三级隐私级别：记下并在聚焦时同步给 Engine。
    pub(super) fn set_privacy_level(&mut self, session: SessionId, level: InputPrivacy) {
        if let Some(info) = self.sessions.get_mut(&session) {
            info.privacy = level;
        }
        if self.focused == Some(session) {
            if level.mutes_background() && !self.engine.is_private() {
                self.pending_selection = None;
                self.user_code_undo = None;
                self.word_notice = None;
                self.end_translation();
                let _ = self.take_clicked(session);
            }
            self.engine.set_privacy(level);
        }
    }

    /// 旧协议兼容：`true -> Password`，`false -> Standard`。
    pub(super) fn set_privacy(&mut self, session: SessionId, private: bool) {
        let level = if private {
            InputPrivacy::Password
        } else {
            InputPrivacy::Standard
        };
        self.set_privacy_level(session, level);
    }

    /// 焦点离开：把缓冲区原样交出并清组句。组句不属于 `session` 时只清不交，别把 A 应用的拼音落进 B。
    pub(super) fn commit_raw_for(&mut self, session: SessionId) -> Option<String> {
        let text = if self.focused != Some(session) {
            None
        } else if !self.vietnamese.is_empty() {
            Some(self.vietnamese.commit())
        } else if !self.engine.composition().is_empty() {
            Some(self.engine.take_raw())
        } else {
            None
        };
        self.reset_composition();
        text
    }

    /// 清掉组句、展示状态、在飞的云联想与翻译评审，收起候选窗口。
    pub(super) fn reset_composition(&mut self) {
        self.engine.break_chain();
        self.engine.clear();
        self.vietnamese.clear();
        self.cancel_prediction();
        self.stop_rescoring();
        self.composed = None;
        self.grid = None;
        self.translation = None;
        self.pending_selection = None;
        self.sentence = None;
        self.notice = None;
        self.word_notice = None;
        self.user_code_undo = None;
        self.highlight = 0;
        self.navigated = false;
        self.panel = None;
        self.hide_candidate_window();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::RouterConfig;
    use yima_core::Engine;
    use yima_dictionary::Dictionary;
    use yima_platform::protocol::{ClientMessage, PROTOCOL_VERSION};

    #[test]
    fn unclassified_session_is_private_and_commits_never_enter_repeat_history() {
        let engine = Engine::new(Dictionary::parse("你\tni\t100\n").unwrap());
        let mut router = Router::new(engine, RouterConfig::default());
        let session = SessionId(901);
        router.handle(ClientMessage::OpenSession {
            session,
            app: None,
            protocol: PROTOCOL_VERSION,
        });
        router.ensure_focus(session);
        assert!(router.is_private());
        assert_eq!(
            router.finalize_commit("测试".into()).as_deref(),
            Some("测试")
        );
        assert!(router.last_committed.is_none());
        assert!(router.finalize_commit("{repeat}".into()).is_none());

        router.handle(ClientMessage::Privacy {
            session,
            private: false,
        });
        assert!(!router.is_private());
        assert_eq!(
            router.finalize_commit("公开".into()).as_deref(),
            Some("公开")
        );
        assert_eq!(router.last_committed.as_deref(), Some("公开"));
        router.handle(ClientMessage::Privacy {
            session,
            private: true,
        });
        assert!(router.finalize_commit("{repeat}".into()).is_none());
        router.finalize_commit("私密".into());
        assert_eq!(router.last_committed.as_deref(), Some("公开"));
    }
}
