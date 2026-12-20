use crate::onboarding::parts::{drawn_shadows, highlight};
use crate::primitives::theme_bridge::hsla;
use ardia_theme::tokens::illustration as art;
mod surface;

use super::super::source;
use super::*;
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::{focus_ring, keyboard_focus};
use gpui::{Div, Image, ImageFormat};
use std::sync::{Arc, OnceLock};

const FINDER: &str = "/System/Library/CoreServices/Finder.app";
const TERMINAL: &str = "/System/Applications/Utilities/Terminal.app";
const DOCK_APPS: [&str; 6] = [
    "/System/Applications/Mail.app",
    "/System/Applications/Messages.app",
    "/System/Applications/Maps.app",
    "/System/Applications/Photos.app",
    "/System/Applications/Music.app",
    TERMINAL,
];

const WIDTH: f32 = 760.0;
const HEIGHT: f32 = WIDTH / MOCK_ASPECT;
const DOCK_MOVE: Duration = duration::LONGER;
const MAGNIFY: Duration = duration::BASE;
const ICON: f32 = 50.0;
const DOCK_PAD: f32 = 7.0;
const LAST_SLOT: f32 = DOCK_APPS.len() as f32;
const DIVIDER: f32 = 10.0;
const OPEN: Duration = duration::MEDIUM;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Destination {
    Ardia,
    Trial,
    Current,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Choices {
    links: Destination,
    dock: bool,
    login: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Start,
    Launch,
    Login,
}

#[derive(Clone, Debug)]
pub(super) struct Desktop {
    choices: Option<Choices>,
    action: Action,
    reveal: Motion,
    terminal: Motion,
    drag_x: Option<f32>,
    window: Motion,
    pin: Motion,
    slot: Motion,
    pinned_slot: usize,
    pointer: Motion,
    zoom: Motion,
    signing_in: Option<Instant>,
    dock_caption: bool,
}

impl Default for Desktop {
    fn default() -> Self {
        Self {
            choices: None,
            action: Action::Start,
            reveal: Motion::rest(0.0),
            terminal: Motion::rest(0.0),
            drag_x: None,
            window: Motion::rest(1.0),
            pin: Motion::rest(0.0),
            slot: Motion::rest(LAST_SLOT),
            pinned_slot: 0,
            pointer: Motion::rest(0.0),
            zoom: Motion::rest(0.0),
            signing_in: None,
            dock_caption: false,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub progress: f32,
    pub running: bool,
    open: f32,
    pub(super) terminal: f32,
    drag_x: Option<f32>,
    pinned: f32,
    slot: f32,
    pointer: f32,
    zoom: f32,
    action: Action,
    choices: Choices,
    signing_in: bool,
    dock_caption: bool,
}

impl Frame {
    fn caption(self) -> &'static str {
        if self.dock_caption {
            return if self.choices.dock {
                "Ardia stays in the Dock after you quit."
            } else {
                "Ardia appears in the Dock only while it’s running."
            };
        }
        match self.action {
            Action::Start => match self.choices.links {
                Destination::Ardia => "Links from other apps open in Ardia.",
                Destination::Trial => "Links open in Ardia during your seven-day trial.",
                Destination::Current => "Links from other apps open in your current browser.",
            },
            Action::Launch => "Ardia opens from the Dock.",
            Action::Login if self.signing_in => "Signing in…",
            Action::Login if self.choices.login => "Ardia opens automatically when you sign in.",
            Action::Login => "When you sign in, Ardia stays closed.",
        }
    }
}

fn aim(motion: &mut Motion, show: bool, duration: Duration, still: bool, now: Instant) {
    let target = if show { 1.0 } else { 0.0 };
    if still {
        motion.snap(target);
    } else if motion.target() != target {
        motion.go(target, duration, Curve::EaseInOutQuad, now);
    }
}

impl Desktop {
    fn point_at(&mut self, x: f32, now: Instant) {
        if self.zoom.value(now) == 0.0 {
            self.pointer.snap(x);
        } else if self.pointer.target() != x {
            self.pointer.go(x, duration::MICRO, Curve::EaseOut, now);
        }
        aim(&mut self.zoom, true, MAGNIFY, false, now);
    }

    fn show(&mut self, action: Action, now: Instant) {
        self.action = action;
        self.dock_caption = false;
        self.signing_in = (action == Action::Login).then_some(now);
    }

    fn target_slot(&self, pinned: bool) -> f32 {
        if pinned {
            self.pinned_slot as f32
        } else {
            LAST_SLOT
        }
    }

    fn drop_at(&mut self, x: f32) -> bool {
        if x >= DockLayout::DIVIDER_X {
            return false;
        }
        let slot = ((x - DockLayout::FIRST_X) / ICON).max(0.0);
        self.pinned_slot = if x > DockLayout::DIVIDER_X - ICON * 0.4 {
            DOCK_APPS.len()
        } else {
            slot.round() as usize
        };
        true
    }

    fn update(&mut self, home: bool, choices: Choices, now: Instant, still: bool) -> Frame {
        aim(&mut self.reveal, home, PREVIEW_SWAP, still, now);
        let progress = self.reveal.value(now);
        if home {
            match self.choices {
                None => {
                    self.show(Action::Start, now);
                    self.pin.snap(if choices.dock { 1.0 } else { 0.0 });
                    self.slot.snap(self.target_slot(choices.dock));
                }
                Some(old) if old.login != choices.login => self.show(Action::Login, now),
                Some(old) if old.dock != choices.dock => self.dock_caption = true,
                Some(old) if old.links != choices.links => self.show(Action::Start, now),
                _ => {}
            }
            self.choices = Some(choices);
        } else if progress == 0.0 {
            self.choices = None;
            self.signing_in = None;
        }
        let choices = self.choices.unwrap_or(choices);
        if still
            || self
                .signing_in
                .is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_millis(460))
        {
            self.signing_in = None;
        }
        let open = match self.action {
            Action::Login => choices.login && self.signing_in.is_none(),
            _ => true,
        };
        aim(
            &mut self.window,
            !home || open || self.terminal.target() > 0.,
            OPEN,
            still,
            now,
        );
        if !home || still {
            self.zoom.snap(0.0);
            self.pointer.snap(0.0);
        }
        let target = if choices.dock { 1.0 } else { 0.0 };
        let slot = self.target_slot(choices.dock);
        if let Some(x) = self.drag_x {
            let pinned = ((DockLayout::RUNNING_X - x) / ICON).clamp(0.0, 1.0);
            let offset = x - DockLayout::FIRST_X - (1.0 - pinned) * DIVIDER * 0.5;
            self.pin.snap(pinned);
            self.slot.snap((offset / ICON).clamp(0.0, LAST_SLOT));
            if !still {
                self.pointer.snap(x);
                self.zoom.snap(1.0);
            }
        } else if still {
            self.pin.snap(target);
            self.slot.snap(slot);
        } else if self.pin.target() != target || self.slot.target() != slot {
            let remaining = (slot - self.slot.value(now)).abs() / LAST_SLOT;
            let duration = DOCK_MOVE.mul_f32(remaining.sqrt()).max(MAGNIFY);
            self.pin.go(target, duration, Curve::DockSlide, now);
            self.slot.go(slot, duration, Curve::DockSlide, now);
        }
        Frame {
            progress,
            open: self.window.value(now),
            terminal: self.terminal.value(now),
            drag_x: self.drag_x,
            pinned: self.pin.value(now),
            slot: self.slot.value(now),
            pointer: self.pointer.value(now),
            zoom: self.zoom.value(now),
            action: self.action,
            choices,
            signing_in: self.signing_in.is_some(),
            dock_caption: self.dock_caption,
            running: self.terminal.running(now)
                || self.signing_in.is_some()
                || [
                    self.window,
                    self.reveal,
                    self.pin,
                    self.slot,
                    self.pointer,
                    self.zoom,
                ]
                .iter()
                .any(|m| m.running(now)),
        }
    }
}

#[derive(Clone, Copy)]
struct DockIcon {
    x: f32,
    side: f32,
}

impl DockIcon {
    fn tile(self) -> Div {
        at(self.x, 8.0 + ICON - self.side, self.side, self.side)
    }
}

struct DockDrag {
    scale: f32,
}

fn dock_x(window: &Window, scale: f32) -> f32 {
    let center =
        (crate::scale::points(window.viewport_size().width) + parts::COLUMN - PANE_MARGIN) * 0.5;
    (crate::scale::points(window.mouse_position().x) - center) / scale
}

struct DockLayout {
    width: f32,
    visibility: f32,
    separator: f32,
    position: f32,
    lift: f32,
    pointer: f32,
    zoom: f32,
}

impl DockLayout {
    const FIRST_X: f32 = (1.0 - LAST_SLOT) * ICON * 0.5;
    const RUNNING_X: f32 = Self::FIRST_X + LAST_SLOT * ICON + DIVIDER * 0.5;
    const DIVIDER_X: f32 = LAST_SLOT * ICON * 0.5;

    fn new(frame: Frame) -> Self {
        let pinned = frame.pinned;
        let running = if frame.drag_x.is_some() {
            1.0
        } else {
            frame.open
        };
        let temporary = (1.0 - pinned) * running;
        let visibility = pinned + temporary;
        let separator = temporary * DIVIDER;
        let position = frame.slot;
        let lift = if frame.drag_x.is_some() {
            frame.zoom
        } else {
            Curve::EaseInOutQuad.apply(pinned.min(1.0 - pinned) * 6.0) * visibility
        };
        Self {
            width: 2.0 * DOCK_PAD + (1.0 + DOCK_APPS.len() as f32 + visibility) * ICON + separator,
            visibility,
            separator,
            pointer: frame.pointer,
            zoom: frame.zoom,
            position,
            lift,
        }
    }

    fn ardia_x(&self) -> f32 {
        DOCK_PAD + ICON + self.position * ICON + self.separator
    }

    fn edge(&self, x: f32) -> f32 {
        let radius = 2.25 * ICON;
        let limit = self.width * 0.5 - DOCK_PAD - ICON * 0.5;
        let wave = |center: f32| {
            let t = ((x - center) / radius).clamp(-1.0, 1.0);
            t + (std::f32::consts::PI * t).sin() / std::f32::consts::PI
        };
        let hover = self.zoom * wave(self.width * 0.5 + self.pointer.clamp(-limit, limit));
        let moving = wave(self.ardia_x() + ICON * 0.5);
        x + 0.26 * radius * (hover + (moving - hover) * self.lift)
    }

    fn icon(&self, x: f32) -> DockIcon {
        DockIcon {
            x: self.edge(x) - self.edge(0.0),
            side: self.edge(x + ICON) - self.edge(x),
        }
    }

    fn ardia(&self) -> DockIcon {
        self.icon(self.ardia_x())
    }

    fn app(&self, index: usize) -> DockIcon {
        let shift = Curve::EaseInOutQuad.apply(index as f32 + 1.0 - self.position);
        self.icon(DOCK_PAD + (index as f32 + 1.0 + shift * self.visibility) * ICON)
    }
}

fn wallpaper() -> Arc<Image> {
    static WALL: OnceLock<Arc<Image>> = OnceLock::new();
    WALL.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            include_bytes!("../../../assets/onboarding/desktop.svg").to_vec(),
        ))
    })
    .clone()
}

