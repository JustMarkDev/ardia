use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use gpui::{App, Entity, WeakEntity, Window};

#[derive(Clone)]
struct Root {
    window: gpui::WindowId,
    marker: WeakEntity<()>,
}

thread_local! {
    static ROOTS: RefCell<HashMap<String, Root>> = RefCell::new(HashMap::new());
    static TOUCHED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

pub(crate) fn register(key: &str, window: gpui::WindowId, marker: &Entity<()>) {
    ROOTS.with_borrow_mut(|roots| {
        roots.insert(
            key.to_owned(),
            Root {
                window,
                marker: marker.downgrade(),
            },
        )
    });
}

pub(crate) fn forget(key: &str) {
    ROOTS.with_borrow_mut(|roots| roots.remove(key));
    TOUCHED.with_borrow_mut(|touched| touched.remove(key));
}

pub(crate) fn touch(key: &str) {
    TOUCHED.with_borrow_mut(|touched| {
        if !touched.contains(key) {
            touched.insert(key.to_owned());
        }
    });
}

pub(crate) fn touched(key: &str) -> bool {
    TOUCHED.with_borrow(|touched| touched.contains(key))
}

pub(crate) fn settle(key: &str) {
    TOUCHED.with_borrow_mut(|touched| touched.remove(key));
}

fn marker_of(key: &str) -> Option<WeakEntity<()>> {
    ROOTS.with_borrow(|roots| roots.get(key).map(|root| root.marker.clone()))
}

fn marker_in(window: gpui::WindowId) -> Option<WeakEntity<()>> {
    ROOTS.with_borrow(|roots| {
        roots
            .values()
            .find(|root| root.window == window)
            .map(|root| root.marker.clone())
    })
}

fn notify(marker: Option<WeakEntity<()>>, cx: &mut App) {
    if let Some(marker) = marker {
        let _ = marker.update(cx, |_, cx| cx.notify());
    }
}

pub(crate) fn wake(key: &str, cx: &mut App) {
    notify(marker_of(key), cx);
}

pub(crate) fn wake_next_frame(window: &Window) {
    if let Some(marker) = marker_in(window.window_handle().window_id()) {
        window.on_next_frame(move |_, cx| notify(Some(marker), cx));
    }
}
