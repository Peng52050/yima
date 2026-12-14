use serde::{Deserialize, Serialize};

use crate::candidate::SurroundingText;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSurrounding {
    pub before: String,
    pub after: String,
}

impl From<AppSurrounding> for SurroundingText {
    fn from(value: AppSurrounding) -> Self {
        Self {
            before: value.before,
            after: value.after,
        }
    }
}
