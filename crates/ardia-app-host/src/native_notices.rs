use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};

use ardia_engine::NativeViewHandle;
use gpui_platform::NativeViewNotice;
use serde_json::Value;

type Listener = Box<dyn FnMut(NativeViewNotice)>;

thread_local! {
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
    static HELD: RefCell<VecDeque<NativeViewNotice>> = const { RefCell::new(VecDeque::new()) };
    static DRAWING: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn listen(listener: Listener) -> bool {
    LISTENER.set(Some(listener));
    !WATCHING.replace(true)
}

pub(crate) fn listening() -> bool {
    WATCHING.get()
}

pub(crate) fn stop_listening() {
    WATCHING.set(false);
    HELD.take();
    drop(LISTENER.take());
}

pub(crate) fn take(notice: NativeViewNotice) {
    if let NativeViewNotice::Gone(page) = notice {
        HELD.with_borrow_mut(|held| held.retain(|held| page_of(held) != page));
        guarded(|| {
            ardia_app::hosted_desktop::page_view_gone(NativeViewHandle(
                page as usize as *mut c_void,
            ));
        });
        tell(notice);
    } else if DRAWING.get() || HELD.with_borrow(|held| !held.is_empty()) {
        HELD.with_borrow_mut(|held| held.push_back(notice));
    } else {
        tell(notice);
    }
}

pub(crate) fn deliver_held() {
    for _ in 0..HELD.with_borrow(VecDeque::len) {
        let Some(notice) = HELD.with_borrow_mut(VecDeque::pop_front) else {
            return;
        };
        tell(notice);
    }
}

pub(crate) fn settle_for_drawing(ask: impl FnOnce()) {
    let drawing = DRAWING.replace(true);
    ask();
    let gone: Vec<NativeViewNotice> = HELD.with_borrow_mut(|held| {
        let (gone, rest): (Vec<_>, Vec<_>) = held
            .drain(..)
            .partition(|notice| matches!(notice, NativeViewNotice::Gone(_)));
        *held = rest.into();
        gone
    });
    gone.into_iter().for_each(tell);
    DRAWING.set(drawing);
}

fn tell(notice: NativeViewNotice) {
    let Some(mut listener) = LISTENER.take() else {
        if WATCHING.get() {
            HELD.with_borrow_mut(|held| held.push_back(notice));
        }
        return;
    };
    guarded(|| listener(notice));
    LISTENER.with_borrow_mut(|slot| {
        if WATCHING.get() && slot.is_none() {
            *slot = Some(listener);
        }
    });
}

fn guarded(act: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(act)).is_err() {
        log::error!("a GPUI native view notice panicked on the engine's loop");
    }
}

fn page_of(notice: &NativeViewNotice) -> u64 {
    match *notice {
        NativeViewNotice::Focused(page)
        | NativeViewNotice::Gone(page)
        | NativeViewNotice::Committed(page, _) => page,
    }
}

pub(crate) fn parse_notice(json: &str) -> Option<NativeViewNotice> {
    let value: Value = serde_json::from_str(json).ok()?;
    let page = value.get("page")?.as_str()?.parse::<u64>().ok()?;
    if page == 0 {
        return None;
    }
    match value.get("event")?.as_str()? {
        "focused" => Some(NativeViewNotice::Focused(page)),
        "gone" => Some(NativeViewNotice::Gone(page)),
        "committed" => value
            .get("seq")?
            .as_str()?
            .parse::<u64>()
            .ok()
            .filter(|seq| *seq != 0)
            .map(|seq| NativeViewNotice::Committed(page, seq)),
        _ => None,
    }
}

pub(crate) fn notice_watch_ended(json: &str) -> bool {
    serde_json::from_str::<Value>(json)
        .ok()
        .is_none_or(|value| value.get("error").is_some())
}
