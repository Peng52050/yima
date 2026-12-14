use serde::{Deserialize, Serialize};

use crate::candidate::MarkedKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreeditKind {
    Typed,
    Rest,
    Corrected,
    AuxCode,
}

impl From<MarkedKind> for PreeditKind {
    fn from(kind: MarkedKind) -> Self {
        match kind {
            MarkedKind::Typed => Self::Typed,
            MarkedKind::Rest => Self::Rest,
            MarkedKind::Corrected => Self::Corrected,
            MarkedKind::AuxCode => Self::AuxCode,
        }
    }
}
