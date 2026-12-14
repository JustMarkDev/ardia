use super::History;
use crate::{BrowserEngine, Reply};
use serde_json::{Value, json};

impl<E: BrowserEngine + ?Sized> History<'_, E> {
    pub fn query(&self, max_urls: u32, max_visits: u32) -> Reply<Value> {
        self.0.call(
            "ac_history_query",
            json!({ "maxUrls": max_urls, "maxVisits": max_visits }),
        )
    }

    pub fn query_raw(&self, max_urls: u32, max_visits: u32) -> Reply<Vec<u8>> {
        self.0.engine.call_service_raw(
            "ac_history_query",
            self.0.profile_dir,
            &json!({ "maxUrls": max_urls, "maxVisits": max_visits }).to_string(),
        )
    }

    pub fn add(&self, pages: Value, tolerance_ms: f64) -> Reply<Value> {
        self.0.call(
            "ac_history_add",
            json!({ "pages": pages, "toleranceMs": tolerance_ms }),
        )
    }

    pub fn import(&self, rows: Value) -> Reply<Value> {
        self.0.call("ac_history_import", json!({ "rows": rows }))
    }

    pub fn delete_urls(&self, urls: &[String]) -> Reply<Value> {
        self.0
            .call("ac_history_delete_urls", json!({ "urls": urls }))
    }

    pub fn watch(&self) -> Reply<Value> {
        self.0.call("ac_history_watch", json!({}))
    }
}
