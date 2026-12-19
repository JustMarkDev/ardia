use std::sync::Weak;

use ardia_webkit::host::{Host, PageHost};
use ardia_webkit::plugin_bridge::WebKitPlan;
use serde_json::Value;

use crate::coordinator::AppCoordinator;
use crate::webkit::host::{Adapter, capture};
use crate::webkit::notifications;

impl Host for Adapter {
    fn coordinator(&self) -> Option<std::sync::Arc<dyn PageHost>> {
        Some(notifications::coordinator()?)
    }
}

impl PageHost for AppCoordinator {
    fn capture(&self, profile: String, origin: String, id: u64) {
        capture(self, profile, origin, id);
    }
}

pub(crate) fn post_plugin_scripts(_: &Weak<AppCoordinator>, _: &str, _: WebKitPlan) {}

pub(crate) fn post_plugin_frame(_: &Weak<AppCoordinator>, _: &str, _: Value) {}

pub(crate) fn install_notification_responder(_: impl FnOnce() -> crate::notifications::Responder) {}

pub(crate) fn activate_on_click(_: &str) {}
