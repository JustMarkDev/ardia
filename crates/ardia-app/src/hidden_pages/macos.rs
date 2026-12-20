use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;

use ardia_engine::{EngineTabId, EngineWindowId};
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_foundation::NSRect;

use crate::coordinator::AppCoordinator;

const FILLS_SUPERVIEW: usize = 2 | 16;
const FRAME_CHANGED: &str = "NSViewFrameDidChangeNotification";

type ShelfEntry = (Weak<AnyObject>, Retained<AnyObject>);

#[derive(Default)]
struct ShownSlots {
    slots: Vec<usize>,
    watched: Vec<(Weak<AnyObject>, Retained<AnyObject>)>,
}

thread_local! {
    static SHELVES: RefCell<HashMap<usize, ShelfEntry>> = RefCell::new(HashMap::new());
    static PARKED: RefCell<HashMap<EngineTabId, (usize, Retained<AnyObject>)>> = RefCell::new(HashMap::new());
    static SHOWN: RefCell<HashMap<usize, ShownSlots>> = RefCell::new(HashMap::new());
}

fn is_drawn(rect: NSRect) -> bool {
    [
        rect.origin.x,
        rect.origin.y,
        rect.size.width,
        rect.size.height,
    ]
    .into_iter()
    .all(f64::is_finite)
        && rect.size.width >= 1.0
        && rect.size.height >= 1.0
}

pub fn page_area(host_bounds: NSRect, shown: &[NSRect]) -> Option<NSRect> {
    let (mut left, mut top, mut right, mut bottom) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for rect in shown.iter().copied().filter(|rect| is_drawn(*rect)) {
        left = left.min(rect.origin.x);
        top = top.min(rect.origin.y);
        right = right.max(rect.origin.x + rect.size.width);
        bottom = bottom.max(rect.origin.y + rect.size.height);
    }
    let left = left.max(host_bounds.origin.x);
    let top = top.max(host_bounds.origin.y);
    let right = right.min(host_bounds.origin.x + host_bounds.size.width);
    let bottom = bottom.min(host_bounds.origin.y + host_bounds.size.height);
    let area = NSRect::new(
        objc2_foundation::NSPoint::new(left, top),
        objc2_foundation::NSSize::new(right - left, bottom - top),
    );
    is_drawn(area).then_some(area)
}

fn shown_frames(host: &AnyObject, slots: &[(Weak<AnyObject>, Retained<AnyObject>)]) -> Vec<NSRect> {
    slots
        .iter()
        .filter_map(|(slot, _)| slot.load())
        .filter_map(|slot| unsafe {
            let inside: Bool = msg_send![&*slot, isDescendantOf: host];
            if !inside.as_bool() {
                return None;
            }
            let bounds: NSRect = msg_send![&*slot, bounds];
            let rect: NSRect = msg_send![host, convertRect: bounds, fromView: &*slot];
            Some(rect)
        })
        .collect()
}

fn fit_shelf(host_key: usize) {
    let Some((host, shelf)) = SHELVES.with(|shelves| {
        shelves
            .borrow()
            .get(&host_key)
            .and_then(|(host, shelf)| Some((host.load()?, shelf.clone())))
    }) else {
        return;
    };
    let frames = SHOWN.with(|shown| {
        shown
            .borrow()
            .get(&host_key)
            .map(|shown| shown_frames(&host, &shown.watched))
            .unwrap_or_default()
    });
    let host_bounds: NSRect = unsafe { msg_send![&*host, bounds] };
    let Some(area) = page_area(host_bounds, &frames) else {
        return;
    };
    unsafe {
        let current: NSRect = msg_send![&*shelf, frame];
        if current != area {
            let _: () = msg_send![&*shelf, setFrame: area];
        }
    }
}

fn stop_watching(watched: Vec<(Weak<AnyObject>, Retained<AnyObject>)>) {
    let Some(center) = crate::note_center::center(crate::note_center::Center::App) else {
        return;
    };
    for (_, token) in watched {
        unsafe {
            let _: () = msg_send![&*center, removeObserver: &*token];
        }
    }
}

