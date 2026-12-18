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

type ShelfEntry = (Weak<AnyObject>, Retained<AnyObject>);

thread_local! {
    static SHELVES: RefCell<HashMap<usize, ShelfEntry>> = RefCell::new(HashMap::new());
    static PARKED: RefCell<HashMap<EngineTabId, (usize, Retained<AnyObject>)>> = RefCell::new(HashMap::new());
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
