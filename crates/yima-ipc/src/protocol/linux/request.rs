use super::LinuxEvent;
use crate::protocol::SessionId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinuxRequest {
    pub session: SessionId,
    pub event: LinuxEvent,
}
