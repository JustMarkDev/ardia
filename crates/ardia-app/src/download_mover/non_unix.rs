use std::path::PathBuf;

use ardia_engine::DownloadItem;
use parking_lot::Mutex;
use serde_json::Value;

use super::{DownloadMover, Identity, Inner, MoveResult};

pub(super) struct State;

impl State {
    pub(super) fn new(_home: PathBuf) -> Self {
        Self
    }

    pub(super) fn recover_entry(
        &self,
        _inner: &Mutex<Inner>,
        _id: &str,
        _entry: &Value,
    ) -> Result<Option<String>, ()> {
        Ok(None)
    }
}

impl DownloadMover {
    pub(super) fn relocate(
        &self,
        _id: &str,
        _record: &DownloadItem,
        _identity: &Identity,
        _approved: &[Vec<String>],
        _path: &str,
        _folder: &str,
    ) -> MoveResult {
        MoveResult::failure("failed")
    }
}