fn at(x: f32, y: f32, w: f32, h: f32) -> Div {
    div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h))
}

fn text(label: &'static str, size: f32, weight: FontWeight) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(size * 1.3))
        .font_weight(weight)
        .whitespace_nowrap()
        .child(label)
}

impl OnboardingWindowView {
    pub(super) fn desktop_state(
        &mut self,
        home: bool,
        terminal: bool,
        now: Instant,
        window: &Window,
        cx: &Context<Self>,
    ) -> Frame {
        let extras = &self.flow.extras;
        let system = self.system();
        let links = if system.is_default || extras.set_default.unwrap_or(true) {
            Destination::Ardia
        } else if !self.flow.redo && extras.trial.unwrap_or(false) {
            Destination::Trial
        } else {
            Destination::Current
        };
        let choices = Choices {
            links,
            dock: system.in_dock || (system.dock_available && extras.dock.unwrap_or(true)),
            login: extras.login.unwrap_or(system.login_enabled),
        };
        let desktop = &mut self.stage.desktop;
        let still = cx.reduce_motion();
        aim(&mut desktop.terminal, terminal, PREVIEW_SWAP, still, now);
        let drag_x = cx
            .active_drag_value::<DockDrag>()
            .filter(|_| home && !terminal)
            .map(|drag| dock_x(window, drag.scale));
        if desktop.drag_x.is_some() && drag_x.is_none() {
            aim(&mut desktop.zoom, false, MAGNIFY, still, now);
        }
        desktop.drag_x = drag_x;
        desktop.update(home, choices, now, still)
    }