pub fn follow_shown_pages(host: *mut c_void, pages: &[*mut c_void]) {
    let host = host.cast::<AnyObject>();
    if host.is_null() {
        return;
    }
    let host_key = host as usize;
    let slots: Vec<Retained<AnyObject>> = pages
        .iter()
        .filter(|page| !page.is_null())
        .filter_map(|page| unsafe {
            let superview: *mut AnyObject = msg_send![page.cast::<AnyObject>(), superview];
            Retained::retain(superview)
        })
        .filter(|slot| !std::ptr::eq(Retained::as_ptr(slot), host))
        .collect();
    let keys: Vec<usize> = slots
        .iter()
        .map(|slot| Retained::as_ptr(slot) as usize)
        .collect();
    let same = SHOWN.with(|shown| {
        shown.borrow().get(&host_key).is_some_and(|known| {
            known.slots == keys && known.watched.iter().all(|(slot, _)| slot.load().is_some())
        })
    });
    if !same {
        let old = SHOWN.with(|shown| shown.borrow_mut().remove(&host_key));
        stop_watching(old.map(|old| old.watched).unwrap_or_default());
        let center = crate::note_center::center(crate::note_center::Center::App);
        let mut watched = Vec::new();
        for slot in &slots {
            let Some(center) = center.as_deref() else {
                break;
            };
            unsafe {
                let _: () = msg_send![&**slot, setPostsFrameChangedNotifications: Bool::YES];
            }
            let refit = block2::RcBlock::new(move |_note: std::ptr::NonNull<AnyObject>| {
                fit_shelf(host_key)
            });
            if let Some(token) = crate::note_center::observe_on(
                center,
                FRAME_CHANGED,
                Some(slot),
                crate::note_center::Queue::Posting,
                &refit,
            ) {
                watched.push((Weak::from_retained(slot), token));
            }
        }
        SHOWN.with(|shown| {
            shown.borrow_mut().insert(
                host_key,
                ShownSlots {
                    slots: keys,
                    watched,
                },
            )
        });
    }
    fit_shelf(host_key);
}

pub fn shelf_frame(host: *mut c_void) -> Option<NSRect> {
    SHELVES.with(|shelves| {
        shelves
            .borrow()
            .get(&(host as usize))
            .map(|(_, shelf)| unsafe { msg_send![&**shelf, frame] })
    })
}

fn shelf_in(host: *mut c_void) -> Option<Retained<AnyObject>> {
    let host = host.cast::<AnyObject>();
    if host.is_null() {
        return None;
    }
    let host_retained = unsafe { Retained::retain(host) }?;
    let host_key = host as usize;
    let stale = SHELVES.with(|shelves| {
        let mut shelves = shelves.borrow_mut();
        match shelves.get(&host_key) {
            Some((weak_host, shelf))
                if weak_host
                    .load()
                    .is_some_and(|live| std::ptr::eq(Retained::as_ptr(&live), host)) =>
            {
                Ok(Some(shelf.clone()))
            }
            Some(_) => {
                let removed = shelves.remove(&host_key).map(|(_, shelf)| shelf);
                Err(removed)
            }
            None => Ok(None),
        }
    });
    match stale {
        Ok(Some(shelf)) => return Some(shelf),
        Ok(None) => {}
        Err(old_shelf) => {
            let shown = SHOWN.with(|shown| shown.borrow_mut().remove(&host_key));
            stop_watching(shown.map(|shown| shown.watched).unwrap_or_default());
            PARKED.with(|parked| {
                parked
                    .borrow_mut()
                    .retain(|_, (parked_host, _)| *parked_host != host_key)
            });
            if let Some(old_shelf) = old_shelf {
                unsafe {
                    let _: () = msg_send![&*old_shelf, removeFromSuperview];
                }
            }
        }
    }
    let shelf: Retained<AnyObject> = unsafe { msg_send![class!(NSView), new] };
    unsafe {
        let bounds: NSRect = msg_send![&*host_retained, bounds];
        let _: () = msg_send![&*shelf, setFrame: bounds];
        let _: () = msg_send![&*shelf, setAutoresizingMask: FILLS_SUPERVIEW];
        let _: () = msg_send![&*shelf, setHidden: Bool::YES];
        let _: () = msg_send![&*host_retained, addSubview: &*shelf];
    }
    let weak_host = Weak::from_retained(&host_retained);
    SHELVES.with(|shelves| {
        shelves
            .borrow_mut()
            .insert(host_key, (weak_host, shelf.clone()));
    });
    fit_shelf(host_key);
    Some(shelf)
}

