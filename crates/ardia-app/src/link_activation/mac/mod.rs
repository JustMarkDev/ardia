use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::{Arc, Weak as ArcWeak};
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSPoint;

use crate::coordinator::AppCoordinator;
use crate::counted::main_queue::{later_on_main, soon_on_main};
use crate::counted::token;
use crate::link_activation::*;
use crate::main_thread::mac::{app, app_active, on_main_thread};

mod order;
mod raise;
mod stage_manager;
mod window_list;

use order::{
    keep_from_raising, keep_others_where_they_were, placements, push_back, raise_front_window,
    show_hidden, snapshot,
};
use window_list::on_screen_windows;

const ON_SCREEN_ONLY: u32 = 1 << 0;
const EXCLUDE_DESKTOP_ELEMENTS: u32 = 1 << 4;
const APPKIT_DEFINED: usize = 13;
const APPLICATION_ACTIVATED: i16 = 1;
const KEY_DOWN: usize = 10;
const HOLD_EVENTS: u64 = (1 << 1) | (1 << 3) | (1 << 25) | (1 << 10);

impl AppCoordinator {
    pub(crate) fn steady_browser_window(&self, window: &ardia_state::WindowId) -> bool {
        let tabbed = self
            .store()
            .snapshot()
            .window(window.as_str())
            .is_some_and(|w| w.kind.has_tabs());
        tabbed
            && self.engine_window(window).is_none_or(|engine_window| {
                !self
                    .bridge
                    .lock()
                    .closing_windows
                    .contains_key(&engine_window)
            })
    }
}

unsafe extern "C" {
    fn CGWindowListCopyWindowInfo(option: u32, window: u32) -> *const AnyObject;
    fn CFRelease(object: *const c_void);
    fn getpid() -> i32;
}

struct Placement {
    window: Weak<AnyObject>,
    below: isize,
}

#[derive(Default)]
struct Order {
    coordinator: Option<ArcWeak<AppCoordinator>>,
    placements: Vec<Placement>,
    activated_at: Option<Instant>,
    little_link_at: Option<Instant>,
    shortcut_at: Option<Instant>,
    kept_early: bool,
    hold_pending: bool,
    holding: bool,
    hold_generation: u64,
    raised_generation: u64,
    activation: u64,
    hold_monitor: Option<Retained<AnyObject>>,
    hidden: Vec<Weak<AnyObject>>,
    opened: Option<Weak<AnyObject>>,
    opened_at: Option<Instant>,
    opened_in: Option<u64>,
    awaiting_open: Option<u64>,
}

thread_local! {
    static ORDER: RefCell<Order> = RefCell::new(Order::default());
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
}

fn with<T>(body: impl FnOnce(&mut Order) -> T) -> T {
    ORDER.with(|order| body(&mut order.borrow_mut()))
}

fn coordinator() -> Option<Arc<AppCoordinator>> {
    with(|order| order.coordinator.as_ref().and_then(ArcWeak::upgrade))
}

fn links_open_in_little_ardia() -> bool {
    coordinator().is_some_and(|c| c.store().snapshot().settings.open_links_in_little_ardia)
}

fn little_links_possible() -> bool {
    coordinator().is_some_and(|c| {
        let state = c.store().snapshot();
        crate::link_activation::little_links_possible(
            state.settings.open_links_in_little_ardia,
            &state.air_traffic,
        )
    })
}

fn steady_browser(window: &AnyObject) -> bool {
    let Some(coordinator) = coordinator() else {
        return false;
    };
    coordinator
        .window_of_native(window as *const AnyObject as usize)
        .is_some_and(|id| coordinator.steady_browser_window(&id))
}

pub fn install(coordinator: &Arc<AppCoordinator>) {
    if !on_main_thread() {
        return;
    }
    with(|order| order.coordinator = Some(Arc::downgrade(coordinator)));
    if INSTALLED.replace(true) {
        return;
    }
    stage_manager::watch();
    ardia_engine::macos::set_open_urls_observer(link_arrived);
    observe(
        "NSApplicationWillBecomeActiveNotification",
        will_become_active,
    );
    observe(
        "NSApplicationDidBecomeActiveNotification",
        did_become_active,
    );
    observe(
        "NSApplicationDidResignActiveNotification",
        did_resign_active,
    );
}

fn observe(name: &str, handler: fn()) {
    let block = RcBlock::new(move |_: NonNull<AnyObject>| handler());
    crate::note_center::observe_forever(
        crate::note_center::Center::App,
        name,
        crate::note_center::Queue::Posting,
        &block,
    );
}

