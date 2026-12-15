use std::ptr::NonNull;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AppContext, Context, FocusHandle, Focusable, Image, ImageFormat,
    IntoElement, KeyDownEvent, NativeView, ParentElement, Render, Styled, Task, TitlebarOptions,
    Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, img,
    prelude::*,
};

use ardia_theme::layout::{CARD_INSET, DEFAULT_WINDOW_CORNER_RADIUS};
use ardia_theme::motion::{CubicBezier, duration, ease};

use super::intro;
use super::mock::{STRIP_H, frame_lights};
use crate::host::UiHost;
use crate::look::system_dark;

pub const APPEAR_IN: f32 = duration::LONGER.as_secs_f32();
pub const READY_TIMEOUT: Duration = Duration::from_millis(2500);
pub const CARD_AFTER_WINDOW: Duration = duration::SLOWER;
const PREPARE_PICKER: f32 = 1.1;
const LANDING: f32 = 1.24;
const LANDED: f32 = 0.75;
pub const HANDOFF: f32 = duration::LONG.as_secs_f32();
const DUSK_REVEAL: f32 = 1.05;
pub const SKIP_FADE: f32 = duration::SLOW.as_secs_f32();
pub const COVER_DEADLINE: Duration = Duration::from_millis(15000);
pub const LONGEST_TICK: Duration = Duration::from_millis(100);
pub const SHORTEST_TICK: Duration = Duration::from_millis(4);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Exit {
    Timed,
    Skipped(Instant),
}

pub struct Poster {
    pub aspect: f32,
    pub horizon: f32,
    pub bytes: &'static [u8],
}

pub const DAWN: [Poster; 4] = [
    Poster {
        aspect: 2.4,
        horizon: 0.65,
        bytes: include_bytes!("../../assets/meadow/dawn-wider-2400.webp"),
    },
    Poster {
        aspect: 1.777_777_8,
        horizon: 0.65,
        bytes: include_bytes!("../../assets/meadow/dawn-wide-1920.webp"),
    },
    Poster {
        aspect: 1.6,
        horizon: 0.65,
        bytes: include_bytes!("../../assets/meadow/dawn-laptop-1920.webp"),
    },
    Poster {
        aspect: 1.299_484_9,
        horizon: 0.65,
        bytes: include_bytes!("../../assets/meadow/dawn-mid-1600.webp"),
    },
];

pub fn nearest_poster(aspect: f32) -> usize {
    let score = |p: &Poster| (p.aspect / aspect.max(0.01)).ln().abs();
    (0..DAWN.len())
        .min_by(|a, b| score(&DAWN[*a]).total_cmp(&score(&DAWN[*b])))
        .unwrap_or(0)
}

fn poster_image(index: usize) -> Arc<Image> {
    static CACHE: OnceLock<Vec<Arc<Image>>> = OnceLock::new();
    let all = CACHE.get_or_init(|| {
        DAWN.iter()
            .map(|p| Arc::new(Image::from_bytes(ImageFormat::Webp, p.bytes.to_vec())))
            .collect()
    });
    Arc::clone(&all[index.min(all.len() - 1)])
}

pub fn handoff_curve(t: f32) -> f32 {
    ease::bezier(CubicBezier::EASE_IN_OUT_SINE, t)
}

