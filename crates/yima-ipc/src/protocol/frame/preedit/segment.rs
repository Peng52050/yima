use serde::{Deserialize, Serialize};

use crate::candidate::MarkedSegment;

use super::kind::PreeditKind;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreeditSegment {
    pub text: String,
    pub kind: PreeditKind,
}

impl From<&MarkedSegment> for PreeditSegment {
    fn from(segment: &MarkedSegment) -> Self {
        Self {
            text: segment.text.clone(),
            kind: segment.kind.into(),
        }
    }
}