pub fn link_arrived(urls: &[String]) {
    if !on_main_thread() || !INSTALLED.get() {
        return;
    }
    if !opens_in_little_ardia(links_open_in_little_ardia(), urls) {
        with(|order| order.little_link_at = None);
        return release(true, true);
    }
    if with(|order| order.holding) {
        let placed = snapshot();
        release(false, true);
        report(Kept::AtActivation);
        return raise_unless_opened(placed);
    }
    if !app_active() {
        return with(|order| order.little_link_at = Some(Instant::now()));
    }
    let pairs =
        with(|order| !order.kept_early && within(order.activated_at, ARRIVAL_PAIRING_SECONDS));
    if pairs {
        keep_early(Kept::OnArrival);
    }
}

pub fn reopened() {
    if on_main_thread() && INSTALLED.get() {
        release(true, true);
    }
}

pub fn little_opened(coordinator: &AppCoordinator, window: &ardia_state::WindowId, summoned: bool) {
    let Some(native) = coordinator.native_of_window(window) else {
        return;
    };
    if !on_main_thread() || !INSTALLED.get() || native == 0 {
        return;
    }
    let Some(window) = (unsafe { Retained::retain(native as *mut AnyObject) }) else {
        return;
    };
    let window = Weak::from_retained(&window);
    let scheduled_in = with(|order| order.activation);
    soon_on_main(token(), move || {
        let Some(window) = window.load() else {
            return;
        };
        let visible: bool = unsafe { msg_send![&*window, isVisible] };
        if visible && with(|order| order.activation) == scheduled_in {
            if summoned {
                activate_summoned(&window);
            } else {
                shown_from_link(&window);
            }
        }
    });
}

fn activate_summoned(window: &AnyObject) {
    let app = app();
    if app.is_null() || app_active() {
        return;
    }
    let now = Instant::now();
    with(|order| {
        order.shortcut_at = Some(now);
        order.opened = Some(Weak::new(window));
        order.opened_at = Some(now);
    });
    let _: () = unsafe { msg_send![app, activateIgnoringOtherApps: true] };
}

fn shown_from_link(window: &AnyObject) {
    let paired = with(|order| {
        within(order.activated_at, PAIRING_SECONDS) || order.awaiting_open == Some(order.activation)
    });
    if app_active() && !paired {
        return;
    }
    let kept_early = with(|order| {
        order.little_link_at = None;
        order.opened = Some(Weak::new(window));
        order.opened_at = Some(Instant::now());
        order.opened_in = Some(order.activation);
        order.kept_early
    });
    if kept_early && app_active() {
        let _: () = unsafe { msg_send![window, orderFrontRegardless] };
    }
    keep_others_where_they_were();
}

fn raise_unless_opened(placed: Vec<(Weak<AnyObject>, isize)>) {
    let scheduled_in = with(|order| {
        order.awaiting_open = Some(order.activation);
        order.activation
    });
    later_on_main(
        token(),
        Duration::from_secs_f64(PAIRING_SECONDS),
        move || {
            let opened_here = with(|order| {
                order.activation != scheduled_in || order.opened_in == Some(scheduled_in)
            });
            if opened_here || !app_active() {
                return;
            }
            let placed: Vec<Retained<AnyObject>> =
                placed.iter().filter_map(|(w, _)| w.load()).collect();
            raise_front_window(&placed, true);
        },
    );
}

fn little_link_expected(order: &Order) -> bool {
    within(order.little_link_at, ARRIVAL_PAIRING_SECONDS)
}

fn will_become_active() {
    release(false, true);
    let expected = with(|order| {
        within(order.shortcut_at, ARRIVAL_PAIRING_SECONDS) || little_link_expected(order)
    });
    let on_screen = listed_for_activation(expected, little_links_possible, on_screen_windows);
    let placements = on_screen.as_deref().map(placements).unwrap_or_default();
    let may_carry = with(|order| {
        order.activation += 1;
        order.placements = placements;
        order.activated_at = None;
        order.kept_early = false;
        !order.placements.is_empty()
    });
    let hold_pending = !expected
        && links_open_in_little_ardia()
        && may_carry
        && activated_without_windows()
        && !stage_manager_orders_windows()
        && !window_manager_activated(on_screen.as_deref().unwrap_or_default());
    with(|order| order.hold_pending = hold_pending);
    raise::allow();
    if expected || hold_pending {
        keep_from_raising();
    }
}