#[derive(Clone, Copy)]
pub(crate) struct BrowserFrame {
    pub bounds: gpui::Bounds<gpui::Pixels>,
    pub display: gpui::DisplayId,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct LandingFrame {
    pub bounds: gpui::Bounds<gpui::Pixels>,
    pub scale: f32,
    pub tint: [gpui::Hsla; 2],
}

pub(super) type LandingTarget = std::rc::Rc<std::cell::Cell<Option<LandingFrame>>>;

fn picker_frame(cx: &App) -> Option<LandingFrame> {
    cx.windows().into_iter().find_map(|handle| {
        let view = handle
            .downcast::<super::OnboardingWindowView>()?
            .read(cx)
            .ok()?;
        view.stage.landing.get()
    })
}

pub(crate) fn browser_frame(host: &dyn UiHost, cx: &mut App) -> Option<BrowserFrame> {
    let state = host.store().snapshot();
    let handle = crate::window::WindowRegistry::get(state.main_window_for(None)?, cx)?;
    handle
        .update(cx, |_, window, cx| {
            let bounds = window.bounds();
            if bounds.size.width <= gpui::px(0.) || bounds.size.height <= gpui::px(0.) {
                return None;
            }
            Some(BrowserFrame {
                bounds,
                display: window.display(cx)?.id(),
            })
        })
        .ok()
        .flatten()
}

fn landing_opacity(progress: f32) -> f32 {
    1.0 - handoff_curve((progress - LANDED) / (1. - LANDED))
}

fn landing_progress(progress: f32) -> f32 {
    handoff_curve((progress - 0.16) / (LANDED - 0.16))
}

fn frame_reveal(progress: f32) -> f32 {
    handoff_curve(progress / 0.20)
}

fn landing_bounds(
    size: gpui::Size<gpui::Pixels>,
    target: gpui::Bounds<gpui::Pixels>,
    t: f32,
) -> gpui::Bounds<gpui::Pixels> {
    let p = landing_progress(t);
    gpui::Bounds::new(
        target.origin * p,
        gpui::size(
            size.width + (target.size.width - size.width) * p,
            size.height + (target.size.height - size.height) * p,
        ),
    )
}

fn window_frame(
    browser: LandingFrame,
    bounds: gpui::Bounds<gpui::Pixels>,
    reveal: f32,
    scale: f32,
) -> gpui::Div {
    div()
        .absolute()
        .left(bounds.left())
        .top(bounds.top())
        .w(bounds.size.width)
        .h(bounds.size.height)
        .rounded(gpui::px(DEFAULT_WINDOW_CORNER_RADIUS * scale * reveal))
        .bg(gpui::linear_gradient(
            180.,
            gpui::linear_color_stop(browser.tint[0], 0.),
            gpui::linear_color_stop(browser.tint[1], 1.),
        ))
        .child(frame_lights(scale).opacity(handoff_curve((reveal - 0.4) / 0.6)))
}

pub struct IntroWindowView {
    browser: Option<LandingFrame>,
    host: Arc<dyn UiHost>,
    focus: FocusHandle,
    night: bool,
    view: Option<NativeView>,
    created: Instant,
    began: Option<Instant>,
    ready_at: Option<Instant>,
    exit: Option<Exit>,
    finished: Option<Instant>,
    was_active: bool,
    handed_over: bool,
    consent: Option<ardia_telemetry::consent::Consent>,
    _clock: Task<()>,
}

impl Focusable for IntroWindowView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl IntroWindowView {
    pub fn new(host: Arc<dyn UiHost>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        host.cover_screen(window);
        let night = system_dark(window.appearance());
        let view = host.open_meadow(night, false).and_then(|handle| {
            let raw = NonNull::new(handle.0)?;
            unsafe { NativeView::new(raw, window, cx) }.ok()
        });
        if let Some(view) = &view {
            view.set_scales_by_layer(true);
        }
        if !night {
            host.set_meadow_alpha(0.0);
        }
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let host_active = host.app_active();
        let clock = cx.spawn_in(window, async move |view, cx| {
            loop {
                let Ok(Some(wait)) = view.update(cx, |view, cx| {
                    view.next_tick(cx.background_executor().now())
                }) else {
                    break;
                };
                cx.background_executor().timer(wait).await;
                let ticked = view.update_in(cx, |view, window, cx| {
                    let now = cx.background_executor().now();
                    view.presence(now, window, cx);
                    cx.notify();
                });
                if ticked.is_err() {
                    break;
                }
            }
        });
        IntroWindowView {
            browser: None,
            host,
            focus,
            night,
            view,
            created: cx.background_executor().now(),
            began: None,
            ready_at: None,
            exit: None,
            finished: None,
            was_active: host_active,
            handed_over: false,
            consent: ardia_telemetry::counts::consent_in_scope(),
            _clock: clock,
        }
    }

    pub fn handed_over(&self) -> bool {
        self.handed_over
    }

    fn next_tick(&self, now: Instant) -> Option<Duration> {
        if self.finished.is_some() {
            return None;
        }
        let mut due = Vec::new();
        if !self.handed_over {
            due.push(self.created + COVER_DEADLINE);
        }
        match self.began {
            None => due.push(self.created + READY_TIMEOUT),
            Some(began) if self.exit.is_none() => {
                let prepare = began + Duration::from_secs_f32(intro::exit_at() - PREPARE_PICKER);
                if now < prepare {
                    due.push(prepare);
                }
                due.push(began + Duration::from_secs_f32(intro::exit_at()));
            }
            Some(_) => {}
        }
        match (self.exit, self.began) {
            (Some(Exit::Timed), Some(began)) => {
                due.push(began + Duration::from_secs_f32(intro::exit_at() + self.exit_duration()));
            }
            (Some(Exit::Skipped(at)), _) => due.push(at + Duration::from_secs_f32(SKIP_FADE)),
            _ => {}
        }
        let next = due
            .into_iter()
            .map(|at| at.saturating_duration_since(now))
            .min()
            .unwrap_or(LONGEST_TICK);
        Some(next.clamp(SHORTEST_TICK, LONGEST_TICK))
    }