pub fn park(host: *mut c_void, tab: EngineTabId, page: *mut c_void, shown_first: bool) {
    let page = page.cast::<AnyObject>();
    if page.is_null() || host.is_null() {
        return;
    }
    let Some(host_retained) = (unsafe { Retained::retain(host.cast::<AnyObject>()) }) else {
        return;
    };
    let Some(kept) = (unsafe { Retained::retain(page) }) else {
        return;
    };
    let homeless = unsafe {
        let superview: *mut AnyObject = msg_send![&*kept, superview];
        superview.is_null()
    };
    if !homeless {
        return;
    }
    let Some(shelf) = shelf_in(host) else {
        return;
    };
    unsafe {
        let bounds: NSRect = msg_send![&*shelf, bounds];
        let _: () = msg_send![&*kept, setFrame: bounds];
        let _: () = msg_send![&*kept, setAutoresizingMask: FILLS_SUPERVIEW];
        if shown_first {
            let _: () = msg_send![&*host_retained, addSubview: &*kept];
        }
        let _: () = msg_send![&*shelf, addSubview: &*kept];
    }
    let previous = PARKED.with(|parked| parked.borrow_mut().insert(tab, (host as usize, kept)));
    if let Some((old_host, old_page)) = previous
        && !std::ptr::eq(Retained::as_ptr(&old_page), page)
        && let Some(old_shelf) =
            SHELVES.with(|shelves| shelves.borrow().get(&old_host).map(|(_, s)| s.clone()))
    {
        unsafe {
            let superview: *mut AnyObject = msg_send![&*old_page, superview];
            if std::ptr::eq(superview, &*old_shelf) {
                let _: () = msg_send![&*old_page, removeFromSuperview];
            }
        }
    }
}

pub fn release_closed(still_bound: impl Fn(EngineTabId) -> bool) {
    let gone: Vec<(usize, Retained<AnyObject>)> = PARKED.with(|parked| {
        let mut parked = parked.borrow_mut();
        let closed: Vec<EngineTabId> = parked
            .keys()
            .copied()
            .filter(|tab| !still_bound(*tab))
            .collect();
        closed
            .into_iter()
            .filter_map(|tab| parked.remove(&tab))
            .collect()
    });
    for (host, page) in gone {
        let Some(shelf) =
            SHELVES.with(|shelves| shelves.borrow().get(&host).map(|(_, s)| s.clone()))
        else {
            continue;
        };
        unsafe {
            let superview: *mut AnyObject = msg_send![&*page, superview];
            if std::ptr::eq(superview, &*shelf) {
                let _: () = msg_send![&*page, removeFromSuperview];
            }
        }
    }
}

pub fn forget_host(host: *mut c_void) {
    let shown = SHOWN.with(|shown| shown.borrow_mut().remove(&(host as usize)));
    stop_watching(shown.map(|shown| shown.watched).unwrap_or_default());
    let Some((_, shelf)) = SHELVES.with(|shelves| shelves.borrow_mut().remove(&(host as usize)))
    else {
        return;
    };
    PARKED.with(|parked| {
        parked
            .borrow_mut()
            .retain(|_, (parked_host, _)| *parked_host != host as usize)
    });
    unsafe {
        let _: () = msg_send![&*shelf, removeFromSuperview];
    }
}

pub fn parked_count() -> usize {
    PARKED.with(|parked| parked.borrow().len())
}

pub fn shelf_count() -> usize {
    SHELVES.with(|shelves| shelves.borrow().len())
}