    fn demo_interactive(&self, frame: Frame) -> bool {
        let desktop = &self.stage.desktop;
        desktop.reveal.target() > 0. && desktop.terminal.target() == 0. && frame.terminal == 0.
    }

    fn demo_button(
        &self,
        button: gpui::Stateful<Div>,
        action: Action,
        corner: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        self.demo_focus(button, corner, window, cx)
            .cursor_pointer()
            .on_click(self.demo_press(action, cx))
    }

    fn demo_press(&self, action: Action, cx: &mut Context<Self>) -> crate::onboarding::Click {
        self.listen(cx, move |this, _, cx| {
            this.stage.desktop.show(action, motion_clock::now());
            cx.notify();
        })
    }

    fn demo_focus(
        &self,
        button: gpui::Stateful<Div>,
        corner: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let id = gpui::Element::id(&button).unwrap();
        let focus = keyboard_focus(&id, true, window, cx);
        button.track_focus(&focus).when(
            focus.is_focused(window) && window.last_input_was_keyboard(),
            |el| el.child(focus_ring(self.ink().ring_on, corner, false)),
        )
    }

    pub(super) fn warm_desktop_icons(&self) {
        for path in std::iter::once(FINDER)
            .chain(DOCK_APPS)
            .chain(source::own_bundle())
        {
            self.host.file_icon(path, 64.0);
        }
    }