    fn exit_duration(&self) -> f32 {
        if self.browser.is_some() {
            LANDING
        } else {
            intro::EXIT
        }
    }

    pub fn exit(&self) -> Option<Exit> {
        self.exit
    }

    fn begin(&mut self, now: Instant) {
        if self.began.is_some() {
            return;
        }
        self.began = Some(now);
        let muted = self.host.intro_music_muted();
        ardia_telemetry::counts::add_for(self.consent.as_ref(), "intros_shown", 1);
        if muted {
            ardia_telemetry::counts::add_for(self.consent.as_ref(), "intros_music_muted", 1);
        }
        self.host
            .intro_music(crate::host::IntroMusicCommand::Play { muted });
    }

    pub fn skip(&mut self, now: Instant) {
        if self.exit.is_some() || self.finished.is_some() {
            return;
        }
        self.exit = Some(Exit::Skipped(now));
        ardia_telemetry::counts::count("intros_skipped");
        self.host
            .intro_music(crate::host::IntroMusicCommand::Stop { fade: 0.35 });
    }

    fn hand_off(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.handed_over, true) {
            return;
        }
        self.host.open_onboarding_picker();
        cx.notify();
    }

    fn presence(
        &mut self,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(f32, f32)> {
        let active = self.host.app_active();
        if self.was_active && !active {
            self.skip(now);
        }
        self.was_active |= active;
        for event in self.host.meadow_events() {
            if event == "ready" && self.exit.is_none() {
                self.ready_at.get_or_insert(now);
                self.begin(now);
            }
        }
        if self.began.is_none()
            && self.exit.is_none()
            && now.duration_since(self.created) >= READY_TIMEOUT
        {
            self.begin(self.created + READY_TIMEOUT);
        }
        let began = self.began.or(match self.exit {
            Some(Exit::Skipped(at)) => Some(at),
            _ => None,
        })?;
        let elapsed = now.duration_since(began).as_secs_f32();
        let skipped = matches!(self.exit, Some(Exit::Skipped(_)));
        let deadline = now.duration_since(self.created) >= COVER_DEADLINE;
        if !self.handed_over
            && (deadline || skipped || elapsed >= intro::exit_at() - PREPARE_PICKER)
        {
            if deadline {
                ardia_telemetry::counts::add_for(
                    self.consent.as_ref(),
                    "intros_deadline_handoffs",
                    1,
                );
            }
            if browser_frame(self.host.as_ref(), cx).is_some()
                || deadline
                || skipped
                || elapsed >= intro::exit_at() + CARD_AFTER_WINDOW.as_secs_f32()
            {
                self.hand_off(cx);
            }
        }
        if self.exit.is_none() && elapsed >= intro::exit_at() {
            self.browser = picker_frame(cx);
            self.exit = Some(Exit::Timed);
        }
        let appear = ease::out_cubic(elapsed / APPEAR_IN);
        let (progress, fade) = match self.exit {
            Some(Exit::Timed) => {
                let t = (elapsed - intro::exit_at()) / self.exit_duration();
                (t, ease::in_out_quad(t))
            }
            Some(Exit::Skipped(at)) => {
                let t = now.duration_since(at).as_secs_f32() / SKIP_FADE;
                (t, ease::out_cubic(t))
            }
            None => (0.0, 0.0),
        };
        if progress >= 1.0 && self.finished.is_none() {
            if !matches!(self.exit, Some(Exit::Skipped(_))) {
                ardia_telemetry::counts::add_for(self.consent.as_ref(), "intros_finished", 1);
            }
            self.finished = Some(now);
        }
        if self.finished.is_some() && self.handed_over {
            let was_active = window.is_window_active();
            self.host.close_meadow();
            window.remove_window();
            self.host.intro_closed(was_active);
            return None;
        }
        let ready = self.ready_at.map_or(0.0, |at| {
            let duration = if self.night { DUSK_REVEAL } else { HANDOFF };
            handoff_curve(now.duration_since(at).as_secs_f32() / duration)
        });
        let opacity = if skipped {
            1.0 - fade
        } else if self.browser.is_some() {
            landing_opacity(progress)
        } else {
            appear * (1.0 - fade)
        };
        self.host.set_meadow_alpha(f64::from(ready));
        Some((opacity, if skipped { 0. } else { progress }))
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            self.skip(cx.background_executor().now());
            cx.notify();
        }
    }
}

