use serde_json::{Value, json};

use super::{BrowserEngine, Extensions, Reply};

impl<E: BrowserEngine + ?Sized> Extensions<'_, E> {
    pub fn list(&self) -> Reply<Value> {
        self.0.call("ac_extensions_list", json!({}))
    }

    pub fn list_summary(&self) -> Reply<Value> {
        self.0
            .call("ac_extensions_list", json!({ "summary": true }))
    }

    pub fn active_grants(&self, ids: &[String]) -> Reply<Value> {
        self.0
            .call("ac_extension_grants_get", json!({ "ids": ids }))
    }

    pub fn install(&self, path: &str) -> Reply<Value> {
        self.0
            .call("ac_extensions_install", json!({ "path": path }))
    }

    pub fn install_crx(&self, path: &str, tab_id: Option<i32>) -> Reply<Value> {
        let args = match tab_id {
            Some(tab_id) => json!({ "path": path, "tabId": tab_id }),
            None => json!({ "path": path }),
        };
        self.0.call("ac_extensions_install_crx", args)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Reply<Value> {
        self.0.call(
            "ac_extensions_set_enabled",
            json!({ "id": id, "enabled": enabled }),
        )
    }

    pub fn uninstall(&self, id: &str) -> Reply<Value> {
        self.0.call("ac_extensions_uninstall", json!({ "id": id }))
    }

    pub fn reload(&self, id: &str) -> Reply<Value> {
        self.0.call("ac_extensions_reload", json!({ "id": id }))
    }

    pub fn configure(&self, id: &str, options: Value) -> Reply<Value> {
        self.0.call(
            "ac_extensions_configure",
            json!({ "id": id, "options": options }),
        )
    }

    pub fn watch_actions(&self) -> Reply<Value> {
        self.0.call("ac_extensions_watch_actions", json!({}))
    }

    pub fn load_health(&self) -> Reply<Value> {
        self.0.call("ac_extensions_load_health", json!({}))
    }
}
