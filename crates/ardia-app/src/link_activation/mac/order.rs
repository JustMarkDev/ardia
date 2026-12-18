use super::*;

const NS_WINDOW_BELOW: isize = -1;
const NORMAL_LEVEL: isize = 0;

pub(super) fn snapshot() -> Vec<(Weak<AnyObject>, isize)> {
    with(|order| {
        order
            .placements
            .iter()
            .map(|p| (p.window.clone(), p.below))
            .collect()
    })
}

pub(super) fn push_back() {
    let placements = snapshot();
    let (generation, scheduled_in) = with(|order| (order.raised_generation, order.activation));
    restore(&placements, None);
    soon_on_main(token(), move || {
        let (current, raised) = with(|order| (order.activation, order.raised_generation));
        if current != scheduled_in {
            return;
        }
        if raised == generation && app_active() {
            restore(&placements, None);
        }
        show_hidden();
    });
}

pub(super) fn keep_from_raising() {
    let (windows, scheduled_in) = with(|order| {
        let opened = order.opened.as_ref().and_then(Weak::load);
        let windows: Vec<Retained<AnyObject>> = order
            .placements
            .iter()
            .filter_map(|p| p.window.load())
            .filter(|w| opened.as_ref().is_none_or(|o| !std::ptr::eq(&**o, &**w)))
            .collect();
        (windows, order.activation)
    });
    if !raise::block(&windows) {
        return hide_before_raise();
    }
    show_hidden();
    soon_on_main(token(), move || {
        if with(|order| order.activation) == scheduled_in {
            raise::allow();
        }
    });
}

fn hide_before_raise() {
    show_hidden();
    let placed: Vec<Retained<AnyObject>> = with(|order| {
        order
            .placements
            .iter()
            .filter_map(|p| p.window.load())
            .collect()
    });
    let mut hidden = Vec::new();
    for window in placed {
        let visible: bool = unsafe { msg_send![&*window, isVisible] };
        let alpha: f64 = unsafe { msg_send![&*window, alphaValue] };
        if !visible || alpha != 1.0 {
            continue;
        }
        let _: () = unsafe { msg_send![&*window, setAlphaValue: 0.0f64] };
        hidden.push(Weak::from_retained(&window));
    }
    let scheduled_in = with(|order| {
        order.hidden.extend(hidden);
        order.activation
    });
    later_on_main(
        token(),
        Duration::from_secs_f64(HIDDEN_LIMIT_SECONDS),
        move || {
            if with(|order| order.activation) == scheduled_in {
                show_hidden();
            }
        },
    );
}

pub(super) fn show_hidden() {
    let windows = with(|order| std::mem::take(&mut order.hidden));
    for window in windows.iter().filter_map(Weak::load) {
        let alpha: f64 = unsafe { msg_send![&*window, alphaValue] };
        if alpha == 0.0 {
            let _: () = unsafe { msg_send![&*window, setAlphaValue: 1.0f64] };
        }
    }
}

pub(super) fn keep_others_where_they_were() {
    let ready = with(|order| {
        let opened = order.opened.as_ref()?.load()?;
        let (opened_at, activated_at) = (order.opened_at?, order.activated_at?);
        let apart = if opened_at > activated_at {
            opened_at - activated_at
        } else {
            activated_at - opened_at
        };
        if apart.as_secs_f64() >= PAIRING_SECONDS {
            return None;
        }
        order.opened_at = None;
        Some((
            opened,
            order.kept_early,
            !order.placements.is_empty(),
            order.activation,
        ))
    });
    let Some((opened, kept_early, placed, scheduled_in)) = ready else {
        return;
    };
    if !kept_early && placed {
        report(Kept::OnOpen);
    }
    let placements = snapshot();
    restore(&placements, Some(&opened));
    let opened = Weak::from_retained(&opened);
    soon_on_main(token(), move || {
        if with(|order| order.activation) != scheduled_in || !app_active() {
            return;
        }
        let opened = opened.load();
        restore(&placements, opened.as_deref());
    });
}

fn restore(placements: &[(Weak<AnyObject>, isize)], except: Option<&AnyObject>) {
    for (window, below) in placements.iter().rev() {
        let Some(window) = window.load() else {
            continue;
        };
        if except.is_some_and(|e| std::ptr::eq(e, &*window)) {
            continue;
        }
        let visible: bool = unsafe { msg_send![&*window, isVisible] };
        let mini: bool = unsafe { msg_send![&*window, isMiniaturized] };
        if !visible || mini {
            continue;
        }
        let _: () =
            unsafe { msg_send![&*window, orderWindow: NS_WINDOW_BELOW, relativeTo: *below] };
    }
}

pub(super) fn raise_front_window(placed: &[Retained<AnyObject>], picking_key: bool) {
    if let Some(app) = unsafe { app().as_ref() } {
        raise_front_window_in(app, placed, picking_key);
    }
}

