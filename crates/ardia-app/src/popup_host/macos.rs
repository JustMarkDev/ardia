use ardia_state::TabId;
use ardia_ui::NativeMenuItem;
use ardia_ui::native_popover::PopoverEvent;
use futures::channel::mpsc::UnboundedReceiver;

use crate::AppCoordinator;
use crate::menu_tracking::{note_begin, note_end};
use crate::page_overlays::distance_from_bottom;
use crate::popup_host::{MenuAnswer, MenuBounds, NativePopupHostBridge, PopupHostBridge};

impl PopupHostBridge for NativePopupHostBridge {
    fn popup_menu(&self, items: &[NativeMenuItem], bounds: MenuBounds, answer: MenuAnswer) {
        crate::native_ui::platform::popup(items, bounds, answer);
    }

    fn prepare_popovers(&self) -> bool {
        crate::native_popover::prepare()
    }

    fn show_popover(&self, json: &str) -> Option<UnboundedReceiver<PopoverEvent>> {
        crate::native_popover::show(json)
    }

    fn update_popover(&self, json: &str) {
        crate::native_popover::update(json);
    }

    fn close_popover(&self) {
        crate::native_popover::close();
    }

    fn pointer_from_bottom(&self, app: &AppCoordinator, tab: &TabId) -> Option<f64> {
        let view = app.tab_views(tab)?.page_view?;
        pointer_from_bottom(view.as_ptr().cast())
    }

    fn observe_menus(&self) {
        observe();
    }

    fn switcher_keys_held(&self, binding: ardia_state::shortcuts::Modifiers) -> bool {
        use objc2_app_kit::{NSEvent, NSEventModifierFlags};
        let flags = NSEvent::modifierFlags_class();
        ardia_ui::sidebar::tab_switcher::keys_held(
            binding,
            flags.contains(NSEventModifierFlags::Control),
            flags.contains(NSEventModifierFlags::Command),
            flags.contains(NSEventModifierFlags::Option),
        )
    }
}
fn observe() {
    use std::ptr::NonNull;
    use std::sync::Once;

    use block2::RcBlock;
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        for (notification, began) in [
            ("NSMenuDidBeginTrackingNotification", true),
            ("NSMenuDidEndTrackingNotification", false),
        ] {
            let block = RcBlock::new(move |notification: NonNull<AnyObject>| {
                let root: *const AnyObject = msg_send![notification.as_ref(), object];
                if began {
                    note_begin(root as usize);
                } else {
                    note_end(root as usize);
                }
            });
            crate::note_center::observe_forever(
                crate::note_center::Center::App,
                notification,
                crate::note_center::Queue::Posting,
                &block,
            );
        }
    });
}

fn pointer_from_bottom(view: *mut std::ffi::c_void) -> Option<f64> {
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use objc2_foundation::{NSPoint, NSRect};
    let view = view.cast::<AnyObject>();
    if view.is_null() {
        return None;
    }
    unsafe {
        let window: *mut AnyObject = msg_send![view, window];
        if window.is_null() {
            return None;
        }
        let mouse: NSPoint = msg_send![class!(NSEvent), mouseLocation];
        let in_window: NSPoint = msg_send![window, convertPointFromScreen: mouse];
        let local: NSPoint =
            msg_send![view, convertPoint: in_window, fromView: std::ptr::null_mut::<AnyObject>()];
        let bounds: NSRect = msg_send![view, bounds];
        let flipped: Bool = msg_send![view, isFlipped];
        distance_from_bottom(
            (local.x, local.y),
            (
                bounds.origin.x,
                bounds.origin.y,
                bounds.size.width,
                bounds.size.height,
            ),
            flipped.as_bool(),
        )
    }
}
