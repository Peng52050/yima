use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaretEdit {
    Back(u32),
    Skip(char),
    DeletePair { opener: char, closer: char },
}
