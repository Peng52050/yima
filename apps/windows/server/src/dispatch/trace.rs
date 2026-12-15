//! 组句按键账（见 [`CompositionTrace`]）：每条消息前后看组句开始还是结束，结束时记一行。

use yima_platform::logs::CompositionTrace;
use yima_platform::protocol::{ClientMessage, ServerMessage};

use super::Router;

impl Router {
    pub(super) fn traced(&mut self, message: ClientMessage) -> Option<ServerMessage> {
        let label = CompositionTrace::message_label(&message);
        let before = !self.engine.composition().is_empty();
        let was_private = self.is_private();
        let reply = self.dispatch(message);
        if was_private || self.is_private() {
            self.trace = None;
            return reply;
        }
        let after = !self.engine.composition().is_empty();
        let app = self.focused_app().map(str::to_owned);
        CompositionTrace::observe(
            &mut self.trace,
            (before, after),
            label,
            reply.as_ref(),
            app.as_deref(),
            self.config.preedit,
        );
        reply
    }
}