    fn ardia_dock_icon(&self, size: f32) -> AnyElement {
        img(source::system_app_icon(self.host.as_ref(), 64.0))
            .size(px(size))
            .into_any_element()
    }

    fn desktop_icon(&self, path: &'static str, size: f32) -> AnyElement {
        if let Some(image) = self.host.file_icon(path, 64.0) {
            img(image).size(px(size)).into_any_element()
        } else {
            div().size(px(size)).into_any_element()
        }
    }

    fn preview_dock(
        &self,
        frame: Frame,
        scale: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let editable = self.system().dock_available
            && !self.system().in_dock
            && self.demo_interactive(frame)
            && scale > 0.0;
        let dock = DockLayout::new(frame);
        let left = dock.edge(0.0);
        let width = dock.edge(dock.width) - left;
        let app = |icon: DockIcon, path| icon.tile().child(self.desktop_icon(path, icon.side));
        at((WIDTH - dock.width) * 0.5 + left, HEIGHT - 79., width, 66.)
            .id("onboarding-preview-dock")
            .on_mouse_move(
                cx.listener(move |this, _: &gpui::MouseMoveEvent, window, cx| {
                    if cx.reduce_motion() || scale <= 0.0 || cx.has_active_drag() {
                        return;
                    }
                    let x = dock_x(window, scale);
                    this.stage.desktop.point_at(x, motion_clock::now());
                    cx.notify();
                }),
            )
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered {
                    aim(
                        &mut this.stage.desktop.zoom,
                        false,
                        MAGNIFY,
                        cx.reduce_motion(),
                        motion_clock::now(),
                    );
                    cx.notify();
                }
            }))
            .when(editable, |el| {
                el.on_drop(cx.listener(move |this, drag: &DockDrag, window, cx| {
                    let pinned = this.stage.desktop.drop_at(dock_x(window, drag.scale));
                    this.flow.extras.dock = Some(pinned);
                    cx.notify();
                }))
            })
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(art::DOCK_RADIUS))
                    .bg(hsla(art::DOCK_FILL))
                    .border(px(1.))
                    .border_color(highlight(96. / 255.))
                    .shadow(drawn_shadows(&art::DOCK_SHADOW, false, 1.)),
            )
            .child(app(dock.icon(DOCK_PAD), FINDER))
            .children(DOCK_APPS.into_iter().enumerate().map(|(index, path)| {
                let icon = dock.app(index);
                app(icon, path).when(path == TERMINAL && frame.terminal > 0.0, |el| {
                    el.child(
                        at(icon.side * 0.5 - 2., icon.side - 1., 4., 4.)
                            .rounded_full()
                            .opacity(frame.terminal)
                            .bg(self.ink().title),
                    )
                })
            }))
            .when(dock.separator > 0., |el| {
                let end = dock.app(DOCK_APPS.len() - 1);
                el.child(
                    at(end.x + end.side + dock.separator * 0.5, 16., 1., 34.)
                        .opacity(dock.separator / DIVIDER)
                        .bg(highlight(1. / 3.)),
                )
            })
            .when(dock.visibility > 0., |el| {
                let icon = dock.ardia();
                el.child(
                    icon.tile()
                        .id("onboarding-preview-launch")
                        .debug_selector(|| "onboarding-preview-launch".into())
                        .opacity(dock.visibility)
                        .rounded(px(radius::card()))
                        .when(self.demo_interactive(frame), |el| {
                            self.demo_button(
                                el.a11y_button("Preview opening Ardia from the Dock"),
                                Action::Launch,
                                radius::card(),
                                window,
                                cx,
                            )
                        })
                        .when(editable, |el| {
                            el.on_drag(DockDrag { scale }, |_, _, _, cx| {
                                cx.new(|_| crate::primitives::controls::EmptyDrag)
                            })
                        })
                        .child(self.ardia_dock_icon(icon.side))
                        .when(frame.open > 0.0, |el| {
                            el.child(
                                at(icon.side * 0.5 - 2., icon.side - 1., 4., 4.)
                                    .rounded_full()
                                    .opacity(frame.open * (1.0 - dock.lift))
                                    .bg(self.ink().title),
                            )
                        }),
                )
            })
    }

    pub(in crate::onboarding) fn dismiss_preview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if cx.active_drag_value::<DockDrag>().is_some() {
            cx.stop_active_drag(window);
            cx.notify();
        } else {
            self.skip_intro(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHOICES: Choices = Choices {
        links: Destination::Ardia,
        dock: true,
        login: false,
    };

    #[gpui::test]
    fn desktop_buttons_follow_tab_order_and_activate_on_key_up(cx: &mut gpui::TestAppContext) {
        use crate::onboarding::Step;

        cx.update(|cx| {
            crate::platform::set(ardia_state::platform::Platform::Mac, cx);
            crate::bind_global_keybindings(cx);
        });
        let host = crate::mock::MockUiHost::fresh();
        let handle = cx.add_window(|window, cx| {
            cx.set_reduce_motion(true);
            let mut view = OnboardingWindowView::open(host, true, window, cx);
            view.flow.go_to(Step::Home, 0);
            view
        });
        let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
        visual.simulate_resize(gpui::size(gpui::px(1360.), gpui::px(860.)));
        visual.run_until_parked();
        handle
            .update(&mut visual, |view, _, cx| {
                view.probed_system = Some(crate::host::OnboardingSystem {
                    in_dock: true,
                    ..view.system()
                });
                cx.notify();
            })
            .unwrap();
        visual.run_until_parked();
        assert!(visual.debug_bounds("onboarding-preview-launch").is_some());
        assert!(visual.debug_bounds("onboarding-replay-login").is_some());
        for (tab, key, expected) in [
            ("tab", "enter", Action::Launch),
            ("tab", "space", Action::Login),
            ("shift-tab", "space", Action::Launch),
        ] {
            visual.simulate_keystrokes(tab);
            visual.run_until_parked();
            assert!(visual.debug_bounds("focus-ring").is_some());
            visual.simulate_keystrokes(key);
            visual.simulate_event(gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse(key).unwrap(),
            });
            visual.run_until_parked();
            handle
                .read_with(&visual, |view, _| {
                    assert_eq!(view.stage.desktop.action, expected);
                })
                .unwrap();
        }
        for (key, step) in [("up", Step::Pins), ("down", Step::Home)] {
            visual.simulate_keystrokes(key);
            visual.run_until_parked();
            assert_eq!(
                handle.read_with(&visual, |view, _| view.step()).unwrap(),
                step
            );
        }
        visual.simulate_keystrokes("shift-tab");
        visual.run_until_parked();
        visual.simulate_resize(gpui::size(gpui::px(800.), gpui::px(860.)));
        visual.run_until_parked();
        assert!(visual.debug_bounds("onboarding-replay-login").is_none());
        visual.simulate_keystrokes("up");
        visual.run_until_parked();
        assert_eq!(
            handle.read_with(&visual, |view, _| view.step()).unwrap(),
            Step::Pins
        );
    }

    #[test]
    fn the_desktop_reverses_in_place_and_preserves_the_page() {
        let mut desktop = Desktop::default();
        let start = Instant::now();
        desktop.update(true, CHOICES, start, false);
        let turn = start + PREVIEW_SWAP / 2;
        let entering = desktop.update(true, CHOICES, turn, false);
        assert_eq!(entering.progress, 0.5);
        let leaving = desktop.update(false, CHOICES, turn, false);
        assert_eq!(leaving.progress, entering.progress);
        let returned = desktop.update(false, CHOICES, turn + PREVIEW_SWAP, false);
        assert_eq!(returned.progress, 0.0);
        assert!(!returned.running);
    }

    #[test]
    fn changing_the_default_only_updates_the_destination_caption() {
        let mut desktop = Desktop::default();
        let now = Instant::now();
        for links in [Destination::Ardia, Destination::Trial, Destination::Current] {
            let frame = desktop.update(true, Choices { links, ..CHOICES }, now, true);
            assert_eq!(frame.action, Action::Start);
            assert_eq!(
                frame.caption().contains("current browser"),
                links == Destination::Current
            );
            assert!(!frame.running);
        }
    }

    #[test]
    fn the_running_icon_crosses_the_dock_once_and_can_reverse_in_place() {
        let mut desktop = Desktop::default();
        let now = Instant::now();
        let unpinned = Choices {
            dock: false,
            ..CHOICES
        };
        desktop.update(true, unpinned, now, true);
        let mut previous = f32::INFINITY;
        for step in 0..=60 {
            let frame = desktop.update(true, CHOICES, now + DOCK_MOVE * step / 60, false);
            assert_eq!(frame.open, 1.0);
            let dock = DockLayout::new(frame);
            let DockIcon { x, side } = dock.ardia();
            assert_eq!(dock.visibility, 1.0);
            let center = x + side * 0.5 + dock.edge(0.0) - dock.width * 0.5;
            assert!(center < previous);
            if step == 0 {
                assert!(x > dock.app(DOCK_APPS.len() - 1).x + ICON);
            } else if step == 30 {
                assert!(side > ICON * 1.4 && side < ICON * 1.6);
                assert!(dock.app(2).side > dock.app(0).side);
                assert!(dock.app(3).side > dock.app(5).side);
            } else if step == 60 {
                assert_eq!((x, side), (DOCK_PAD + ICON, ICON));
            }
            let mut prior = dock.icon(DOCK_PAD);
            for index in 0..DOCK_APPS.len() {
                let next = dock.app(index);
                assert!(next.x + 0.001 >= prior.x + prior.side);
                prior = next;
            }
            previous = center;
        }
        let start = now + DOCK_MOVE;
        desktop.update(true, unpinned, start, false);
        let turn = start + DOCK_MOVE / 2;
        let outgoing = desktop.update(true, unpinned, turn, false);
        let incoming = desktop.update(true, CHOICES, turn, false);
        assert_eq!(outgoing.pinned, incoming.pinned);
        assert!((incoming.pinned - 0.5).abs() < 0.001);
        let still = desktop.update(true, unpinned, turn, true);
        assert_eq!(still.pinned, 0.0);
        assert!(!still.running);
    }

    #[test]
    fn dragging_tracks_the_pointer_and_cancellation_returns_to_the_original_slot() {
        let mut desktop = Desktop::default();
        let now = Instant::now();
        let unpinned = Choices {
            dock: false,
            ..CHOICES
        };
        desktop.update(true, unpinned, now, true);
        for x in (-125..=180).rev() {
            desktop.drag_x = Some(x as f32);
            let frame = desktop.update(true, unpinned, now, false);
            let dock = DockLayout::new(frame);
            let icon = dock.ardia();
            let center = icon.x + icon.side * 0.5 + dock.edge(0.0) - dock.width * 0.5;
            assert!((center - x as f32).abs() < 0.001);
            assert!(!frame.choices.dock);
        }
        desktop.drag_x = None;
        let released = desktop.update(true, unpinned, now, false);
        assert_eq!(released.pinned, 1.0);
        assert_eq!(
            desktop
                .update(true, unpinned, now + DOCK_MOVE, false)
                .pinned,
            0.0
        );
        desktop.drag_x = Some(-125.0);
        desktop.update(true, unpinned, now + DOCK_MOVE, false);
        desktop.drag_x = None;
        let dropped = desktop.update(true, CHOICES, now + DOCK_MOVE, false);
        assert_eq!(dropped.pinned, 1.0);
        assert!(!dropped.running);
    }

    #[test]
    fn every_dock_gap_accepts_a_drop_and_preserves_the_other_apps() {
        for index in 0..=DOCK_APPS.len() {
            let mut desktop = Desktop::default();
            let now = Instant::now();
            let unpinned = Choices {
                dock: false,
                ..CHOICES
            };
            desktop.update(true, unpinned, now, true);
            let x = (DockLayout::FIRST_X + index as f32 * ICON).min(DockLayout::DIVIDER_X - 5.);
            desktop.drag_x = Some(x);
            desktop.update(true, unpinned, now, false);
            assert!(desktop.drop_at(x));
            desktop.drag_x = None;
            desktop.update(true, CHOICES, now, false);
            let dropped = desktop.update(true, CHOICES, now + DOCK_MOVE, false);
            assert_eq!(dropped.slot, index as f32);
            let dock = DockLayout::new(Frame {
                zoom: 0.,
                ..dropped
            });
            let mut items: Vec<_> = (0..DOCK_APPS.len()).map(|i| dock.app(i)).collect();
            items.insert(index, dock.ardia());
            for (i, icon) in items.iter().enumerate() {
                assert_eq!(icon.x, DOCK_PAD + (i + 1) as f32 * ICON);
            }
            assert!(!desktop.drop_at(DockLayout::RUNNING_X));
            let right = desktop.update(true, unpinned, now + DOCK_MOVE, true);
            assert_eq!(right.pinned, 0.);
            assert_eq!(right.slot, LAST_SLOT);
            let restored = desktop.update(true, CHOICES, now + DOCK_MOVE, true);
            assert_eq!(restored.slot, index as f32);
        }
    }

    #[test]
    fn terminal_restores_the_browser_after_previewing_login_off() {
        let mut desktop = Desktop::default();
        let now = Instant::now();
        desktop.update(true, CHOICES, now, true);
        desktop.show(Action::Login, now);
        assert_eq!(desktop.update(true, CHOICES, now, true).open, 0.);
        desktop.terminal.snap(1.);
        let frame = desktop.update(true, CHOICES, now, true);
        assert_eq!((frame.open, frame.terminal, frame.running), (1., 1., false));
        desktop.terminal.snap(0.);
        assert_eq!(desktop.update(true, CHOICES, now, true).open, 0.);
    }

    #[test]
    fn terminal_reverses_without_moving_the_desktop_or_the_dock() {
        let mut desktop = Desktop::default();
        let start = Instant::now();
        desktop.update(true, CHOICES, start, true);
        aim(&mut desktop.terminal, true, PREVIEW_SWAP, false, start);
        let turn = start + PREVIEW_SWAP / 2;
        let entering = desktop.update(true, CHOICES, turn, false);
        assert_eq!(entering.terminal, 0.5);
        assert!(entering.running);
        aim(&mut desktop.terminal, false, PREVIEW_SWAP, false, turn);
        let leaving = desktop.update(true, CHOICES, turn, false);
        assert_eq!(leaving.terminal, entering.terminal);
        let returned = desktop.update(true, CHOICES, turn + PREVIEW_SWAP, false);
        assert_eq!(returned.terminal, 0.0);
        for frame in [entering, leaving, returned] {
            assert_eq!((frame.progress, frame.open, frame.pinned), (1.0, 1.0, 1.0));
        }
        aim(
            &mut desktop.terminal,
            true,
            PREVIEW_SWAP,
            true,
            turn + PREVIEW_SWAP,
        );
        let still = desktop.update(true, CHOICES, turn + PREVIEW_SWAP, true);
        assert_eq!(still.terminal, 1.0);
        assert!(!still.running);
    }

    #[test]
    fn dock_magnification_follows_the_pointer_without_overlapping_neighbors() {
        let mut desktop = Desktop::default();
        let now = Instant::now();
        let rest = desktop.update(true, CHOICES, now, true);
        let dock = DockLayout::new(rest);
        let center = dock.ardia().x + ICON * 0.5 - dock.width * 0.5;
        desktop.point_at(center, now);
        let mid = desktop.update(true, CHOICES, now + MAGNIFY / 2, false);
        let focused = desktop.update(true, CHOICES, now + MAGNIFY, false);
        let zoomed = DockLayout::new(focused);
        assert!(DockLayout::new(mid).ardia().side > ICON);
        assert!(zoomed.ardia().side > zoomed.app(0).side);
        assert!(zoomed.app(0).side > zoomed.app(1).side);
        for x in -230..=230 {
            let dock = DockLayout::new(Frame {
                pointer: x as f32,
                ..focused
            });
            let mut previous = dock.icon(DOCK_PAD);
            for icon in
                std::iter::once(dock.ardia()).chain((0..DOCK_APPS.len()).map(|i| dock.app(i)))
            {
                assert!(icon.x + 0.001 >= previous.x + previous.side);
                previous = icon;
            }
        }
        desktop.point_at(-center, now + MAGNIFY);
        let moved = desktop.update(true, CHOICES, now + MAGNIFY * 2, false);
        assert!(DockLayout::new(moved).app(4).side > zoomed.app(4).side);
        let still = desktop.update(true, CHOICES, now + MAGNIFY * 2, true);
        assert_eq!(still.zoom, 0.0);
        assert!(!still.running);
    }

    #[test]
    fn the_dock_and_login_choices_are_independent_while_ardia_is_closed() {
        let mut desktop = Desktop::default();
        let now = Instant::now();
        desktop.update(true, CHOICES, now, true);
        desktop.show(Action::Login, now);
        let unpinned = Choices {
            dock: false,
            ..CHOICES
        };
        desktop.update(true, unpinned, now, true);
        let start = now + DOCK_MOVE;
        let closed = desktop.update(true, unpinned, start, false);
        assert_eq!((closed.open, closed.pinned), (0.0, 0.0));
        let pinned = desktop.update(true, CHOICES, start, true);
        assert_eq!((pinned.open, pinned.pinned), (0.0, 1.0));
        desktop.show(Action::Launch, start);
        assert_eq!(desktop.update(true, CHOICES, start, true).open, 1.0);
        let login = Choices {
            login: true,
            ..CHOICES
        };
        let start = now + OPEN * 2;
        desktop.update(true, login, start, false);
        let waiting = desktop.update(true, login, start + OPEN, false);
        assert!(waiting.signing_in && waiting.running);
        assert_eq!(waiting.open, 0.0);
        let signed_in = start + Duration::from_millis(460);
        desktop.update(true, login, signed_in, false);
        let ready = desktop.update(true, login, signed_in + OPEN, false);
        assert_eq!(ready.open, 1.0);
        assert!(!ready.running);
        assert_eq!(
            desktop.update(true, CHOICES, signed_in + OPEN, true).open,
            0.0
        );
    }
}
