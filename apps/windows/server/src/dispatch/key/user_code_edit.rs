//! 当前高亮个人形码词的显式删除。无目标时不抢宿主组合键。

use yima_core::candidate::arrows::Focus;
use yima_platform::protocol::KeyEvent;

use super::Effect;
use crate::dispatch::{Router, composed::Composed};

impl Router {
    pub(super) fn apply_user_code_edit_key(&mut self, event: &KeyEvent) -> Option<Effect> {
        if !self
            .config
            .delete_user_code_word
            .is_some_and(|combo| combo.matches(event))
        {
            self.user_code_undo = None;
            return None;
        }
        if self.engine.privacy() == yima_core::InputPrivacy::Password
            || event.modifiers.english_mode
            || event.modifiers.vietnamese_mode
            || !self.vietnamese.is_empty()
            || self.panel_open()
            || self.focus != Focus::Candidates
            || self.focused.is_none()
        {
            self.user_code_undo = None;
            return Some(Effect::Passthrough);
        }

        if let Some(undo) = self.user_code_undo.as_ref()
            && self.engine.can_restore_exact_user_code_word(undo)
        {
            if event.repeat {
                return Some(Effect::Navigated);
            }
            let undo = self.user_code_undo.take().expect("checked undo receipt");
            return Some(match self.engine.restore_exact_user_code_word(&undo) {
                Ok(true) => {
                    self.notice = Some(undo.restored_notice());
                    Effect::Changed(None)
                }
                Ok(false) | Err(_) => {
                    self.notice = Some(yima_core::CodeWordUndo::restore_failed_notice());
                    Effect::Navigated
                }
            });
        }
        self.user_code_undo = None;

        // 必须是当前缓冲刚生成的候选快照：纯文本页面、待提交的旧帧和拼音行焦点均不作为删除依据。
        let Some(Composed::Candidates {
            spelling,
            shape_edit_scope: Some((session, scheme)),
            ..
        }) = &self.composed
        else {
            return Some(Effect::Passthrough);
        };
        let composition = self.engine.composition();
        if self.focused != Some(*session)
            || self.engine.code_scheme().map(|scheme| scheme.key.as_str()) != Some(scheme.as_str())
            || spelling.text != composition.text()
            || spelling.cursor != composition.cursor()
        {
            return Some(Effect::Passthrough);
        }
        let Some(candidate) = self.layout_candidate(self.highlight) else {
            return Some(Effect::Passthrough);
        };
        if event.repeat {
            return Some(if self.engine.can_remove_exact_user_code_word(&candidate) {
                Effect::Navigated
            } else {
                Effect::Passthrough
            });
        }
        Some(match self.engine.remove_exact_user_code_word(&candidate) {
            Ok(Some(undo)) => {
                self.notice = Some(undo.removed_notice());
                self.user_code_undo = Some(undo);
                Effect::Changed(None)
            }
            Ok(None) => Effect::Passthrough,
            Err(_) => {
                self.notice = Some(yima_core::CodeWordUndo::remove_failed_notice());
                Effect::Navigated
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::RouterConfig;
    use yima_core::{CodeScheme, Engine};
    use yima_dictionary::{CodeTable, Dictionary};
    use yima_learning::FrequencyLearner;
    use yima_platform::{
        KeyCombo,
        protocol::{
            ClientMessage, KeyModifiers, KeyOutcome, PROTOCOL_VERSION, ServerMessage, SessionId,
        },
    };

    #[test]
    fn only_live_exact_personal_highlight_consumes_shortcut_and_repeat_does_not_undo() {
        let dir =
            std::env::temp_dir().join(format!("yima-exact-edit-router-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let words = dir.join("user-code-words.tsv");
        let original = "wubi\t甲乙\tabcd\nother\t甲乙\tzzzz\n";
        std::fs::write(&words, original).unwrap();

        let mut engine = Engine::new(Dictionary::parse("你\tni\t10\n").unwrap()).with_learner(
            Box::new(FrequencyLearner::from_path(dir.join("frequency.tsv")).unwrap()),
        );
        engine.set_code_scheme(Some(CodeScheme::new(
            "wubi".to_owned(),
            CodeTable::parse("工\tzzzz\t100\n").unwrap(),
        )));
        engine.set_phonetic(false);
        let mut router = Router::new(
            engine,
            RouterConfig {
                delete_user_code_word: Some(KeyCombo::DELETE_USER_CODE_WORD_DEFAULT),
                ..RouterConfig::default()
            },
        );
        let session = SessionId(47);
        router.handle(ClientMessage::OpenSession {
            session,
            app: None,
            protocol: PROTOCOL_VERSION,
        });
        router.handle(ClientMessage::Privacy {
            session,
            private: false,
        });
        let shortcut = |repeat: bool| {
            let mut event = KeyEvent::new(
                b'S' as u32,
                Some('s'),
                KeyModifiers {
                    ctrl: true,
                    shift: true,
                    ..KeyModifiers::default()
                },
            );
            event.repeat = repeat;
            event
        };
        let send = |router: &mut Router, event| {
            let reply = router.handle(ClientMessage::Key { session, event });
            let Some(ServerMessage::KeyResult {
                outcome, commit, ..
            }) = reply
            else {
                panic!("expected key result");
            };
            assert!(commit.is_none());
            outcome
        };
        assert_eq!(send(&mut router, shortcut(false)), KeyOutcome::Passthrough);
        for key in "abc".chars() {
            send(
                &mut router,
                KeyEvent::new(key as u32, Some(key), KeyModifiers::default()),
            );
        }
        assert_eq!(send(&mut router, shortcut(false)), KeyOutcome::Passthrough);
        send(
            &mut router,
            KeyEvent::new(b'D' as u32, Some('d'), KeyModifiers::default()),
        );
        assert_eq!(send(&mut router, shortcut(false)), KeyOutcome::Consumed);
        assert_eq!(
            std::fs::read_to_string(&words).unwrap(),
            "other\t甲乙\tzzzz\n"
        );
        assert_eq!(send(&mut router, shortcut(true)), KeyOutcome::Consumed);
        assert_eq!(
            std::fs::read_to_string(&words).unwrap(),
            "other\t甲乙\tzzzz\n"
        );
        assert_eq!(send(&mut router, shortcut(false)), KeyOutcome::Consumed);
        assert_eq!(std::fs::read_to_string(&words).unwrap(), original);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
