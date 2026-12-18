pub(super) fn order_window_inactive(native: ardia_engine::NativeWindowHandle) -> bool {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    let window = native.0.cast::<AnyObject>();
    if window.is_null() {
        return false;
    }
    let app: *mut AnyObject = unsafe { msg_send![class!(NSApplication), sharedApplication] };
    let key: *mut AnyObject = if app.is_null() {
        std::ptr::null_mut()
    } else {
        unsafe { msg_send![app, keyWindow] }
    };
    let ordered = order_window_inactive_with(window, key);
    if ordered {
        flush_ca_transaction();
    }
    ordered
}

fn order_window_inactive_with(
    window: *mut objc2::runtime::AnyObject,
    key: *mut objc2::runtime::AnyObject,
) -> bool {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    if window.is_null() {
        return false;
    }
    unsafe {
        let visible: bool = msg_send![window, isVisible];
        if visible {
            return true;
        }
        if !key.is_null() && key != window {
            let key_number: isize = msg_send![key, windowNumber];
            if key_number > 0 {
                let _: () = msg_send![window, orderWindow: -1isize, relativeTo: key_number];
                return true;
            }
        }
        let _: () = msg_send![window, orderFront: std::ptr::null_mut::<AnyObject>()];
    }
    true
}

pub(super) fn flush_ca_transaction() {
    use objc2::{class, msg_send};
    unsafe {
        let _: () = msg_send![class!(CATransaction), flush];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_window_inactive_orders_front_or_below_key_without_reordering_visible() {
        use objc2::rc::Retained;
        use objc2::runtime::{AnyObject, NSObject};
        use objc2::{AnyThread, DefinedClass, define_class, msg_send};
        use std::cell::Cell;

        struct Calls {
            visible: Cell<bool>,
            number: isize,
            order_front: Cell<u32>,
            order_below: Cell<Option<(isize, isize)>>,
        }

        define_class!(
            #[unsafe(super(NSObject))]
            #[ivars = Calls]
            struct WindowProbe;

            impl WindowProbe {
                #[unsafe(method(isVisible))]
                fn is_visible(&self) -> bool {
                    self.ivars().visible.get()
                }

                #[unsafe(method(windowNumber))]
                fn window_number(&self) -> isize {
                    self.ivars().number
                }

                #[unsafe(method(orderFront:))]
                fn order_front(&self, _sender: *const AnyObject) {
                    self.ivars()
                        .order_front
                        .set(self.ivars().order_front.get() + 1);
                    self.ivars().visible.set(true);
                }

                #[unsafe(method(orderWindow:relativeTo:))]
                fn order_window(&self, mode: isize, relative_to: isize) {
                    self.ivars().order_below.set(Some((mode, relative_to)));
                    self.ivars().visible.set(true);
                }
            }
        );

        let make = |visible: bool, number: isize| -> Retained<WindowProbe> {
            let alloc = WindowProbe::alloc().set_ivars(Calls {
                visible: Cell::new(visible),
                number,
                order_front: Cell::new(0),
                order_below: Cell::new(None),
            });
            unsafe { msg_send![super(alloc), init] }
        };

        assert!(!order_window_inactive_with(
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ));

        let no_key = make(false, 10);
        assert!(order_window_inactive_with(
            Retained::as_ptr(&no_key).cast_mut().cast(),
            std::ptr::null_mut(),
        ));
        assert_eq!(no_key.ivars().order_front.get(), 1);
        assert_eq!(no_key.ivars().order_below.get(), None);

        assert!(order_window_inactive_with(
            Retained::as_ptr(&no_key).cast_mut().cast(),
            std::ptr::null_mut(),
        ));
        assert_eq!(no_key.ivars().order_front.get(), 1);

        let behind = make(false, 11);
        let key = make(true, 42);
        assert!(order_window_inactive_with(
            Retained::as_ptr(&behind).cast_mut().cast(),
            Retained::as_ptr(&key).cast_mut().cast(),
        ));
        assert_eq!(behind.ivars().order_front.get(), 0);
        assert_eq!(behind.ivars().order_below.get(), Some((-1, 42)));
    }
}
