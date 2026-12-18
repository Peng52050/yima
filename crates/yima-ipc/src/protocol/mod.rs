//! Server ↔ 前端壳的 IPC 协议类型。

mod client;
mod codec;
mod indicator;
mod screen_rect;
mod server;
mod session;

pub const PROTOCOL_VERSION: u32 = 11;
pub const SESSION_OPENED_SINCE: u32 = 6;

pub mod frame;
pub mod key;
pub mod linux;

pub use client::{CandidateHit, ClientMessage};
pub use codec::{CodecError, read_message, write_message};
pub use frame::{Frame, PreeditKind, PreeditSegment};
pub use indicator::{IndicatorCommand, IndicatorState};
pub use key::{CaretEdit, KeyEvent, KeyModifiers, KeyOutcome};
pub use screen_rect::ScreenRect;
pub use server::{InputSettings, ServerMessage};
pub use session::{InputPrivacy, SessionId};
