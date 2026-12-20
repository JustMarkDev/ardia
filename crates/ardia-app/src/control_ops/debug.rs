use serde_json::{Value, json};

use super::table::{SocketMethod, method};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const METHODS: &[SocketMethod] = &[method! {
    "debug.windows", false, Now(windows), "{ windows: [{ category, platform_key, platform_main, gpui_active, ardia_focused, visible, display_link_attached, drawables_parked, pending_presents, first_frame_drawn, frame_count, last_frame_age_ms, queued_keys }] }",
    "Health of every open window, private ones included, by category only (main, little, private, settings, onboarding, import, intro, inspector): whether the platform and Ardia agree on the key window, whether frames are drawing and presenting, and how many keys wait in its search field. Never a window id, URL or title. Plugins can't call it",
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}];

pub fn socket_only(method: &str) -> bool {
    METHODS.iter().any(|socket| socket.name == method)
}

fn windows(_: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    Ok(crate::window_watch::windows_json())
}
