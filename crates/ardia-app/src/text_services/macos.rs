use ardia_ui::primitives::text_editing::TextServices;

use crate::coordinator::AppCoordinator;
use gpui::App;
use std::sync::Arc;

pub mod mac;
mod remote_paste;

pub fn install(cx: &mut App, coordinator: Arc<AppCoordinator>) {
    crate::text_services::install_commands(cx);
    TextServices::install(Arc::new(mac::MacTextServices::new(coordinator)), cx);
    remote_paste::install(cx);
    mac::install_responder_hooks();
}
