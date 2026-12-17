use std::collections::HashSet;

pub const OVERLAY_LAYER: i64 = 500;
pub const PAIRING_SECONDS: f64 = 3.0;
pub const ARRIVAL_PAIRING_SECONDS: f64 = 1.0;
pub const HIDDEN_LIMIT_SECONDS: f64 = 0.5;
pub const HOLD_LIMIT_SECONDS: f64 = 0.8;
pub const ACTIVATED_WITHOUT_WINDOWS_FLAG: isize = 0x400;
pub const WINDOW_MANAGER_BUNDLES: [&str; 2] = ["com.apple.dock", "com.apple.WindowManager"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    AtActivation,
    OnArrival,
    OnOpen,
    Released,
    StageManager,
    WindowManager,
    KeyRestored,
    RaiseSkipped,
}

impl Kept {
    pub fn field(self) -> &'static str {
        match self {
            Kept::AtActivation => "little_ardia_link_windows_kept_at_activation",
            Kept::OnArrival => "little_ardia_link_windows_kept_on_arrival",
            Kept::OnOpen => "little_ardia_link_windows_kept_on_open",
            Kept::Released => "little_ardia_link_holds_without_link",
            Kept::StageManager => "little_ardia_link_holds_left_to_stage_manager",
            Kept::WindowManager => "little_ardia_link_holds_left_to_window_manager",
            Kept::KeyRestored => "little_ardia_link_hold_key_restored",
            Kept::RaiseSkipped => "little_ardia_link_raises_skipped",
        }
    }
}

pub fn report(kept: Kept) {
    log::info!("Little Ardia link activation: {kept:?}");
    ardia_telemetry::counts::count(kept.field());
}

