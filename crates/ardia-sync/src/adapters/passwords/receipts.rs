use ardia_state::sync_engine::IndexMap;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct PasswordReceipts {
    pub(super) rows: IndexMap<String, String>,
    pub(super) stamp: String,
    pub(super) continuing: bool,
}

impl PasswordReceipts {
    pub(super) fn allows_replacement(&self, stamp: &str) -> bool {
        self.stamp.as_str() < stamp || (self.continuing && self.stamp == stamp)
    }

    pub(super) fn note_attempt(&mut self, stamp: &str, continuing: bool) {
        if self.stamp.as_str() <= stamp {
            self.stamp = stamp.to_owned();
            self.continuing = continuing;
        }
    }
}

pub(super) type PartialRevisions = IndexMap<String, PasswordReceipts>;