impl Render for IntroWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = cx.background_executor().now();
        let presence = self.presence(now, window, cx);
        if self.finished.is_some() && self.handed_over {
            return div().id("intro-window");
        }
        if self.handed_over {
            window.request_interactive_frame();
        } else {
            window.request_animation_frame();
        }
        let (opacity, progress) = presence.unwrap_or((1.0, 0.0));
        let size = window.viewport_size();
        let bounds = self
            .browser
            .map_or(gpui::Bounds::new(Default::default(), size), |browser| {
                landing_bounds(size, browser.bounds, progress)
            });
        let reveal = if self.browser.is_some() {
            frame_reveal(progress)
        } else {
            0.
        };
        let scale = self
            .browser
            .map_or(1., |b| 1. + (b.scale - 1.) * landing_progress(progress));
        let inset = gpui::px(CARD_INSET * scale * reveal);
        let title = gpui::px(STRIP_H * scale * reveal);
        let sx = (bounds.size.width - inset * 2.) / size.width.max(gpui::px(1.0));
        let sy = (bounds.size.height - title - inset) / size.height.max(gpui::px(1.0));
        let offset =
            bounds.center() - gpui::point(size.width * 0.5, (size.height - title + inset) * 0.5);
        let radius = gpui::px(
            (DEFAULT_WINDOW_CORNER_RADIUS - CARD_INSET) * scale * reveal / sx.min(sy).max(0.01),
        );
        if let Some(view) = &self.view {
            window.set_native_view_corner_radius(view, radius);
            window.set_native_view_hole_radius(view, radius);
        }
        let aspect = f32::from(size.width) / f32::from(size.height).max(1.0);
        let background = if self.night {
            crate::onboarding::parts::shade(1.)
        } else {
            crate::onboarding::parts::highlight(1.)
        };
        let poster = (!self.night && (progress <= 0.0 || self.ready_at.is_none())).then(|| {
            let index = nearest_poster(aspect);
            if progress > 0.0 && self.browser.is_some() {
                return img(poster_image(index))
                    .size_full()
                    .object_fit(gpui::ObjectFit::Cover)
                    .rounded(radius);
            }
            let p = &DAWN[index];
            let width = f32::from(size.width).max(f32::from(size.height) * p.aspect);
            let height = width / p.aspect;
            let top = (f32::from(size.height) - height) * p.horizon;
            img(poster_image(index))
                .absolute()
                .left(gpui::px((f32::from(size.width) - width) / 2.0))
                .top(gpui::px(top))
                .w(gpui::px(width))
                .h(gpui::px(height))
        });
        div()
            .id("intro-window")
            .debug_selector(|| "intro-window".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .opacity(opacity)
            .children(
                self.browser
                    .filter(|_| reveal > 0. && progress < LANDED)
                    .map(|browser| window_frame(browser, bounds, reveal, scale)),
            )
            .child(
                div()
                    .absolute()
                    .size_full()
                    .left(offset.x)
                    .top(offset.y)
                    .scale_xy(sx, sy)
                    .rounded(radius)
                    .bg(background)
                    .children(poster)
                    .children(
                        self.view
                            .clone()
                            .map(|view| div().absolute().inset_0().child(view)),
                    ),
            )
    }
}

pub fn intro_options(cx: &App) -> WindowOptions {
    let bounds = cx
        .primary_display()
        .map(|display| display.bounds())
        .unwrap_or_else(|| {
            gpui::Bounds::centered(None, gpui::size(gpui::px(1440.), gpui::px(900.)), cx)
        });
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Ardia".into()),
            appears_transparent: true,
            traffic_light_position: Some(gpui::point(gpui::px(-200.), gpui::px(-200.))),
        }),
        window_background: WindowBackgroundAppearance::Transparent,
        focus: true,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        app_id: Some(crate::window::WindowClass::Main.app_id()),
        ..WindowOptions::default()
    }
}

