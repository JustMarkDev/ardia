use std::sync::atomic::Ordering;

use serde_json::{Map, Value};

use super::{Client, Msg};

impl Client {
    pub(crate) fn save_after_queued_events(&self, patch: Map<String, Value>) {
        {
            let mut saved = self.saved.lock();
            saved.apply(patch);
            self.revision.fetch_add(1, Ordering::SeqCst);
        }
        self.deliver(Msg::SaveChoice);
    }
}