fn raise_front_window_in(app: &AnyObject, placed: &[Retained<AnyObject>], picking_key: bool) {
    let main: Option<Retained<AnyObject>> = unsafe { msg_send![app, mainWindow] };
    let key: Option<Retained<AnyObject>> = unsafe { msg_send![app, keyWindow] };
    let has_key = key.is_some();
    let sender: *const AnyObject = std::ptr::null();
    for window in [main, key].into_iter().flatten() {
        let visible: bool = unsafe { msg_send![&*window, isVisible] };
        let mini: bool = unsafe { msg_send![&*window, isMiniaturized] };
        if visible && !mini {
            let _: () = unsafe { msg_send![&*window, orderFront: sender] };
        }
    }
    if !picking_key || has_key {
        return;
    }
    let mut candidates: Vec<Retained<AnyObject>> = placed.to_vec();
    let ordered: Option<Retained<AnyObject>> = unsafe { msg_send![app, orderedWindows] };
    if let Some(ordered) = ordered {
        let count: usize = unsafe { msg_send![&*ordered, count] };
        for index in 0..count {
            let window: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*ordered, objectAtIndex: index] };
            if let Some(window) = window
                && !placed.iter().any(|p| std::ptr::eq(&**p, &*window))
            {
                candidates.push(window);
            }
        }
    }
    let described: Vec<KeyCandidate> = candidates
        .iter()
        .map(|window| unsafe {
            let level: isize = msg_send![&**window, level];
            KeyCandidate {
                visible: msg_send![&**window, isVisible],
                miniaturized: msg_send![&**window, isMiniaturized],
                can_become_key: msg_send![&**window, canBecomeKeyWindow],
                normal_level: level == NORMAL_LEVEL,
                browser: steady_browser(window),
                on_active_space: msg_send![&**window, isOnActiveSpace],
            }
        })
        .collect();
    let Some(picked) = pick_key(has_key, &described) else {
        return;
    };
    let _: () = unsafe { msg_send![&*candidates[picked], makeKeyAndOrderFront: sender] };
    report(Kept::KeyRestored);
}

pub(super) fn placements(list: &[Listed]) -> Vec<Placement> {
    let own = unsafe { getpid() };
    let app = app();
    let mut above: Option<i64> = None;
    let mut result = Vec::new();
    for info in list.iter().filter(|info| info.layer == 0) {
        let number = info.number;
        if info.owner != own {
            above = Some(number);
            continue;
        }
        let Some(above) = above else {
            continue;
        };
        if app.is_null() {
            continue;
        }
        let window: Option<Retained<AnyObject>> =
            unsafe { msg_send![app, windowWithWindowNumber: number as isize] };
        if let Some(window) = window {
            result.push(Placement {
                window: Weak::from_retained(&window),
                below: above as isize,
            });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::runtime::NSObject;
    use objc2::{AnyThread, DefinedClass, Message, define_class};
    use objc2_foundation::NSArray;

    #[derive(Default)]
    struct Calls {
        has_key: bool,
        raises: Cell<usize>,
        ordered: Cell<usize>,
        space: Cell<usize>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "ArdiaLinkActivationProbe"]
        #[ivars = Calls]
        struct Probe;

        impl Probe {
            #[unsafe(method_id(mainWindow))]
            fn main_window(&self) -> Retained<Self> {
                self.retain()
            }

            #[unsafe(method_id(keyWindow))]
            fn key_window(&self) -> Option<Retained<Self>> {
                self.ivars().has_key.then(|| self.retain())
            }

            #[unsafe(method(orderFront:))]
            fn order_front(&self, _sender: *const AnyObject) {
                let raises = &self.ivars().raises;
                raises.set(raises.get() + 1);
            }

            #[unsafe(method_id(orderedWindows))]
            fn ordered_windows(&self) -> Retained<NSArray<Self>> {
                let ordered = &self.ivars().ordered;
                ordered.set(ordered.get() + 1);
                NSArray::from_slice(&[self])
            }

            #[unsafe(method(isOnActiveSpace))]
            fn on_active_space(&self) -> bool {
                let space = &self.ivars().space;
                space.set(space.get() + 1);
                true
            }

            #[unsafe(method(isVisible))]
            fn visible(&self) -> bool {
                true
            }

            #[unsafe(method(isMiniaturized))]
            fn miniaturized(&self) -> bool {
                false
            }

            #[unsafe(method(level))]
            fn level(&self) -> isize {
                NORMAL_LEVEL
            }

            #[unsafe(method(canBecomeKeyWindow))]
            fn can_become_key(&self) -> bool {
                true
            }
        }
    );

    #[test]
    fn only_a_missing_key_window_needs_candidate_queries() {
        for (has_key, picking_key, expected) in
            [(false, false, 0), (false, true, 1), (true, true, 0)]
        {
            let this = Probe::alloc().set_ivars(Calls {
                has_key,
                ..Calls::default()
            });
            let app: Retained<Probe> = unsafe { msg_send![super(this), init] };
            raise_front_window_in(&app, &[], picking_key);
            let calls = app.ivars();
            let raises = calls.raises.get();
            let ordered = calls.ordered.get();
            let space = calls.space.get();
            eprintln!(
                "has_key={has_key} picking_key={picking_key}\norderFront={raises} orderedWindows={ordered} isOnActiveSpace={space}"
            );
            assert_eq!(raises, 1 + usize::from(has_key));
            assert_eq!((ordered, space), (expected, expected));
        }
    }
}
