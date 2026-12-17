use std::collections::HashSet;

use ardia_platform::OsKind;
use ardia_platform::popup::PopupPolicy;
use ardia_state::WindowId;
use ardia_state::shortcuts::Modifiers;
use ardia_ui::NativeMenuItem;
use ardia_ui::native_popover::PopoverEvent;
use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use parking_lot::Mutex;

use super::{MenuAnswer, MenuBounds, PopupHostBridge};
use crate::AppCoordinator;
use crate::host_window::fake::DesktopProfile;

pub(super) struct FakePopupHostBridge {
    profile: DesktopProfile,
    pub held: Mutex<HashSet<WindowId>>,
    pub popover: Mutex<Option<(String, UnboundedSender<PopoverEvent>)>>,
}

impl FakePopupHostBridge {
    pub fn new(profile: DesktopProfile) -> Self {
        Self {
            profile,
            held: Mutex::default(),
            popover: Mutex::default(),
        }
    }
}

impl PopupPolicy for FakePopupHostBridge {
    fn os(&self) -> OsKind {
        self.profile.os()
    }

    fn native_popovers(&self) -> bool {
        self.os().is_mac()
    }
}

impl PopupHostBridge for FakePopupHostBridge {
    fn popup_menu(&self, items: &[NativeMenuItem], _: MenuBounds, answer: MenuAnswer) {
        answer(items.first().map(|item| item.id.clone()));
    }

    fn show_popover(&self, json: &str) -> Option<UnboundedReceiver<PopoverEvent>> {
        self.close_popover();
        let (sender, receiver) = mpsc::unbounded();
        *self.popover.lock() = Some((json.to_owned(), sender));
        Some(receiver)
    }

    fn update_popover(&self, json: &str) {
        if let Some((shown, _)) = self.popover.lock().as_mut() {
            json.clone_into(shown);
        }
    }

    fn close_popover(&self) {
        if let Some((_, sender)) = self.popover.lock().take() {
            let _ = sender.unbounded_send(PopoverEvent::Closed);
        }
    }

    fn hold_page(&self, _: &AppCoordinator, window: &WindowId) {
        self.held.lock().insert(window.clone());
    }

    fn release_page(&self, window: &WindowId) {
        self.held.lock().remove(window);
    }

    fn forget_window(&self, _: &AppCoordinator, window: &WindowId) {
        self.release_page(window);
    }

    fn switcher_keys_held(&self, _: Modifiers) -> bool {
        false
    }
}