fn did_become_active() {
    let (expected, summoned) = with(|order| {
        order.activated_at = Some(Instant::now());
        let summoned = within(order.shortcut_at.take(), ARRIVAL_PAIRING_SECONDS);
        if summoned {
            order.kept_early = true;
        }
        (little_link_expected(order), summoned)
    });
    if raise::allow() {
        report(Kept::RaiseSkipped);
    }
    let hold_pending = with(|order| order.hold_pending);
    if summoned {
        show_hidden();
    } else if expected {
        with(|order| order.little_link_at = None);
        keep_early(Kept::AtActivation);
    } else if hold_pending {
        hold();
    } else {
        show_hidden();
    }
    with(|order| order.hold_pending = false);
    keep_others_where_they_were();
}

fn did_resign_active() {
    raise::allow();
    release(false, true);
    show_hidden();
    with(|order| {
        order.activation += 1;
        order.activated_at = None;
        order.opened = None;
        order.opened_at = None;
    });
}

fn activated_without_windows() -> bool {
    let app = app();
    if app.is_null() {
        return false;
    }
    let event: Option<Retained<AnyObject>> = unsafe { msg_send![app, currentEvent] };
    let Some(event) = event else {
        return false;
    };
    let kind: usize = unsafe { msg_send![&*event, type] };
    if kind != APPKIT_DEFINED {
        return false;
    }
    let subtype: i16 = unsafe { msg_send![&*event, subtype] };
    if subtype != APPLICATION_ACTIVATED {
        return false;
    }
    let data: isize = unsafe { msg_send![&*event, data2] };
    data & ACTIVATED_WITHOUT_WINDOWS_FLAG != 0
}

fn stage_manager_orders_windows() -> bool {
    if !stage_manager::on() {
        return false;
    }
    report(Kept::StageManager);
    true
}

fn window_manager_activated(on_screen: &[Listed]) -> bool {
    if !left_to_window_manager_now(on_screen) {
        return false;
    }
    report(Kept::WindowManager);
    true
}

fn left_to_window_manager_now(on_screen: &[Listed]) -> bool {
    let pointer: NSPoint = unsafe { msg_send![class!(NSEvent), mouseLocation] };
    left_to_window_manager(
        unsafe { getpid() },
        runs_window_manager,
        on_screen,
        on_screen_windows,
        |below| {
            let number: isize = unsafe {
                msg_send![class!(NSWindow), windowNumberAtPoint: pointer, belowWindowWithWindowNumber: below as isize]
            };
            number as i64
        },
    )
}

fn runs_window_manager(pid: i32) -> bool {
    let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let written = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    usize::try_from(written)
        .ok()
        .filter(|&written| written > 0)
        .and_then(|written| std::str::from_utf8(&path[..written]).ok())
        .is_some_and(window_manager_executable)
}

fn hold() {
    let generation = with(|order| {
        order.kept_early = true;
        order.holding = true;
        order.hold_generation += 1;
        order.hold_generation
    });
    push_back();
    let block = RcBlock::new(|event: NonNull<AnyObject>| -> *mut AnyObject {
        let kind: usize = unsafe { msg_send![event.as_ref(), type] };
        release(true, kind == KEY_DOWN);
        event.as_ptr()
    });
    let monitor: Option<Retained<AnyObject>> = unsafe {
        msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: HOLD_EVENTS, handler: &*block]
    };
    with(|order| order.hold_monitor = monitor);
    later_on_main(
        token(),
        Duration::from_secs_f64(HOLD_LIMIT_SECONDS),
        move || {
            if with(|order| order.hold_generation == generation) {
                release(true, true);
            }
        },
    );
}

fn release(raising: bool, picking_key: bool) {
    let released = with(|order| {
        if !order.holding {
            return None;
        }
        order.holding = false;
        if raising {
            order.raised_generation += 1;
        }
        Some((
            order.hold_monitor.take(),
            order
                .placements
                .iter()
                .filter_map(|p| p.window.load())
                .collect::<Vec<_>>(),
        ))
    });
    let Some((monitor, placed)) = released else {
        return;
    };
    if let Some(monitor) = monitor {
        let _: () = unsafe { msg_send![class!(NSEvent), removeMonitor: &*monitor] };
    }
    if !raising {
        return;
    }
    raise_front_window(&placed, picking_key && app_active());
    report(Kept::Released);
}

fn keep_early(kept: Kept) {
    let placed = with(|order| {
        order.kept_early = true;
        !order.placements.is_empty()
    });
    push_back();
    if placed {
        report(kept);
    }
    raise_unless_opened(snapshot());
}
