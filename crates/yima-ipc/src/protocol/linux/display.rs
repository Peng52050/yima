use super::DisplayIdentity;
use crate::protocol::SessionId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayAcknowledged {
    pub session: SessionId,
    pub identity: DisplayIdentity,
    pub senses: Vec<(usize, usize)>,
}