impl AppCoordinator {
    pub(crate) fn park_hidden_page(
        &self,
        engine_window: EngineWindowId,
        engine_tab: EngineTabId,
        opened_into_empty_strip: bool,
    ) {
        let (Some(side), Some(engine)) = (self.side(), self.engine()) else {
            return;
        };
        let Some(host) = side
            .borrow()
            .hosted
            .get(&engine_window)
            .map(|(_, view)| view.handle().as_ptr())
        else {
            return;
        };
        let cached = side
            .borrow()
            .views
            .get(&engine_tab)
            .map(|view| view.handle().as_ptr());
        let page = match cached {
            Some(page) => page,
            None => match engine.native_view_handle(engine_tab) {
                Ok(view) => {
                    let page = view.handle().as_ptr();
                    side.borrow_mut().views.insert(engine_tab, view);
                    page
                }
                Err(problem) => {
                    log::debug!("a hidden page has no view to keep in its window: {problem}");
                    return;
                }
            },
        };
        park(host, engine_tab, page, opened_into_empty_strip);
    }

    pub(crate) fn follow_shown_pages(&self, engine_window: EngineWindowId, shown: &[EngineTabId]) {
        let Some(side) = self.side() else {
            return;
        };
        let side = side.borrow();
        let Some(host) = side
            .hosted
            .get(&engine_window)
            .map(|(_, view)| view.handle().as_ptr())
        else {
            return;
        };
        let pages: Vec<*mut c_void> = shown
            .iter()
            .filter_map(|tab| side.views.get(tab).map(|view| view.handle().as_ptr()))
            .collect();
        drop(side);
        follow_shown_pages(host, &pages);
    }

    pub(crate) fn release_closed_hidden_pages(&self) {
        let bound: std::collections::HashSet<EngineTabId> = self
            .bridge
            .lock()
            .tabs
            .iter()
            .map(|(_, tab)| *tab)
            .collect();
        release_closed(|tab| bound.contains(&tab));
    }

    pub(crate) fn forget_hidden_page_shelf(&self, engine_window: EngineWindowId) {
        if let Some(host) = self.side().and_then(|side| {
            side.borrow()
                .hosted
                .get(&engine_window)
                .map(|(_, view)| view.handle().as_ptr())
        }) {
            forget_host(host);
        }
    }
}

#[cfg(test)]
mod tests {
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    use super::page_area;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }

    #[test]
    fn the_page_area_is_the_shown_slot_not_the_whole_window() {
        let window = rect(0.0, 0.0, 1280.0, 800.0);
        assert_eq!(
            page_area(window, &[rect(199.0, 0.0, 1081.0, 741.0)]),
            Some(rect(199.0, 0.0, 1081.0, 741.0))
        );
    }

    #[test]
    fn a_split_covers_every_shown_pane() {
        let window = rect(0.0, 0.0, 1280.0, 800.0);
        assert_eq!(
            page_area(
                window,
                &[
                    rect(199.0, 0.0, 540.0, 741.0),
                    rect(741.0, 0.0, 539.0, 741.0)
                ]
            ),
            Some(rect(199.0, 0.0, 1081.0, 741.0))
        );
    }

    #[test]
    fn nothing_drawn_or_outside_the_window_leaves_the_area_unknown() {
        let window = rect(0.0, 0.0, 1280.0, 800.0);
        for shown in [
            vec![],
            vec![rect(10.0, 10.0, 0.0, 400.0)],
            vec![rect(2000.0, 0.0, 400.0, 400.0)],
            vec![rect(f64::NAN, 0.0, 400.0, 400.0)],
        ] {
            assert_eq!(page_area(window, &shown), None, "{shown:?}");
        }
    }

    #[test]
    fn a_slot_spilling_past_the_window_is_clipped_to_it() {
        let window = rect(0.0, 0.0, 1280.0, 800.0);
        assert_eq!(
            page_area(window, &[rect(199.0, -20.0, 1200.0, 900.0)]),
            Some(rect(199.0, 0.0, 1081.0, 800.0))
        );
    }
}