pub fn open(host: Arc<dyn UiHost>, cx: &mut App) -> anyhow::Result<AnyWindowHandle> {
    let handle = cx.open_window(intro_options(cx), move |window, cx| {
        crate::profiled::watch_window(ardia_profile::FrameSlot::Onboarding, window, cx);
        crate::window_health::watch_frames(window);
        crate::press_telemetry::dead_click::watch(
            window,
            Some(host.store()),
            crate::press_telemetry::dead_click::Surface::Onboarding,
        );
        cx.new(|cx| IntroWindowView::new(host, window, cx))
    })?;
    Ok(handle.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::UtilityWindowKind;

    #[test]
    fn the_picker_is_revealed_once_as_the_scene_settles() {
        assert_eq!(landing_progress(0.16), 0.);
        assert!(frame_reveal(0.2) > 0.9);
        assert_eq!(frame_reveal(0.3), 1.);
        assert_eq!(landing_opacity(LANDED), 1.);
        assert_eq!(landing_progress(LANDED), 1.);
        assert!(landing_progress(0.4) > 0.);
        assert!(landing_opacity(0.9) > 0.);
        assert_eq!(landing_opacity(1.), 0.);
        for tick in 1..=100 {
            let t = tick as f32 / 100.;
            assert!(landing_opacity(t) <= landing_opacity(t - 0.01));
        }
    }

    #[test]
    fn the_intro_lands_on_all_four_browser_edges_before_it_fades_out() {
        use gpui::{Bounds, point, px, size};
        let screen = size(px(1512.), px(982.));
        let target = Bounds::new(point(px(101.), px(56.)), size(px(1150.), px(820.)));
        let start = landing_bounds(screen, target, 0.);
        assert_eq!(start, Bounds::new(Default::default(), screen));
        let mut previous = start;
        for tick in 1..=100 {
            let frame = landing_bounds(screen, target, tick as f32 / 100.);
            assert!(frame.left() >= previous.left() && frame.top() >= previous.top());
            assert!(frame.right() <= previous.right() && frame.bottom() <= previous.bottom());
            previous = frame;
        }
        assert_eq!(landing_bounds(screen, target, 0.9), target);
        assert_eq!(previous, target);
    }

    #[gpui::test]
    fn onboarding_and_the_intro_share_the_live_browser_frame(cx: &mut gpui::TestAppContext) {
        let browser = crate::tests::support::Browser::open(cx);
        let host: Arc<dyn UiHost> = browser.host.clone();
        let expected = browser
            .handle
            .update(cx, |_, window, _| window.bounds())
            .unwrap();
        let target = cx.update(|cx| browser_frame(host.as_ref(), cx)).unwrap();
        assert_eq!(target.bounds, expected);
        let onboarding = cx
            .update(|cx| crate::open_onboarding_picker(host, true, cx))
            .unwrap()
            .downcast::<crate::onboarding::OnboardingWindowView>()
            .unwrap();
        let step = onboarding
            .update(cx, |view, _, _| {
                let first = view.overlay.frame(crate::sidebar::motion_clock::now());
                assert_eq!(first.card_rise, 0.);
                assert_eq!(first.card_scale, 1.);
                assert!(!first.moving);
                view.step()
            })
            .unwrap();
        assert_eq!(step, crate::onboarding::Step::Source);
        let actual = onboarding
            .update(cx, |_, window, _| window.bounds())
            .unwrap();
        assert_eq!(actual, expected);
        cx.run_until_parked();
        let target = cx
            .update(|cx| picker_frame(cx))
            .expect("the source page reports its frame");
        assert!(target.bounds.left() > actual.left());
        assert!(target.bounds.right() < actual.right());
        assert!(target.bounds.top() > actual.top());
        assert!(target.bounds.bottom() < actual.bottom());
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let settled = cx.update(|cx| picker_frame(cx)).unwrap();
        assert_eq!(target.bounds, settled.bounds);
        assert_eq!(target.scale, settled.scale);
    }

    #[gpui::test]
    fn the_intro_opens_in_the_onboarding_window_outside_the_picker_frame(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| crate::platform::set(crate::platform::Platform::Windows, cx));
        let browser = crate::tests::support::Browser::open(cx);
        let host: Arc<dyn UiHost> = browser.host.clone();
        let browser_bounds = browser
            .handle
            .update(cx, |_, window, _| window.bounds())
            .unwrap();
        let intro = cx
            .update(|cx| crate::open_intro_window(host.clone(), cx))
            .unwrap()
            .downcast::<crate::onboarding::OnboardingWindowView>()
            .unwrap();
        let (step, bounds) = intro
            .update(cx, |view, window, _| (view.step(), window.bounds()))
            .unwrap();
        assert_eq!(step, crate::onboarding::Step::Intro);
        assert_ne!(bounds, browser_bounds);
        cx.run_until_parked();
        assert!(cx.update(|cx| picker_frame(cx)).is_none());
        for handle in cx.update(|cx| cx.windows()) {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
        cx.run_until_parked();
        cx.update(|cx| cx.set_reduce_motion(true));
        let reduced = cx
            .update(|cx| crate::open_intro_window(host, cx))
            .unwrap()
            .downcast::<crate::onboarding::OnboardingWindowView>()
            .unwrap();
        assert_eq!(
            reduced.update(cx, |view, _, _| view.step()).unwrap(),
            crate::onboarding::Step::Source
        );
    }

    #[test]
    fn posters_follow_the_screen_shape() {
        assert_eq!(nearest_poster(16.0 / 9.0), 1);
        assert_eq!(nearest_poster(1512.0 / 982.0), 2);
        assert_eq!(nearest_poster(21.0 / 9.0), 0);
        assert_eq!(nearest_poster(4.0 / 3.0), 3);
    }

    fn handed_over(host: &crate::mock::MockUiHost) -> bool {
        host.calls().iter().any(|call| {
            matches!(
                call,
                crate::mock::HostCall::Utility(UtilityWindowKind::Onboarding)
            )
        })
    }

    fn opened(cx: &mut gpui::TestAppContext) -> Arc<crate::mock::MockUiHost> {
        let host = crate::mock::MockUiHost::fresh();
        let shared: Arc<dyn UiHost> = host.clone();
        cx.update(|cx| open(shared, cx)).expect("the intro opens");
        cx.run_until_parked();
        host
    }

    #[gpui::test]
    fn with_no_frames_the_intro_still_hands_off_when_the_old_app_did(
        cx: &mut gpui::TestAppContext,
    ) {
        let host = opened(cx);
        let due = READY_TIMEOUT + Duration::from_secs_f32(intro::exit_at()) + CARD_AFTER_WINDOW;
        let step = Duration::from_millis(50);
        let mut waited = Duration::ZERO;
        while waited + step <= due - Duration::from_millis(100) {
            cx.executor().advance_clock(step);
            cx.run_until_parked();
            waited += step;
        }
        assert!(!handed_over(&host), "it waits for the intro's own timing");
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        assert!(
            handed_over(&host),
            "it hands off to Welcome on time without a single frame"
        );
    }

    #[gpui::test]
    fn after_a_long_stall_the_intro_hands_off_at_its_deadline_at_once(
        cx: &mut gpui::TestAppContext,
    ) {
        let host = opened(cx);
        cx.executor()
            .advance_clock(COVER_DEADLINE + Duration::from_millis(500));
        cx.run_until_parked();
        assert!(
            handed_over(&host),
            "past its deadline it hands off on the first tick"
        );
    }

    #[gpui::test]
    fn the_intro_reports_it_closed_after_handing_off_so_onboarding_can_take_activation(
        cx: &mut gpui::TestAppContext,
    ) {
        let host = opened(cx);
        let intro = cx.update(|cx| cx.windows().first().copied()).unwrap();
        cx.update(|cx| intro.update(cx, |_, window, _| window.activate_window()))
            .unwrap();
        cx.executor()
            .advance_clock(COVER_DEADLINE + Duration::from_millis(500));
        cx.run_until_parked();
        for _ in 0..200 {
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
        }
        assert!(
            cx.update(|cx| !cx.windows().contains(&intro)),
            "the intro removes itself once it has handed off"
        );
        let calls = host.calls();
        let handoff = calls
            .iter()
            .position(|call| {
                matches!(
                    call,
                    crate::mock::HostCall::Utility(UtilityWindowKind::Onboarding)
                )
            })
            .expect("handed off");
        let closed: Vec<_> = calls
            .iter()
            .enumerate()
            .filter(|(_, call)| matches!(call, crate::mock::HostCall::IntroClosed { .. }))
            .collect();
        assert_eq!(closed.len(), 1, "the intro reports closing exactly once");
        assert!(closed[0].0 > handoff);
        assert_eq!(
            closed[0].1,
            &crate::mock::HostCall::IntroClosed { was_active: true }
        );
    }

    #[test]
    fn exit_curves_end_where_they_should() {
        assert!((handoff_curve(1.0) - 1.0).abs() < 1e-4);
    }
}
