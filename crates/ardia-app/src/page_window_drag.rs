use std::sync::Weak;

use crate::coordinator::AppCoordinator;

const HIT_TEST: &str = include_str!("../assets/page-header-drag.js");

pub(crate) fn hit_test_code(x: f64, y: f64, any_site: bool) -> String {
    HIT_TEST
        .replace("__X__", &format!("{x:.8}"))
        .replace("__Y__", &format!("{y:.8}"))
        .replace("__ANY_SITE__", if any_site { "true" } else { "false" })
}

#[cfg(target_os = "macos")]
pub(crate) fn press_now() -> Option<f64> {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    let info: *mut AnyObject = unsafe { msg_send![class!(NSProcessInfo), processInfo] };
    (!info.is_null()).then(|| unsafe { msg_send![info, systemUptime] })
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn press_now() -> Option<f64> {
    None
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::ptr;
    use std::rc::Rc;
    use std::sync::Weak;
    use std::time::Duration;

    use ardia_engine::EngineTabId;
    use ardia_state::TabId;
    use block2::RcBlock;
    use objc2::rc::{Retained, Weak as ObjcWeak};
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{Message, class, msg_send, sel};
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
    use objc2_core_graphics::CGEvent;
    use objc2_foundation::{NSPoint, NSRect};

    use crate::coordinator::AppCoordinator;
    use crate::counted::Token;

    const HEADER_HEIGHT: f64 = 54.0;
    const DRAG_DISTANCE: f64 = 3.0;
    const FULL_SCREEN: usize = 1 << 14;
    const PROBE_DEADLINE: Duration = Duration::from_millis(50);
    const MAX_BUFFERED_DRAGS: usize = 64;

    #[derive(Default)]
    enum Press {
        #[default]
        Idle,
        Checking(PagePress, Probe),
        Eligible(PagePress),
        Moving(WindowMove),
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Probe {
        Press,
        Drag,
    }

    struct PageHit {
        tab: TabId,
        engine_tab: EngineTabId,
        view: ObjcWeak<AnyObject>,
        point: NSPoint,
    }

    struct PagePress {
        token: u64,
        window: ObjcWeak<AnyObject>,
        frame: NSRect,
        pointer: NSPoint,
        down: Retained<NSEvent>,
        drags: Vec<Retained<NSEvent>>,
        hit: PageHit,
        consent: Token,
    }

    impl PagePress {
        fn recipient(&self, app: &Weak<AppCoordinator>) -> Option<Retained<AnyObject>> {
            let window = self.window.load()?;
            if frame(&window) != self.frame || !accepts_page_press(&window, &self.down) {
                return None;
            }
            let app = app.upgrade()?;
            let hit = page_header_hit(&app, &self.down)?;
            let view = hit.view.load()?;
            (hit.tab == self.hit.tab
                && hit.engine_tab == self.hit.engine_tab
                && hit.point == self.hit.point
                && same_window(&self.hit.view, &view)
                && app
                    .engine()?
                    .page_window_drag_document_current(self.hit.engine_tab, self.down.timestamp()))
            .then_some(window)
        }
    }

    struct Replay {
        press: PagePress,
        queued: VecDeque<Retained<NSEvent>>,
        keep: bool,
    }

    struct WindowMove {
        token: u64,
        window: ObjcWeak<AnyObject>,
        pointer: NSPoint,
        origin: NSPoint,
        latest: NSPoint,
        following: bool,
    }

    impl WindowMove {
        fn place(&self, window: &AnyObject) {
            let key: bool = unsafe { msg_send![window, isKeyWindow] };
            if !self.following || !key || !can_move(window) {
                return;
            }
            let frame = frame(window);
            let next = moved_origin(self.origin, self.pointer, self.latest);
            if next == frame.origin {
                return;
            }
            unsafe {
                let proposed = NSRect::new(next, frame.size);
                let screen: *const AnyObject = msg_send![window, screen];
                let constrained: NSRect =
                    msg_send![window, constrainFrameRect: proposed, toScreen: screen];
                let _: () = msg_send![window, setFrameOrigin: constrained.origin];
            }
        }
    }

    #[derive(Default)]
    struct Input {
        press: RefCell<Press>,
        replaying: RefCell<Option<Replay>>,
        sequence: Cell<u64>,
    }

    fn inside_header(x: f64, from_top: f64, width: f64, height: f64) -> bool {
        x >= 0.0 && x < width && from_top >= 0.0 && from_top < height.min(HEADER_HEIGHT)
    }

    fn moved(origin: NSPoint, at: NSPoint) -> bool {
        (at.x - origin.x).hypot(at.y - origin.y) > DRAG_DISTANCE
    }

    fn buffer_drag<T>(drags: &mut Vec<T>, probe: Option<Probe>, event: T) -> bool {
        if drags.len() == MAX_BUFFERED_DRAGS {
            if probe == Some(Probe::Press) {
                return false;
            }
            drags.pop();
        }
        drags.push(event);
        true
    }

    fn can_move(window: &AnyObject) -> bool {
        unsafe {
            let visible: bool = msg_send![window, isVisible];
            let movable: bool = msg_send![window, isMovable];
            let style: usize = msg_send![window, styleMask];
            visible && movable && style & FULL_SCREEN == 0
        }
    }

    fn accepts_page_press(window: &AnyObject, event: &NSEvent) -> bool {
        if !can_move(window) {
            return false;
        }
        unsafe {
            let app: *const AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let active: bool = msg_send![app, isActive];
            let key: bool = msg_send![window, isKeyWindow];
            let modal: *const AnyObject = msg_send![app, modalWindow];
            let sheet: *const AnyObject = msg_send![window, attachedSheet];
            let resize: bool =
                msg_send![window, respondsToSelector: sel!(_resizeDirectionForMouseLocation:)];
            let in_resize_zone = resize && {
                let direction: isize =
                    msg_send![window, _resizeDirectionForMouseLocation: event.locationInWindow()];
                direction != -1
            };
            active && key && modal.is_null() && sheet.is_null() && !in_resize_zone
        }
    }

    fn page_header_hit(app: &AppCoordinator, event: &NSEvent) -> Option<PageHit> {
        let view = crate::scroll_zoom::page_view_under(event)?;
        let point = unsafe {
            let bounds: NSRect = msg_send![&*view, bounds];
            let flipped: bool = msg_send![&*view, isFlipped];
            let from: *const AnyObject = ptr::null();
            let point: NSPoint =
                msg_send![&*view, convertPoint: event.locationInWindow(), fromView: from];
            let x = point.x - bounds.origin.x;
            let y = point.y - bounds.origin.y;
            let y = if flipped { y } else { bounds.size.height - y };
            inside_header(x, y, bounds.size.width, bounds.size.height)
                .then(|| NSPoint::new(x / bounds.size.width, y / bounds.size.height))
        }?;
        let tab = crate::scroll_zoom::tab_under_event(event)?;
        let engine_tab = app.engine_tab(&tab)?;
        let state = app.store.snapshot();
        let tab_state = state.tab(tab.as_str())?;
        let window = tab_state.window_id.as_str();
        let active = state.window(window)?.active_tab() == Some(&tab);
        let web = tab_state.url.starts_with("https://") || tab_state.url.starts_with("http://");
        (active
            && web
            && !crate::webkit::page::has(&tab)
            && (state.settings.drag_window_from_any_site
                || state.page_frame_inset_in(window, false) == 0.0))
            .then(|| PageHit {
                tab,
                engine_tab,
                view: ObjcWeak::new(&*view),
                point,
            })
    }

    fn frame(window: &AnyObject) -> NSRect {
        unsafe { msg_send![window, frame] }
    }

    fn screen_point(window: &AnyObject, event: &NSEvent) -> NSPoint {
        if let Some(cg) = event.CGEvent() {
            return CGEvent::unflipped_location(Some(&cg));
        }
        unsafe { msg_send![window, convertPointToScreen: event.locationInWindow()] }
    }

    fn moved_origin(origin: NSPoint, start: NSPoint, current: NSPoint) -> NSPoint {
        NSPoint::new(
            origin.x + current.x - start.x,
            origin.y + current.y - start.y,
        )
    }

    fn left_button_held() -> bool {
        let buttons: usize = unsafe { msg_send![class!(NSEvent), pressedMouseButtons] };
        buttons & 1 != 0
    }

    fn plain_down(event: &NSEvent) -> bool {
        let modifiers = NSEventModifierFlags::Control
            | NSEventModifierFlags::Command
            | NSEventModifierFlags::Option
            | NSEventModifierFlags::Shift;
        event.clickCount() == 1
            && !event.modifierFlags().intersects(modifiers)
            && unsafe {
                let current: *const AnyObject = msg_send![class!(NSCursor), currentCursor];
                let arrow: *const AnyObject = msg_send![class!(NSCursor), arrowCursor];
                !current.is_null() && ptr::eq(current, arrow)
            }
    }

    fn same_window(pressed: &ObjcWeak<AnyObject>, event: &AnyObject) -> bool {
        pressed
            .load()
            .is_some_and(|pressed| ptr::eq(&*pressed, event))
    }

    fn same_event(queued: &NSEvent, event: &NSEvent) -> bool {
        let kind = queued.r#type();
        kind == event.r#type()
            && queued.windowNumber() == event.windowNumber()
            && queued.timestamp() == event.timestamp()
            && (!matches!(
                kind,
                NSEventType::LeftMouseDown
                    | NSEventType::LeftMouseDragged
                    | NSEventType::LeftMouseUp
            ) || queued.eventNumber() == event.eventNumber())
    }

    impl Input {
        fn replay(
            &self,
            app: &Weak<AppCoordinator>,
            press: PagePress,
            after: Option<&NSEvent>,
        ) -> bool {
            if press.recipient(app).is_none() {
                return false;
            }
            let queued: VecDeque<_> = std::iter::once(press.down.clone())
                .chain(press.drags.iter().cloned())
                .chain(after.map(|event| event.retain()))
                .collect();
            self.replaying.replace(Some(Replay {
                press,
                queued: queued.clone(),
                keep: false,
            }));
            unsafe {
                let app: *const AnyObject = msg_send![class!(NSApplication), sharedApplication];
                for event in queued.iter().rev() {
                    let _: () = msg_send![app, postEvent: &**event, atStart: true];
                }
            }
            after.is_some()
        }

        fn handle_replayed(&self, app: &Weak<AppCoordinator>, event: &NSEvent) -> Option<bool> {
            let mut replay = self.replaying.take()?;
            if !replay
                .queued
                .front()
                .is_some_and(|next| same_event(next, event))
            {
                self.replaying.replace(Some(replay));
                return None;
            }
            replay.queued.pop_front();
            if event.r#type() == NSEventType::LeftMouseDown {
                replay.keep = replay.press.recipient(app).is_some();
            }
            let consume = !replay.keep;
            if !replay.queued.is_empty() {
                self.replaying.replace(Some(replay));
            }
            Some(consume)
        }

        fn follow_if_native_declines(&self, token: u64) {
            let previous = self.press.take();
            let mut moving = match previous {
                Press::Moving(moving) if moving.token == token => moving,
                previous => {
                    self.press.replace(previous);
                    return;
                }
            };
            let Some(window) = moving.window.load().filter(|_| left_button_held()) else {
                return;
            };
            moving.following = true;
            moving.place(&window);
            if self.sequence.get() == token {
                self.press.replace(Press::Moving(moving));
            }
        }

        fn start_move(self: &Rc<Self>, window: &AnyObject, press: PagePress, latest: NSPoint) {
            let input = self.clone();
            let token = press.token;
            self.press.replace(Press::Moving(WindowMove {
                token,
                window: press.window,
                pointer: press.pointer,
                origin: press.frame.origin,
                latest,
                following: false,
            }));
            ardia_telemetry::counts::add_for(press.consent.as_ref(), "window_drags_native", 1);
            let selector = sel!(performWindowDragWithEvent:completionHandler:);
            unsafe {
                let available: bool = msg_send![window, respondsToSelector: selector];
                if available {
                    let carried = crate::counted::carried();
                    let finished = RcBlock::new(move |_: Bool| {
                        let _counting = carried.enter();
                        input.follow_if_native_declines(token);
                    });
                    let _: () = msg_send![
                        window, performWindowDragWithEvent: &*press.down, completionHandler: &*finished
                    ];
                } else {
                    let _: () = msg_send![window, performWindowDragWithEvent: &*press.down];
                }
            }
        }

        fn finish_probe(
            self: &Rc<Self>,
            app: &Weak<AppCoordinator>,
            token: u64,
            probe: Probe,
            eligible: bool,
        ) {
            let previous = self.press.take();
            let press = match previous {
                Press::Checking(press, stage) if press.token == token && stage == probe => press,
                previous => {
                    self.press.replace(previous);
                    return;
                }
            };
            let Some(window) = press.recipient(app) else {
                return;
            };
            if !eligible || !left_button_held() {
                self.replay(app, press, None);
                return;
            }
            let latest = press.drags.last().map(|event| screen_point(&window, event));
            if let Some(latest) = latest.filter(|at| moved(press.pointer, *at)) {
                if probe == Probe::Drag {
                    self.start_move(&window, press, latest);
                } else {
                    self.query(app, press, Probe::Drag);
                }
            } else {
                self.press.replace(Press::Eligible(press));
            }
        }

        fn query(self: &Rc<Self>, app: &Weak<AppCoordinator>, press: PagePress, probe: Probe) {
            let Some(coordinator) = app.upgrade() else {
                return;
            };
            let token = press.token;
            let tab = press.hit.engine_tab;
            let at = press.down.timestamp();
            let consent = press.consent.clone();
            let point = press.hit.point;
            self.press.replace(Press::Checking(press, probe));
            let any_site = coordinator
                .store
                .snapshot()
                .settings
                .drag_window_from_any_site;
            let code = super::hit_test_code(point.x, point.y, any_site);
            let input = self.clone();
            let app = app.clone();
            let engine = coordinator.engine();
            coordinator.spawn_under(consent, async move {
                let eligible =
                    match engine {
                        Some(engine) => {
                            crate::webkit::site_data::with_deadline(
                                async move {
                                    engine.page_window_drag_hit(tab, at, &code).await == Ok(true)
                                },
                                PROBE_DEADLINE,
                                false,
                            )
                            .await
                        }
                        None => false,
                    };
                input.finish_probe(&app, token, probe, eligible);
            });
        }

        fn start_probe(
            self: &Rc<Self>,
            app: &Weak<AppCoordinator>,
            event: &NSEvent,
            window: &AnyObject,
        ) -> bool {
            if !plain_down(event) || !accepts_page_press(window, event) {
                return false;
            }
            let Some(coordinator) = app.upgrade() else {
                return false;
            };
            let Some(hit) = page_header_hit(&coordinator, event) else {
                return false;
            };
            if !coordinator.engine().is_some_and(|engine| {
                engine.page_window_drag_document_current(hit.engine_tab, event.timestamp())
            }) {
                return false;
            }
            let token = self.sequence.get();
            let press = PagePress {
                token,
                window: ObjcWeak::new(window),
                frame: frame(window),
                pointer: screen_point(window, event),
                down: event.retain(),
                drags: Vec::new(),
                hit,
                consent: crate::counted::token(),
            };
            self.query(app, press, Probe::Press);
            true
        }

        fn handle(self: &Rc<Self>, app: &Weak<AppCoordinator>, event: &NSEvent) -> bool {
            if let Some(consume) = self.handle_replayed(app, event) {
                return consume;
            }
            let kind = event.r#type();
            let previous = self.press.take();
            let window: Option<Retained<AnyObject>> = unsafe { msg_send![event, window] };
            if kind == NSEventType::LeftMouseDown {
                self.sequence.set(self.sequence.get().wrapping_add(1));
                return window.is_some_and(|window| {
                    let consumed = self.start_probe(app, event, &window);
                    if consumed {
                        crate::scroll_phase::cancel_for_window(&window);
                    }
                    consumed
                });
            }
            let dragged = kind == NSEventType::LeftMouseDragged;
            let our_window = |owner: &ObjcWeak<AnyObject>| {
                window
                    .as_deref()
                    .is_some_and(|window| same_window(owner, window))
            };
            let stage = match &previous {
                Press::Checking(_, stage) => Some(*stage),
                _ => None,
            };
            match previous {
                Press::Moving(mut moving) => {
                    let Some(window) = window.as_deref().filter(|_| our_window(&moving.window))
                    else {
                        return false;
                    };
                    if !dragged && kind != NSEventType::LeftMouseUp {
                        self.press.replace(Press::Moving(moving));
                        return false;
                    }
                    moving.latest = screen_point(window, event);
                    moving.place(window);
                    if dragged {
                        self.press.replace(Press::Moving(moving));
                    }
                    true
                }
                Press::Checking(mut press, _) | Press::Eligible(mut press) => {
                    let same = our_window(&press.window);
                    if !dragged || !same || !buffer_drag(&mut press.drags, stage, event.retain()) {
                        return self.replay(app, press, same.then_some(event));
                    }
                    let at = screen_point(window.as_deref().expect("pressed window"), event);
                    if let Some(stage) = stage {
                        self.press.replace(Press::Checking(press, stage));
                    } else if moved(press.pointer, at) {
                        self.query(app, press, Probe::Drag);
                    } else {
                        self.press.replace(Press::Eligible(press));
                    }
                    true
                }
                Press::Idle => false,
            }
        }
    }

    pub(super) fn install(app: Weak<AppCoordinator>) {
        let input = Rc::new(Input::default());
        let handler = RcBlock::new(move |event: ptr::NonNull<NSEvent>| -> *mut NSEvent {
            if input.handle(&app, unsafe { event.as_ref() }) {
                ptr::null_mut()
            } else {
                event.as_ptr()
            }
        });
        let mask = (1u64 << NSEventType::LeftMouseDown.0)
            | (1u64 << NSEventType::LeftMouseDragged.0)
            | (1u64 << NSEventType::LeftMouseUp.0)
            | (1u64 << NSEventType::ScrollWheel.0)
            | (1u64 << NSEventType::Magnify.0);
        let monitor: Option<Retained<AnyObject>> = unsafe {
            msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask, handler: &*handler]
        };
        std::mem::forget(monitor);
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_page_check_accepts_any_blank_element_only_when_any_site_is_on() {
            let on = super::super::hit_test_code(0.5, 0.01, true);
            let off = super::super::hit_test_code(0.5, 0.01, false);
            assert!(on.ends_with("(0.50000000, 0.01000000, true)\n"));
            assert!(off.ends_with("(0.50000000, 0.01000000, false)\n"));
        }

        #[test]
        fn a_qualified_press_keeps_its_latest_drag_after_pointer_jitter() {
            let mut drags = (0..MAX_BUFFERED_DRAGS).collect::<Vec<_>>();
            assert!(!buffer_drag(
                &mut drags,
                Some(Probe::Press),
                MAX_BUFFERED_DRAGS
            ));
            assert_eq!(drags.last(), Some(&(MAX_BUFFERED_DRAGS - 1)));
            let threshold_sample = MAX_BUFFERED_DRAGS + 12;
            for sample in MAX_BUFFERED_DRAGS..threshold_sample {
                assert!(buffer_drag(&mut drags, None, sample));
            }
            assert!(buffer_drag(&mut drags, Some(Probe::Drag), threshold_sample));
            assert_eq!(drags.len(), MAX_BUFFERED_DRAGS);
            assert_eq!(drags.last(), Some(&threshold_sample));
        }

        #[test]
        fn replay_matches_a_wheel_without_reading_the_mouse_event_number() {
            use objc2_core_graphics::CGScrollEventUnit;

            let source =
                CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 1, -12, 0, 0)
                    .expect("scroll CGEvent");
            let original = NSEvent::eventWithCGEvent(&source).expect("AppKit scroll");
            let reposted = NSEvent::eventWithCGEvent(&source).expect("copied AppKit scroll");
            assert_eq!(reposted.r#type(), NSEventType::ScrollWheel);
            assert!(same_event(&original, &reposted));
        }

        #[test]
        fn fallback_moves_from_the_original_screen_grab_even_after_the_window_moves() {
            let origin = NSPoint::new(20.0, 70.0);
            let grabbed = NSPoint::new(700.0, 500.0);
            assert_eq!(
                moved_origin(origin, grabbed, NSPoint::new(745.0, 480.0)),
                NSPoint::new(65.0, 50.0)
            );
        }

        #[test]
        fn the_page_band_stops_at_the_page_edges_or_fifty_four_points() {
            assert!(inside_header(10.0, 0.0, 200.0, 400.0));
            assert!(inside_header(10.0, 53.9, 200.0, 400.0));
            assert!(!inside_header(10.0, 54.0, 200.0, 400.0));
            assert!(!inside_header(10.0, 50.0, 200.0, 50.0));
            assert!(!inside_header(200.0, 0.0, 200.0, 400.0));
            assert!(!inside_header(10.0, -0.1, 200.0, 400.0));
        }

        #[test]
        fn a_press_does_not_start_a_window_move_until_it_passes_three_points() {
            let start = NSPoint::new(100.0, 150.0);
            assert!(!moved(start, NSPoint::new(103.0, 150.0)));
            assert!(!moved(start, NSPoint::new(102.0, 148.0)));
            assert!(moved(start, NSPoint::new(102.5, 147.5)));
        }
    }
}

pub(crate) fn install(app: Weak<AppCoordinator>) {
    #[cfg(target_os = "macos")]
    mac::install(app);
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}
