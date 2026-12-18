use serde::{Deserialize, Serialize};

use super::indicator::IndicatorCommand;
use super::key::KeyEvent;
use super::screen_rect::ScreenRect;
use super::session::{InputPrivacy, SessionId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientMessage {
    OpenSession {
        session: SessionId,
        #[serde(default)]
        app: Option<String>,
        #[serde(default)]
        protocol: u32,
    },
    Key {
        session: SessionId,
        event: KeyEvent,
    },
    Commit {
        session: SessionId,
    },
    Poll {
        session: SessionId,
    },
    Surrounding {
        session: SessionId,
        text: String,
    },
    Privacy {
        session: SessionId,
        private: bool,
    },
    PrivacyLevel {
        session: SessionId,
        level: InputPrivacy,
    },
    Selection {
        session: SessionId,
        request: u64,
        text: String,
        rect: ScreenRect,
    },
    PositionCandidates {
        session: SessionId,
        rect: ScreenRect,
    },
    HideCandidates {
        session: SessionId,
    },
    CandidateHit {
        session: SessionId,
        hit: CandidateHit,
    },
    ModeChanged {
        session: SessionId,
        english: bool,
        #[serde(default)]
        vietnamese: bool,
    },
    SyncMode {
        session: SessionId,
    },
    ImeSwitched {
        session: SessionId,
    },
    Indicator {
        session: SessionId,
        command: IndicatorCommand,
    },
    /// 请求服务端立即从磁盘热重载已编译二进制资源（替代运行期轮询）。
    ReloadBinaries {
        session: SessionId,
    },
    CloseSession {
        session: SessionId,
    },
}

impl ClientMessage {
    pub fn session_mut(&mut self) -> &mut SessionId {
        match self {
            Self::OpenSession { session, .. }
            | Self::Key { session, .. }
            | Self::Commit { session }
            | Self::Poll { session }
            | Self::Surrounding { session, .. }
            | Self::Privacy { session, .. }
            | Self::PrivacyLevel { session, .. }
            | Self::Selection { session, .. }
            | Self::PositionCandidates { session, .. }
            | Self::HideCandidates { session }
            | Self::CandidateHit { session, .. }
            | Self::ModeChanged { session, .. }
            | Self::SyncMode { session }
            | Self::ImeSwitched { session }
            | Self::Indicator { session, .. }
            | Self::ReloadBinaries { session }
            | Self::CloseSession { session } => session,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CandidateHit {
    Candidate(usize),
    Translation { candidate: usize, sense: usize },
    Page(isize),
}