pub fn opens_in_little_ardia(links_open_in_little_ardia: bool, urls: &[String]) -> bool {
    let [url] = urls else {
        return false;
    };
    if !links_open_in_little_ardia {
        return false;
    }
    let Some((scheme, _)) = url.split_once(':') else {
        return false;
    };
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && crate::links::admit_incoming_url(url).is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listed {
    pub number: i64,
    pub owner: i32,
    pub layer: i64,
    pub window_server: bool,
}

pub fn under_pointer(
    front_to_back: &[Listed],
    refresh: impl FnMut() -> Vec<Listed>,
    clicked_below: impl FnMut(i64) -> i64,
) -> Option<Listed> {
    resolve(front_to_back.to_vec(), refresh, clicked_below).0
}

pub fn left_to_window_manager(
    own: i32,
    window_managers: &HashSet<i32>,
    front_to_back: &[Listed],
    refresh: impl FnMut() -> Vec<Listed>,
    clicked_below: impl FnMut(i64) -> i64,
) -> bool {
    if front_to_back.is_empty() {
        return true;
    }
    let (hit, list) = resolve(front_to_back.to_vec(), refresh, clicked_below);
    let Some(hit) = hit else {
        return false;
    };
    if window_managers.contains(&hit.owner) {
        return true;
    }
    hit.owner == own && list.iter().find(|listed| listed.layer == 0) == Some(&hit)
}

fn resolve(
    list: Vec<Listed>,
    mut refresh: impl FnMut() -> Vec<Listed>,
    mut clicked_below: impl FnMut(i64) -> i64,
) -> (Option<Listed>, Vec<Listed>) {
    let mut current = list;
    let mut refreshed = false;
    let mut below = 0;
    let mut seen = HashSet::new();
    loop {
        let number = clicked_below(below);
        if number <= 0 || !seen.insert(number) {
            return (None, current);
        }
        let mut hit = current.iter().copied().find(|l| l.number == number);
        if hit.is_none() && !refreshed {
            refreshed = true;
            let updated = refresh();
            if !updated.is_empty() {
                current = updated;
                hit = current.iter().copied().find(|l| l.number == number);
            }
        }
        let Some(hit) = hit else {
            return (None, current);
        };
        if !hit.window_server && (0..OVERLAY_LAYER).contains(&hit.layer) {
            return (Some(hit), current);
        }
        below = number;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyCandidate {
    pub visible: bool,
    pub miniaturized: bool,
    pub can_become_key: bool,
    pub normal_level: bool,
    pub browser: bool,
    pub on_active_space: bool,
}

pub fn pick_key(has_key: bool, front_to_back: &[KeyCandidate]) -> Option<usize> {
    if has_key {
        return None;
    }
    front_to_back.iter().position(|c| {
        c.visible
            && !c.miniaturized
            && c.can_become_key
            && c.normal_level
            && c.browser
            && c.on_active_space
    })
}

pub fn little_links_possible(
    links_open_in_little_ardia: bool,
    air_traffic: &ardia_state::air_traffic::AirTrafficConfig,
) -> bool {
    use ardia_state::air_traffic::OpenAs;
    links_open_in_little_ardia
        || air_traffic
            .fallback
            .as_ref()
            .is_some_and(|target| target.open == OpenAs::LittleArdia)
        || air_traffic
            .rules
            .iter()
            .any(|rule| rule.enabled && rule.target.open == OpenAs::LittleArdia)
}

pub fn listed_for_activation(
    expected: bool,
    little_links_possible: impl FnOnce() -> bool,
    list: impl FnOnce() -> Vec<Listed>,
) -> Option<Vec<Listed>> {
    (expected || little_links_possible()).then(list)
}

pub fn within(since: Option<std::time::Instant>, seconds: f64) -> bool {
    since.is_some_and(|at| at.elapsed().as_secs_f64() < seconds)
}

impl crate::coordinator::AppCoordinator {
    #[cfg(target_os = "macos")]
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

pub fn install(coordinator: &std::sync::Arc<crate::coordinator::AppCoordinator>) {
    #[cfg(target_os = "macos")]
    mac::install(coordinator);
    #[cfg(not(target_os = "macos"))]
    let _ = coordinator;
}

pub fn link_arrived(urls: &[String]) {
    #[cfg(target_os = "macos")]
    mac::link_arrived(urls);
    #[cfg(not(target_os = "macos"))]
    let _ = urls;
}

pub fn reopened() {
    #[cfg(target_os = "macos")]
    mac::reopened();
}

pub fn little_opened(
    coordinator: &crate::coordinator::AppCoordinator,
    window: &ardia_state::WindowId,
    summoned: bool,
) {
    #[cfg(target_os = "macos")]
    if let Some(native) = coordinator.native_of_window(window) {
        mac::little_opened(native, summoned);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (coordinator, window, summoned);
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::{Cell, RefCell};
    use std::collections::HashSet;
    use std::ffi::c_void;
    use std::ptr::NonNull;
    use std::sync::{Arc, Weak as ArcWeak};
    use std::time::{Duration, Instant};

    use block2::RcBlock;
    use objc2::rc::{Retained, Weak};
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::{NSPoint, NSString};

    use super::*;
    use crate::coordinator::AppCoordinator;
    use crate::counted::main_queue::{later_on_main, soon_on_main};
    use crate::counted::token;
    use crate::main_thread::mac::{app, app_active, on_main_thread};

    mod window_list;

    use window_list::on_screen_windows;

    const ON_SCREEN_ONLY: u32 = 1 << 0;
    const EXCLUDE_DESKTOP_ELEMENTS: u32 = 1 << 4;
    const NS_WINDOW_BELOW: isize = -1;
    const APPKIT_DEFINED: usize = 13;
    const APPLICATION_ACTIVATED: i16 = 1;
    const KEY_DOWN: usize = 10;
    const HOLD_EVENTS: u64 = (1 << 1) | (1 << 3) | (1 << 25) | (1 << 10);
    const NORMAL_LEVEL: isize = 0;
    const WINDOW_FOR_ORDERING_TYPES: &[u8] = b"@16@0:8";

    unsafe extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, window: u32) -> *const AnyObject;
        fn CFRelease(object: *const c_void);
        fn CFPreferencesAppSynchronize(application: *const c_void) -> u8;
        fn CFPreferencesGetAppBooleanValue(
            key: *const c_void,
            application: *const c_void,
            valid: *mut u8,
        ) -> u8;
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
            super::little_links_possible(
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

    pub(super) fn little_opened(native: usize, summoned: bool) {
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
            within(order.activated_at, PAIRING_SECONDS)
                || order.awaiting_open == Some(order.activation)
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
        if !stage_manager_on() {
            return false;
        }
        report(Kept::StageManager);
        true
    }

    fn stage_manager_on() -> bool {
        let domain = NSString::from_str("com.apple.WindowManager");
        let key = NSString::from_str("GloballyEnabled");
        unsafe {
            CFPreferencesAppSynchronize(Retained::as_ptr(&domain).cast());
            CFPreferencesGetAppBooleanValue(
                Retained::as_ptr(&key).cast(),
                Retained::as_ptr(&domain).cast(),
                std::ptr::null_mut(),
            ) != 0
        }
    }

    fn window_manager_activated(on_screen: &[Listed]) -> bool {
        if !left_to_window_manager_now(on_screen) {
            return false;
        }
        report(Kept::WindowManager);
        true
    }

    fn left_to_window_manager_now(on_screen: &[Listed]) -> bool {
        let managers: HashSet<i32> = WINDOW_MANAGER_BUNDLES
            .iter()
            .flat_map(|bundle| pids_of(bundle))
            .collect();
        let pointer: NSPoint = unsafe { msg_send![class!(NSEvent), mouseLocation] };
        left_to_window_manager(
            unsafe { getpid() },
            &managers,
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

    fn pids_of(bundle: &str) -> Vec<i32> {
        let bundle = NSString::from_str(bundle);
        let apps: Option<Retained<AnyObject>> = unsafe {
            msg_send![class!(NSRunningApplication), runningApplicationsWithBundleIdentifier: &*bundle]
        };
        let Some(apps) = apps else {
            return Vec::new();
        };
        let count: usize = unsafe { msg_send![&*apps, count] };
        (0..count)
            .map(|index| {
                let app: *mut AnyObject = unsafe { msg_send![&*apps, objectAtIndex: index] };
                unsafe { msg_send![app, processIdentifier] }
            })
            .collect()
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

    fn snapshot() -> Vec<(Weak<AnyObject>, isize)> {
        with(|order| {
            order
                .placements
                .iter()
                .map(|p| (p.window.clone(), p.below))
                .collect()
        })
    }

    fn push_back() {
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

    fn keep_from_raising() {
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

    fn show_hidden() {
        let windows = with(|order| std::mem::take(&mut order.hidden));
        for window in windows.iter().filter_map(Weak::load) {
            let alpha: f64 = unsafe { msg_send![&*window, alphaValue] };
            if alpha == 0.0 {
                let _: () = unsafe { msg_send![&*window, setAlphaValue: 1.0f64] };
            }
        }
    }

    fn keep_others_where_they_were() {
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

    fn raise_front_window(placed: &[Retained<AnyObject>], picking_key: bool) {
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

    fn placements(list: &[Listed]) -> Vec<Placement> {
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

    mod raise {
        use super::*;

        type WindowForOrdering = unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject;

        thread_local! {
            static BLOCKED: RefCell<Vec<(usize, Weak<AnyObject>)>> = const { RefCell::new(Vec::new()) };
            static SKIPPED: Cell<bool> = const { Cell::new(false) };
            static ORIGINAL: Cell<Option<Imp>> = const { Cell::new(None) };
            static TRIED: Cell<bool> = const { Cell::new(false) };
        }

        fn installed() -> bool {
            if !TRIED.replace(true) {
                ORIGINAL.set(install_hook());
                if ORIGINAL.get().is_none() {
                    log::info!(
                        "AppKit's window raise can't be held here, so windows go see-through instead"
                    );
                }
            }
            ORIGINAL.get().is_some()
        }

        fn install_hook() -> Option<Imp> {
            let class: &AnyClass = class!(NSWindow);
            let selector = sel!(_windowForOrdering);
            let method = class.instance_method(selector)?;
            let types = unsafe { objc2::ffi::method_getTypeEncoding(method) };
            if types.is_null()
                || unsafe { std::ffi::CStr::from_ptr(types) }.to_bytes()
                    != WINDOW_FOR_ORDERING_TYPES
            {
                return None;
            }
            let original = method.implementation();
            let block = RcBlock::new(move |this: *mut AnyObject| -> *mut AnyObject {
                if blocked(this) {
                    SKIPPED.set(true);
                    return std::ptr::null_mut();
                }
                let call: WindowForOrdering = unsafe { std::mem::transmute(original) };
                unsafe { call(this, sel!(_windowForOrdering)) }
            });
            let ours =
                unsafe { objc2::ffi::imp_implementationWithBlock(RcBlock::as_ptr(&block).cast()) };
            unsafe { method.set_implementation(ours) };
            Some(original)
        }

        fn blocked(this: *mut AnyObject) -> bool {
            if this.is_null() || objc2::MainThreadMarker::new().is_none() {
                return false;
            }
            BLOCKED
                .try_with(|blocked| {
                    blocked.try_borrow().is_ok_and(|blocked| {
                        blocked.iter().any(|(pointer, window)| {
                            *pointer == this as usize && window.load().is_some()
                        })
                    })
                })
                .unwrap_or(false)
        }

        pub fn block(windows: &[Retained<AnyObject>]) -> bool {
            if !installed() {
                return false;
            }
            SKIPPED.set(false);
            BLOCKED.with(|blocked| {
                blocked.borrow_mut().extend(
                    windows
                        .iter()
                        .map(|w| (Retained::as_ptr(w) as usize, Weak::from_retained(w))),
                )
            });
            true
        }

        pub fn allow() -> bool {
            BLOCKED.with(|blocked| blocked.borrow_mut().clear());
            SKIPPED.replace(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: i32 = 100;
    const LINK_SOURCE: i32 = 200;
    const DOCK: i32 = 300;
    const STAGE_MANAGER: i32 = 400;
    const WINDOW_SERVER: i32 = 500;
    const NOTIFICATION_CENTER: i32 = 600;
    const CURSOR_LAYER: i64 = 2147483630;
    const DOCK_LAYER: i64 = 20;
    const ASSISTIVE_TECH_HIGH_LAYER: i64 = 1500;
    const DRAGGING_LAYER: i64 = 500;
    const POINTER: (f64, f64) = (500.0, 400.0);
    const SCREEN: Rect = Rect(0.0, 0.0, 1512.0, 982.0);
    const DOCK_BAR: Rect = Rect(400.0, 900.0, 700.0, 80.0);

    #[derive(Clone, Copy)]
    struct Rect(f64, f64, f64, f64);

    impl Rect {
        fn contains(self, (x, y): (f64, f64)) -> bool {
            x >= self.0 && x < self.0 + self.2 && y >= self.1 && y < self.1 + self.3
        }
    }

    #[derive(Clone, Copy)]
    struct Placed {
        listed: Listed,
        clickable: Option<Rect>,
    }

    struct Scene {
        next: i64,
    }

    impl Scene {
        fn new() -> Self {
            Self { next: 1 }
        }

        fn window(&mut self, owner: i32, layer: i64, clickable: Option<Rect>) -> Placed {
            self.next += 1;
            Placed {
                listed: Listed {
                    number: self.next,
                    owner,
                    layer,
                    window_server: owner == WINDOW_SERVER,
                },
                clickable,
            }
        }

        fn normal(&mut self, owner: i32, clickable: Rect) -> Placed {
            self.window(owner, 0, Some(clickable))
        }

        fn cursor(&mut self) -> Placed {
            self.window(
                WINDOW_SERVER,
                CURSOR_LAYER,
                Some(Rect(POINTER.0 - 8.0, POINTER.1 - 8.0, 32.0, 32.0)),
            )
        }

        fn visible_dock(&mut self) -> Placed {
            self.window(DOCK, DOCK_LAYER, Some(DOCK_BAR))
        }
    }

    fn clicked_below(scene: &[Placed], at: (f64, f64)) -> impl FnMut(i64) -> i64 + '_ {
        move |below| {
            let start = if below == 0 {
                0
            } else {
                scene
                    .iter()
                    .position(|p| p.listed.number == below)
                    .map_or(scene.len(), |i| i + 1)
            };
            scene[start..]
                .iter()
                .find(|p| p.clickable.is_some_and(|r| r.contains(at)))
                .map_or(0, |p| p.listed.number)
        }
    }

    fn managers() -> HashSet<i32> {
        [DOCK, STAGE_MANAGER].into_iter().collect()
    }

    fn listed(scene: &[Placed]) -> Vec<Listed> {
        scene.iter().map(|p| p.listed).collect()
    }

    fn left(scene: &[Placed], at: Option<(f64, f64)>) -> bool {
        left_to_window_manager(
            OWN,
            &managers(),
            &listed(scene),
            Vec::new,
            clicked_below(scene, at.unwrap_or(POINTER)),
        )
    }

    #[test]
    fn a_link_clicked_in_another_app_holds_while_the_dock_is_shown() {
        let mut s = Scene::new();
        let full = Rect(0.0, 33.0, 1512.0, 859.0);
        let scene = [
            s.visible_dock(),
            s.normal(LINK_SOURCE, full),
            s.normal(OWN, full),
        ];
        assert!(!left(&scene, None));
    }

    #[test]
    fn a_full_screen_notification_center_window_that_takes_no_clicks_is_looked_through() {
        let mut s = Scene::new();
        let scene = [
            s.window(NOTIFICATION_CENTER, 23, None),
            s.visible_dock(),
            s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0)),
            s.normal(OWN, Rect(300.0, 80.0, 1100.0, 800.0)),
        ];
        assert!(!left(&scene, None));
    }

    #[test]
    fn a_link_opened_with_the_pointer_on_the_dock_bar_is_left_to_the_dock() {
        let mut s = Scene::new();
        let scene = [
            s.visible_dock(),
            s.normal(LINK_SOURCE, SCREEN),
            s.normal(OWN, SCREEN),
        ];
        assert!(left(&scene, Some((700.0, 940.0))));
    }

    #[test]
    fn a_click_in_mission_control_is_left_to_the_dock() {
        let mut s = Scene::new();
        let scene = [
            s.window(DOCK, 20, Some(SCREEN)),
            s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0)),
            s.normal(OWN, Rect(300.0, 80.0, 1100.0, 800.0)),
        ];
        assert!(left(&scene, None));
    }

    #[test]
    fn a_recorded_cursor_above_mission_control_still_leaves_it_to_the_dock() {
        let mut s = Scene::new();
        let scene = [
            s.cursor(),
            s.window(DOCK, 20, Some(SCREEN)),
            s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0)),
        ];
        assert!(left(&scene, None));
    }

    #[test]
    fn a_recorded_cursor_above_the_link_app_still_holds() {
        let mut s = Scene::new();
        let scene = [
            s.cursor(),
            s.visible_dock(),
            s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0)),
            s.normal(OWN, Rect(300.0, 80.0, 1100.0, 800.0)),
        ];
        assert!(!left(&scene, None));
    }

    #[test]
    fn overlays_above_everything_are_looked_through() {
        let mut s = Scene::new();
        let scene = [
            s.window(
                NOTIFICATION_CENTER,
                ASSISTIVE_TECH_HIGH_LAYER,
                Some(Rect(300.0, 200.0, 400.0, 400.0)),
            ),
            s.window(
                LINK_SOURCE,
                DRAGGING_LAYER,
                Some(Rect(480.0, 380.0, 64.0, 64.0)),
            ),
            s.window(WINDOW_SERVER, 25, Some(Rect(0.0, 380.0, 1512.0, 40.0))),
            s.window(DOCK, 20, Some(SCREEN)),
        ];
        let hit = under_pointer(&listed(&scene), Vec::new, clicked_below(&scene, POINTER));
        assert_eq!(hit.map(|h| h.owner), Some(DOCK));
    }

    #[test]
    fn a_window_mission_control_already_put_in_front_under_the_pointer_is_left_alone() {
        let mut s = Scene::new();
        let scene = [
            s.visible_dock(),
            s.normal(OWN, Rect(300.0, 80.0, 1100.0, 800.0)),
            s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0)),
        ];
        assert!(left(&scene, None));
    }

    #[test]
    fn a_stage_manager_strip_click_is_left_to_stage_manager() {
        let mut s = Scene::new();
        let scene = [
            s.normal(STAGE_MANAGER, Rect(0.0, 200.0, 180.0, 500.0)),
            s.normal(LINK_SOURCE, Rect(200.0, 100.0, 900.0, 700.0)),
        ];
        assert!(left(&scene, Some((90.0, 400.0))));
    }

    #[test]
    fn a_pointer_resting_on_ardia_behind_the_app_in_front_keeps_the_hold() {
        let mut s = Scene::new();
        let scene = [
            s.visible_dock(),
            s.normal(LINK_SOURCE, Rect(0.0, 0.0, 600.0, 900.0)),
            s.normal(OWN, Rect(300.0, 80.0, 1100.0, 800.0)),
        ];
        assert!(!left(&scene, Some((900.0, 400.0))));
    }

    #[test]
    fn another_ardia_window_behind_the_app_in_front_keeps_the_hold_even_when_one_ardia_window_is_frontmost()
     {
        let mut s = Scene::new();
        let scene = [
            s.normal(OWN, Rect(1200.0, 0.0, 300.0, 300.0)),
            s.normal(LINK_SOURCE, Rect(0.0, 0.0, 600.0, 900.0)),
            s.normal(OWN, Rect(300.0, 80.0, 1100.0, 800.0)),
        ];
        assert!(!left(&scene, Some((900.0, 400.0))));
    }

    #[test]
    fn a_pointer_over_no_window_keeps_the_hold() {
        let mut s = Scene::new();
        let scene = [
            s.visible_dock(),
            s.normal(LINK_SOURCE, Rect(100.0, 100.0, 300.0, 300.0)),
        ];
        assert!(!left(&scene, Some((900.0, 700.0))));
    }

    #[test]
    fn a_window_the_list_does_not_know_keeps_the_hold() {
        let mut s = Scene::new();
        let scene = [s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0))];
        let mut refreshes = 0;
        let held = !left_to_window_manager(
            OWN,
            &managers(),
            &listed(&scene),
            || {
                refreshes += 1;
                listed(&scene)
            },
            |_| 9999,
        );
        assert!(held);
        assert_eq!(refreshes, 1);
    }

    #[test]
    fn a_transient_overlay_after_the_snapshot_refreshes_once_and_finds_mission_control() {
        let mut s = Scene::new();
        let mission_control = s.window(DOCK, 20, Some(SCREEN));
        let source = s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0));
        let transient = s.window(600, ASSISTIVE_TECH_HIGH_LAYER, Some(SCREEN));
        let stale = [mission_control, source];
        let live = [transient, mission_control, source];
        let mut refreshes = 0;
        assert!(left_to_window_manager(
            OWN,
            &managers(),
            &listed(&stale),
            || {
                refreshes += 1;
                listed(&live)
            },
            clicked_below(&live, POINTER),
        ));
        assert_eq!(refreshes, 1);
    }

    #[test]
    fn a_shrunk_refreshed_snapshot_still_walks_past_skipped_overlays_to_mission_control() {
        let mut s = Scene::new();
        let old1 = s.window(601, ASSISTIVE_TECH_HIGH_LAYER, Some(SCREEN));
        let old2 = s.window(602, ASSISTIVE_TECH_HIGH_LAYER, Some(SCREEN));
        let old3 = s.window(603, ASSISTIVE_TECH_HIGH_LAYER, Some(SCREEN));
        let fresh = s.window(604, ASSISTIVE_TECH_HIGH_LAYER, Some(SCREEN));
        let mission_control = s.window(DOCK, 20, Some(SCREEN));
        let ardia = s.normal(OWN, SCREEN);
        let stale = [old1, old2, old3, mission_control, ardia];
        let refreshed = [fresh, mission_control, ardia];
        let sequence = [old1, old2, old3, fresh, mission_control];
        let mut index = 0;
        assert!(left_to_window_manager(
            OWN,
            &managers(),
            &listed(&stale),
            || listed(&refreshed),
            |_| {
                let Some(next) = sequence.get(index) else {
                    return 0;
                };
                index += 1;
                next.listed.number
            },
        ));
    }

    #[test]
    fn a_hit_test_that_repeats_itself_ends() {
        let mut s = Scene::new();
        let scene = [s.window(WINDOW_SERVER, 25, Some(SCREEN))];
        let number = scene[0].listed.number;
        assert_eq!(under_pointer(&listed(&scene), Vec::new, |_| number), None);
    }

    #[test]
    fn an_empty_window_list_holds_nothing() {
        assert!(left_to_window_manager(
            OWN,
            &managers(),
            &[],
            Vec::new,
            |_| 0
        ));
    }

    #[test]
    fn windows_below_the_normal_layer_are_skipped() {
        let mut s = Scene::new();
        let scene = [
            s.window(DOCK, -2147483623, Some(SCREEN)),
            s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0)),
        ];
        let hit = under_pointer(&listed(&scene), Vec::new, clicked_below(&scene, POINTER));
        assert_eq!(hit.map(|h| h.owner), Some(LINK_SOURCE));
    }

    const BROWSER: KeyCandidate = KeyCandidate {
        visible: true,
        miniaturized: false,
        can_become_key: true,
        normal_level: true,
        browser: true,
        on_active_space: true,
    };

    #[test]
    fn a_popup_or_a_browser_window_on_another_space_is_never_made_key() {
        let popup = KeyCandidate {
            browser: false,
            ..BROWSER
        };
        let elsewhere = KeyCandidate {
            on_active_space: false,
            ..BROWSER
        };
        assert_eq!(pick_key(false, &[popup, elsewhere, BROWSER]), Some(2));
        assert_eq!(pick_key(false, &[popup, elsewhere]), None);
    }

    #[test]
    fn a_release_with_no_key_window_makes_the_front_browser_window_key() {
        assert_eq!(pick_key(false, &[BROWSER, BROWSER]), Some(0));
    }

    #[test]
    fn a_release_that_already_has_a_key_window_leaves_it_alone() {
        assert_eq!(pick_key(true, &[BROWSER]), None);
    }

    #[test]
    fn hidden_minimized_keyless_and_floating_windows_are_skipped() {
        let hidden = KeyCandidate {
            visible: false,
            ..BROWSER
        };
        let minimized = KeyCandidate {
            miniaturized: true,
            ..BROWSER
        };
        let panel = KeyCandidate {
            can_become_key: false,
            ..BROWSER
        };
        let floating = KeyCandidate {
            normal_level: false,
            ..BROWSER
        };
        assert_eq!(
            pick_key(false, &[hidden, minimized, panel, floating, BROWSER]),
            Some(4)
        );
        assert_eq!(pick_key(false, &[hidden, panel]), None);
    }

    #[test]
    fn only_a_single_web_link_with_the_setting_on_opens_in_little_ardia() {
        let one = |url: &str| vec![url.to_owned()];
        assert!(opens_in_little_ardia(true, &one("https://ardia.dev")));
        assert!(opens_in_little_ardia(true, &one("HTTP://ardia.dev")));
        assert!(!opens_in_little_ardia(false, &one("https://ardia.dev")));
        assert!(!opens_in_little_ardia(true, &one("mailto:a@b.c")));
        assert!(!opens_in_little_ardia(true, &one("file:///tmp/a.html")));
        assert!(!opens_in_little_ardia(true, &one("ardia")));
        assert!(
            !opens_in_little_ardia(true, &one("https:")),
            "a link Ardia refuses to open doesn't end a hold as a Little Ardia link"
        );
        assert!(!opens_in_little_ardia(
            true,
            &["https://a.dev".to_owned(), "https://b.dev".to_owned()]
        ));
        assert!(!opens_in_little_ardia(true, &[]));
    }

    #[test]
    fn each_kept_outcome_counts_the_old_apps_field_for_that_moment() {
        let fields = [
            (
                Kept::AtActivation,
                "little_ardia_link_windows_kept_at_activation",
            ),
            (Kept::OnArrival, "little_ardia_link_windows_kept_on_arrival"),
            (Kept::OnOpen, "little_ardia_link_windows_kept_on_open"),
            (Kept::Released, "little_ardia_link_holds_without_link"),
            (
                Kept::StageManager,
                "little_ardia_link_holds_left_to_stage_manager",
            ),
            (
                Kept::WindowManager,
                "little_ardia_link_holds_left_to_window_manager",
            ),
            (Kept::KeyRestored, "little_ardia_link_hold_key_restored"),
            (Kept::RaiseSkipped, "little_ardia_link_raises_skipped"),
        ];
        for (kept, field) in fields {
            assert_eq!(kept.field(), field, "{kept:?}");
        }
    }

    #[test]
    fn activation_lists_windows_only_when_a_little_ardia_link_can_follow() {
        use std::cell::Cell;
        for (expected, possible, lists, asks) in [
            (false, false, 0, 1),
            (false, true, 1, 1),
            (true, false, 1, 0),
            (true, true, 1, 0),
        ] {
            let listed = Cell::new(0);
            let asked = Cell::new(0);
            let on_screen = listed_for_activation(
                expected,
                || {
                    asked.set(asked.get() + 1);
                    possible
                },
                || {
                    listed.set(listed.get() + 1);
                    vec![Listed {
                        number: 1,
                        owner: OWN,
                        layer: 0,
                        window_server: false,
                    }]
                },
            );
            assert_eq!(
                listed.get(),
                lists,
                "expected={expected} possible={possible}"
            );
            assert_eq!(asked.get(), asks, "expected={expected} possible={possible}");
            assert_eq!(on_screen.is_some(), lists == 1);
        }
    }

    #[test]
    fn little_links_are_possible_from_the_setting_or_a_little_ardia_route() {
        use ardia_state::air_traffic::{AirTrafficConfig, OpenAs, Target};
        let routed = |open| AirTrafficConfig {
            fallback: Some(Target {
                profile_id: None,
                open,
                group_key: None,
            }),
            ..AirTrafficConfig::default()
        };
        let none = AirTrafficConfig::default();
        assert!(!little_links_possible(false, &none));
        assert!(little_links_possible(true, &none));
        assert!(!little_links_possible(false, &routed(OpenAs::Tab)));
        assert!(little_links_possible(false, &routed(OpenAs::LittleArdia)));
    }
}
