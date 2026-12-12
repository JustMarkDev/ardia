pub const JUST_NOW_SECONDS: f64 = 1.0;
pub const COMMAND_WATCH_SECONDS: f64 = 0.03;
pub const RETURN_CHECK_SECONDS: f64 = 1.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Leaving {
    pub resigned_at: Option<f64>,
    pub gave_focus_back_at: Option<f64>,
    pub command_held_since_leaving: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scene {
    pub background: bool,
    pub active: bool,
    pub command_down: bool,
    pub modal: bool,
    pub key_is_pip_or_elsewhere: bool,
    pub pip_on_this_space: bool,
}

impl Scene {
    pub fn pip_took_the_key(&self) -> bool {
        !self.background
            && self.active
            && !self.modal
            && self.key_is_pip_or_elsewhere
            && self.pip_on_this_space
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandBack {
    No,
    Uncertain,
    Give { again: bool },
}

impl Leaving {
    pub fn resigned(&mut self, now: f64, command_down: bool) {
        self.resigned_at = Some(now);
        self.command_held_since_leaving = command_down;
    }

    pub fn watching_command(&self, now: f64) -> bool {
        self.resigned_at
            .is_some_and(|at| now - at < JUST_NOW_SECONDS)
    }

    pub fn hand_back(&self, now: f64, scene: &Scene, app_to_go_back_to: bool) -> HandBack {
        let just_left = self.watching_command(now);
        if !scene.pip_took_the_key()
            || !just_left
            || self.command_held_since_leaving
            || scene.command_down
        {
            return HandBack::No;
        }
        if !app_to_go_back_to {
            return HandBack::Uncertain;
        }
        let again = self
            .gave_focus_back_at
            .is_some_and(|at| now - at < 2.0 * JUST_NOW_SECONDS);
        HandBack::Give { again }
    }
}

pub fn note_hand_back(again: bool, consent: Option<&ardia_telemetry::Consent>) {
    log::info!("an activation over the Picture in Picture handed focus back (again: {again})");
    ardia_telemetry::counts::add_for(consent, "pip_activation_hand_backs", 1);
    if again {
        ardia_telemetry::counts::add_for(consent, "pip_activation_hand_back_repeats", 1);
    }
}

pub fn note_return(success: bool, consent: Option<&ardia_telemetry::Consent>) {
    log::info!("focus went past the Picture in Picture to a browser window (success: {success})");
    ardia_telemetry::counts::add_for(consent, "pip_activation_returns", 1);
    if !success {
        ardia_telemetry::counts::add_for(consent, "pip_activation_return_failures", 1);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrowserShown {
    pub on_active_space: bool,
    pub last_key: bool,
}

pub fn browser_to_focus(front_to_back: &[BrowserShown]) -> Option<usize> {
    front_to_back
        .iter()
        .position(|b| b.on_active_space)
        .or_else(|| front_to_back.iter().position(|b| b.last_key))
        .or_else(|| (!front_to_back.is_empty()).then_some(0))
}

pub fn install(coordinator: &std::sync::Arc<crate::coordinator::AppCoordinator>) {
    #[cfg(target_os = "macos")]
    mac::install(coordinator);
    #[cfg(not(target_os = "macos"))]
    let _ = coordinator;
}

#[cfg(target_os = "macos")]
pub(crate) fn claim_webkit_return(needs_activation: bool) {
    mac::claim_webkit_return(needs_activation);
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::{Cell, RefCell};
    use std::ffi::c_void;
    use std::ptr::NonNull;
    use std::sync::{Arc, Weak as ArcWeak};

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSArray, NSString};

    use super::*;
    use crate::coordinator::AppCoordinator;

    const COMMAND_FLAG: usize = 1 << 20;

    unsafe extern "C" {
        fn ardia_pip_is_video_window(window: *mut c_void) -> bool;
        fn ardia_pip_consume_activation() -> bool;
    }

    fn main_async(work: impl FnOnce() + 'static) {
        crate::counted::main_queue::soon_on_main(crate::counted::token(), work);
    }

    fn main_after(seconds: f64, work: impl FnOnce() + 'static) {
        crate::counted::main_queue::later_on_main(
            crate::counted::token(),
            std::time::Duration::from_secs_f64(seconds),
            work,
        );
    }

    #[derive(Default)]
    struct Watch {
        coordinator: Option<ArcWeak<AppCoordinator>>,
        background: bool,
        leaving: Leaving,
        app_left_for: Option<Retained<AnyObject>>,
        command_watch: u64,
        webkit_return: Option<(u64, f64)>,
        pending_focus: Option<u64>,
        last_key_browser: Option<objc2::rc::Weak<AnyObject>>,
    }

    thread_local! {
        static WATCH: RefCell<Watch> = RefCell::new(Watch::default());
        static INSTALLED: Cell<bool> = const { Cell::new(false) };
    }

    fn with<T>(body: impl FnOnce(&mut Watch) -> T) -> T {
        WATCH.with(|watch| body(&mut watch.borrow_mut()))
    }

    fn uptime() -> f64 {
        let info: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSProcessInfo), processInfo] };
        info.map_or(0.0, |info| unsafe { msg_send![&*info, systemUptime] })
    }

    fn app() -> *mut AnyObject {
        unsafe { msg_send![class!(NSApplication), sharedApplication] }
    }

    fn command_down() -> bool {
        let flags: usize = unsafe { msg_send![class!(NSEvent), modifierFlags] };
        flags & COMMAND_FLAG != 0
    }

    fn is_pip(window: &AnyObject) -> bool {
        unsafe { ardia_pip_is_video_window(window as *const AnyObject as *mut c_void) }
    }

    fn visible(window: &AnyObject) -> bool {
        unsafe { msg_send![window, isVisible] }
    }

    fn on_active_space(window: &AnyObject) -> bool {
        unsafe { msg_send![window, isOnActiveSpace] }
    }

    fn scene(
        app: &AnyObject,
        background: bool,
        command_down: impl FnOnce() -> bool,
        is_pip: impl Fn(&AnyObject) -> bool,
    ) -> (Scene, Option<usize>) {
        let key: Option<Retained<AnyObject>> = unsafe { msg_send![app, keyWindow] };
        let key_is_pip = key.as_deref().is_some_and(&is_pip);
        let pip_key = key
            .as_ref()
            .filter(|w| key_is_pip && visible(w) && on_active_space(w))
            .map(|w| Retained::as_ptr(w) as usize);
        let pip_on_this_space = pip_key.is_some() || {
            let windows: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![app, windows] };
            windows.is_some_and(|windows| {
                windows
                    .iter()
                    .any(|w| is_pip(&w) && visible(&w) && on_active_space(&w))
            })
        };
        let modal: Option<Retained<AnyObject>> = unsafe { msg_send![app, modalWindow] };
        let scene = Scene {
            background,
            active: unsafe { msg_send![app, isActive] },
            command_down: pip_on_this_space && command_down(),
            modal: modal.is_some(),
            key_is_pip_or_elsewhere: pip_on_this_space
                && (key_is_pip || key.is_none_or(|key| !on_active_space(&key))),
            pip_on_this_space,
        };
        (scene, pip_key)
    }

    pub fn install(coordinator: &Arc<AppCoordinator>) {
        if objc2::MainThreadMarker::new().is_none() {
            return;
        }
        let background = coordinator.config().background;
        if background {
            return;
        }
        with(|w| {
            w.coordinator = Some(Arc::downgrade(coordinator));
            w.background = background;
        });
        if INSTALLED.replace(true) {
            return;
        }
        observe_app("NSApplicationDidResignActiveNotification", resigned_active);
        observe_app("NSApplicationDidBecomeActiveNotification", became_active);
        observe_workspace_activations();
        observe_keys();
    }

    fn observe_keys() {
        unsafe {
            let block = RcBlock::new(|note: NonNull<AnyObject>| {
                let window: Option<Retained<AnyObject>> = msg_send![note.as_ref(), object];
                let Some(window) = window else {
                    return;
                };
                let coordinator = with(|w| w.coordinator.as_ref().and_then(ArcWeak::upgrade));
                let main_browser = coordinator.is_some_and(|coordinator| {
                    coordinator
                        .window_of_native(Retained::as_ptr(&window) as usize)
                        .is_some_and(|id| {
                            coordinator
                                .store()
                                .snapshot()
                                .window(id.as_str())
                                .is_some_and(|w| w.kind.shows_sidebar())
                        })
                });
                if main_browser {
                    with(|w| w.last_key_browser = Some(objc2::rc::Weak::from_retained(&window)));
                }
            });
            crate::note_center::observe_forever(
                crate::note_center::Center::App,
                "NSWindowDidBecomeKeyNotification",
                crate::note_center::Queue::Posting,
                &block,
            );
        }
    }

    fn observe_app(name: &str, handler: fn()) {
        let block = RcBlock::new(move |_: NonNull<AnyObject>| handler());
        crate::note_center::observe_forever(
            crate::note_center::Center::App,
            name,
            crate::note_center::Queue::Posting,
            &block,
        );
    }

    fn observe_workspace_activations() {
        unsafe {
            let block = RcBlock::new(|note: NonNull<AnyObject>| {
                let info: Option<Retained<AnyObject>> = msg_send![note.as_ref(), userInfo];
                let key = NSString::from_str("NSWorkspaceApplicationKey");
                let app: Option<Retained<AnyObject>> =
                    info.and_then(|info| msg_send![&*info, objectForKey: &*key]);
                if let Some(app) = app.filter(is_other_application) {
                    let active: bool = !self::app().is_null() && msg_send![self::app(), isActive];
                    with(|w| {
                        if !active && w.leaving.watching_command(uptime()) {
                            w.app_left_for = Some(app);
                        }
                    });
                }
            });
            crate::note_center::observe_forever(
                crate::note_center::Center::Workspace,
                "NSWorkspaceDidActivateApplicationNotification",
                crate::note_center::Queue::Posting,
                &block,
            );
        }
    }

    fn is_other_application(app: &Retained<AnyObject>) -> bool {
        let pid: i32 = unsafe { msg_send![&**app, processIdentifier] };
        pid > 0 && pid as u32 != std::process::id()
    }

    fn frontmost_other_application() -> Option<Retained<AnyObject>> {
        let workspace: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSWorkspace), sharedWorkspace] };
        let frontmost: Option<Retained<AnyObject>> =
            unsafe { msg_send![&*workspace?, frontmostApplication] };
        frontmost.filter(is_other_application)
    }

    fn resigned_active() {
        let left_at = uptime();
        let command = command_down();
        let destination = frontmost_other_application();
        let generation = with(|w| {
            w.leaving.resigned(left_at, command);
            w.app_left_for = destination;
            w.webkit_return = None;
            w.pending_focus = None;
            w.command_watch += 1;
            w.command_watch
        });
        main_after(COMMAND_WATCH_SECONDS, move || watch_command(generation));
    }

    fn watch_command(generation: u64) {
        let watching =
            with(|w| w.command_watch == generation && w.leaving.watching_command(uptime()));
        if !watching {
            return;
        }
        if command_down() {
            with(|w| w.leaving.command_held_since_leaving = true);
        }
        main_after(COMMAND_WATCH_SECONDS, move || watch_command(generation));
    }

    pub fn claim_webkit_return(needs_activation: bool) {
        with(|watch| {
            watch.pending_focus = None;
            if needs_activation {
                watch.webkit_return = Some((watch.command_watch, uptime()));
            }
        });
    }

    fn became_active() {
        let chromium_claimed = unsafe { ardia_pip_consume_activation() };
        let generation = with(|watch| {
            let webkit_claimed = watch
                .webkit_return
                .take()
                .is_some_and(|(generation, when)| {
                    generation == watch.command_watch && uptime() - when < JUST_NOW_SECONDS
                });
            watch.pending_focus =
                (!chromium_claimed && !webkit_claimed).then_some(watch.command_watch);
            watch.pending_focus
        });
        let Some(generation) = generation else {
            return;
        };
        main_async(move || {
            let coordinator = with(|watch| {
                if watch.pending_focus != Some(generation) {
                    return None;
                }
                watch.pending_focus = None;
                watch.coordinator.as_ref().and_then(ArcWeak::upgrade)
            });
            let Some(coordinator) = coordinator else {
                return;
            };
            let Some(app) = (unsafe { app().as_ref() }) else {
                return;
            };
            let (scene, pip_key) = scene(app, with(|w| w.background), command_down, is_pip);
            if let Some(ordered) = browser_candidates(app, scene, gives_focus_back, || {
                coordinator.webkit_focus_held_full_screen(pip_key)
            }) {
                focus_browser_past_pip(&ordered, &coordinator);
            }
        });
    }

    fn browser_candidates(
        app: &AnyObject,
        scene: Scene,
        give_back: impl FnOnce(Scene) -> bool,
        restore_full_screen: impl FnOnce() -> bool,
    ) -> Option<Retained<NSArray<AnyObject>>> {
        let recover = scene.pip_took_the_key();
        if recover && give_back(scene) {
            return None;
        }
        if restore_full_screen() || !recover {
            return None;
        }
        unsafe { msg_send![app, orderedWindows] }
    }

    fn gives_focus_back(scene: Scene) -> bool {
        let app = with(|w| w.app_left_for.clone());
        let usable = app.as_ref().is_some_and(|app| {
            let gone: bool = unsafe { msg_send![&**app, isTerminated] };
            !gone
        });
        let consent = crate::counted::token();
        let now = uptime();
        let again = match with(|w| w.leaving.hand_back(now, &scene, usable)) {
            HandBack::No => return false,
            HandBack::Uncertain => return true,
            HandBack::Give { again } => again,
        };
        if again {
            note_hand_back(true, consent.as_ref());
            return true;
        }
        if app
            .as_ref()
            .is_some_and(|app| crate::little_handoff::activate_other_app(app))
        {
            with(|w| w.leaving.gave_focus_back_at = Some(now));
            note_hand_back(false, consent.as_ref());
        } else {
            log::info!("the app left for didn't take the activation back");
        }
        true
    }

    fn focus_browser_past_pip(ordered: &NSArray<AnyObject>, coordinator: &AppCoordinator) {
        let last_key = with(|w| w.last_key_browser.as_ref().and_then(objc2::rc::Weak::load))
            .map(|window| Retained::as_ptr(&window) as usize);
        let browsers: Vec<Retained<AnyObject>> = ordered
            .iter()
            .filter(|w| {
                let mini: bool = unsafe { msg_send![&**w, isMiniaturized] };
                visible(w)
                    && !mini
                    && coordinator
                        .window_of_native(Retained::as_ptr(w) as usize)
                        .is_some_and(|id| browser_kind(coordinator, &id))
            })
            .collect();
        let shown: Vec<BrowserShown> = browsers
            .iter()
            .map(|w| BrowserShown {
                on_active_space: on_active_space(w),
                last_key: last_key == Some(Retained::as_ptr(w) as usize),
            })
            .collect();
        let Some(picked) = browser_to_focus(&shown) else {
            return;
        };
        let browser = browsers[picked].clone();
        let consent = crate::counted::token();
        let generation = with(|watch| watch.command_watch);
        let nothing: *const AnyObject = std::ptr::null();
        let _: () = unsafe { msg_send![&*browser, makeKeyAndOrderFront: nothing] };
        let browser = objc2::rc::Weak::from_retained(&browser);
        main_after(RETURN_CHECK_SECONDS, move || {
            if with(|watch| watch.command_watch != generation) {
                return;
            }
            let app = app();
            let active = !app.is_null() && unsafe { msg_send![app, isActive] };
            let Some(browser) = browser.load() else {
                return;
            };
            if !active {
                return;
            }
            let key: bool = unsafe { msg_send![&*browser, isKeyWindow] };
            note_return(on_active_space(&browser) && key, consent.as_ref());
        });
    }

    fn browser_kind(coordinator: &AppCoordinator, window: &ardia_state::WindowId) -> bool {
        coordinator
            .store()
            .snapshot()
            .window(window.as_str())
            .is_some_and(|w| w.kind.shows_sidebar())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use objc2::runtime::NSObject;
        use objc2::{AnyThread, DefinedClass, Message, define_class};

        #[derive(Default)]
        struct Queries {
            keyless: bool,
            hidden: bool,
            elsewhere: bool,
            ordered: Cell<usize>,
            space: Cell<usize>,
        }

        define_class!(
            #[unsafe(super(NSObject))]
            #[name = "ArdiaActivationProbe"]
            #[ivars = Queries]
            struct Probe;

            impl Probe {
                #[unsafe(method_id(windows))]
                fn windows(&self) -> Retained<NSArray<Self>> {
                    NSArray::from_slice(&[self])
                }

                #[unsafe(method_id(orderedWindows))]
                fn ordered_windows(&self) -> Retained<NSArray<Self>> {
                    let count = &self.ivars().ordered;
                    count.set(count.get() + 1);
                    NSArray::from_slice(&[self])
                }

                #[unsafe(method_id(keyWindow))]
                fn key_window(&self) -> Option<Retained<Self>> {
                    (!self.ivars().keyless).then(|| self.retain())
                }

                #[unsafe(method_id(modalWindow))]
                fn modal_window(&self) -> Option<Retained<Self>> {
                    None
                }

                #[unsafe(method(isActive))]
                fn active(&self) -> bool {
                    true
                }

                #[unsafe(method(isVisible))]
                fn visible(&self) -> bool {
                    !self.ivars().hidden
                }

                #[unsafe(method(isOnActiveSpace))]
                fn on_active_space(&self) -> bool {
                    let count = &self.ivars().space;
                    count.set(count.get() + 1);
                    !self.ivars().elsewhere
                }
            }
        );

        fn probe(queries: Queries) -> Retained<Probe> {
            let this = Probe::alloc().set_ivars(queries);
            unsafe { msg_send![super(this), init] }
        }

        #[test]
        fn no_pip_skips_window_order_and_space_queries() {
            let app = probe(Queries::default());
            let (scene, key) = scene(&app, false, || false, |_| false);
            assert_eq!(key, None);
            let mut checked_full_screen = false;
            let ordered = browser_candidates(
                &app,
                scene,
                |_| panic!("unexpected handback"),
                || {
                    checked_full_screen = true;
                    false
                },
            );
            assert!(checked_full_screen);
            assert!(ordered.is_none());
            assert_eq!(app.ivars().ordered.get(), 0);
            assert_eq!(app.ivars().space.get(), 0);
        }

        #[test]
        fn hidden_or_off_space_pip_never_orders_browsers() {
            for hidden in [true, false] {
                let app = probe(Queries {
                    keyless: true,
                    hidden,
                    elsewhere: true,
                    ..Queries::default()
                });
                let (scene, key) = scene(&app, false, || false, |_| true);
                assert_eq!(key, None);
                assert!(!scene.pip_took_the_key());
                assert_eq!(app.ivars().ordered.get(), 0);
                assert_eq!(app.ivars().space.get(), usize::from(!hidden));
            }
        }

        #[test]
        fn only_the_browser_fallback_needs_window_order() {
            let app = probe(Queries::default());
            let (scene, _) = scene(&app, false, || false, |_| true);
            assert!(browser_candidates(&app, scene, |_| false, || true).is_none());
            assert_eq!(app.ivars().ordered.get(), 0);
            assert!(browser_candidates(&app, scene, |_| false, || false).is_some());
            assert_eq!(app.ivars().ordered.get(), 1);
        }

        #[test]
        fn visible_pip_hands_back_without_ordering_browsers() {
            let mut leaving = Leaving::default();
            leaving.resigned(10.0, false);
            for keyless in [false, true] {
                let app = probe(Queries {
                    keyless,
                    ..Queries::default()
                });
                let (scene, key) = scene(&app, false, || false, |_| true);
                assert_eq!(key, (!keyless).then_some(Retained::as_ptr(&app) as usize));
                let ordered = browser_candidates(
                    &app,
                    scene,
                    |scene| {
                        leaving.hand_back(10.4, &scene, true) == HandBack::Give { again: false }
                    },
                    || panic!("handback must take precedence"),
                );
                assert!(ordered.is_none());
                assert_eq!(app.ivars().ordered.get(), 0);
                assert_eq!(app.ivars().space.get(), 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pip_scene() -> Scene {
        Scene {
            background: false,
            active: true,
            command_down: false,
            modal: false,
            key_is_pip_or_elsewhere: true,
            pip_on_this_space: true,
        }
    }

    fn left_at(at: f64) -> Leaving {
        let mut leaving = Leaving::default();
        leaving.resigned(at, false);
        leaving
    }

    #[test]
    fn an_activation_just_after_leaving_with_the_pip_in_front_gives_focus_back() {
        let leaving = left_at(10.0);
        assert_eq!(
            leaving.hand_back(10.4, &pip_scene(), true),
            HandBack::Give { again: false }
        );
    }

    #[test]
    fn a_second_hand_back_within_two_seconds_is_not_repeated() {
        let mut leaving = left_at(10.0);
        leaving.gave_focus_back_at = Some(10.2);
        leaving.resigned(10.5, false);
        assert_eq!(
            leaving.hand_back(11.0, &pip_scene(), true),
            HandBack::Give { again: true }
        );
        leaving.resigned(14.0, false);
        assert_eq!(
            leaving.hand_back(14.1, &pip_scene(), true),
            HandBack::Give { again: false }
        );
    }

    #[test]
    fn coming_back_later_than_a_second_is_the_users_choice() {
        let leaving = left_at(10.0);
        assert_eq!(leaving.hand_back(11.0, &pip_scene(), true), HandBack::No);
        assert_eq!(
            Leaving::default().hand_back(1.0, &pip_scene(), true),
            HandBack::No
        );
    }

    #[test]
    fn command_tab_back_is_the_users_choice() {
        let mut leaving = left_at(10.0);
        leaving.resigned(10.0, true);
        assert_eq!(leaving.hand_back(10.2, &pip_scene(), true), HandBack::No);
        let mut leaving = left_at(10.0);
        let held = Scene {
            command_down: true,
            ..pip_scene()
        };
        assert_eq!(leaving.hand_back(10.2, &held, true), HandBack::No);
        leaving.resigned(20.0, false);
        assert!(
            !leaving.command_held_since_leaving,
            "watched afresh each time Ardia is left"
        );
    }

    #[test]
    fn a_click_into_a_browser_window_or_a_dialog_keeps_focus() {
        for scene in [
            Scene {
                key_is_pip_or_elsewhere: false,
                ..pip_scene()
            },
            Scene {
                modal: true,
                ..pip_scene()
            },
            Scene {
                pip_on_this_space: false,
                ..pip_scene()
            },
            Scene {
                active: false,
                ..pip_scene()
            },
            Scene {
                background: true,
                ..pip_scene()
            },
        ] {
            assert_eq!(
                left_at(10.0).hand_back(10.1, &scene, true),
                HandBack::No,
                "{scene:?}"
            );
        }
    }

    #[test]
    fn with_no_app_to_go_back_to_ardia_keeps_the_activation() {
        assert_eq!(
            left_at(10.0).hand_back(10.1, &pip_scene(), false),
            HandBack::Uncertain
        );
    }

    #[test]
    fn a_browser_on_this_space_is_focused_before_the_last_key_one_and_then_the_front_one() {
        let here = BrowserShown {
            on_active_space: true,
            last_key: false,
        };
        let last = BrowserShown {
            on_active_space: false,
            last_key: true,
        };
        let other = BrowserShown {
            on_active_space: false,
            last_key: false,
        };
        assert_eq!(browser_to_focus(&[other, last, here]), Some(2));
        assert_eq!(browser_to_focus(&[other, last]), Some(1));
        assert_eq!(browser_to_focus(&[other, other]), Some(0));
        assert_eq!(browser_to_focus(&[]), None);
    }
}
