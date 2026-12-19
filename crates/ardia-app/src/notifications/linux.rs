use crate::notifications::{
    IconPosted, NotificationResponse, Notifier, PostDone, PostReport, Responder, RichNotification,
    Silent,
};

#[path = "desktop.rs"]
mod desktop;
pub use desktop::*;

#[path = "../notifications_freedesktop.rs"]
pub mod freedesktop;

fn notifier(responder: Option<Responder>) -> freedesktop::DesktopNotifications {
    freedesktop::DesktopNotifications::answering(responder, None)
}

impl PostCancellation {
    const REMOVED: u8 = 2;

    fn remove(&self) {
        self.advance(Self::REMOVED);
    }

    fn cancelled(&self) -> bool {
        matches!(self.state(), Self::CANCELLED | Self::REMOVED)
    }
}
