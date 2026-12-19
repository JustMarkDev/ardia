use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::scale::px;
use crate::sidebar::motion_clock;
use gpui::{
    App, Bounds, DragMoveEvent, ElementId, Hsla, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, Pixels, RenderOnce, SharedString, Styled, Window, canvas, div, prelude::*,
    relative,
};
use smallvec::SmallVec;

use crate::look::Palette;
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::hover_fill::{Interaction, press_state, resolve_interaction, track_press};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::tokens::press_scale;
use crate::primitives::tokens::{
    Curve, DISABLED_OPACITY, THICK_HAIRLINE, Tween, capsule, duration, hover_fade, line_height,
    radius, space, spacing, swatch, type_size,
};

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleLook {
    Form,
    NativeForm,
    Panel,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwitchMetrics {
    pub width: f32,
    pub height: f32,
    pub knob: f32,
    pub inset: f32,
}

impl SwitchMetrics {
    pub fn travel(&self) -> f32 {
        self.width - self.knob - self.inset * 2.0
    }
}

impl ToggleLook {
    #[cfg(target_os = "macos")]
    pub(crate) fn glass_switch(self) -> gpui_macos::GlassSwitch {
        match self {
            Self::Form => gpui_macos::GlassSwitch::Small,
            Self::NativeForm | Self::Panel => gpui_macos::GlassSwitch::Mini,
        }
    }

    pub const fn metrics(self) -> SwitchMetrics {
        match self {
            ToggleLook::Form => SwitchMetrics {
                width: 32.,
                height: 18.,
                knob: 15.,
                inset: 1.5,
            },
            ToggleLook::NativeForm => SwitchMetrics {
                width: 26.,
                height: 15.,
                knob: 13.,
                inset: 1.,
            },
            ToggleLook::Panel => SwitchMetrics {
                width: 30.,
                height: 17.,
                knob: 14.,
                inset: 1.5,
            },
        }
    }

    pub const fn animates_external_changes(self) -> bool {
        matches!(self, ToggleLook::Panel)
    }

    fn colors(self, p: &Palette) -> (Hsla, Hsla, Option<Hsla>) {
        match self {
            ToggleLook::Panel => (p.toggle_off, p.accent, None),
            ToggleLook::Form | ToggleLook::NativeForm => {
                (p.switch_off, p.form_accent, Some(p.knob_border))
            }
        }
    }
}

pub const SWITCH_HIT_SLOP: f32 = 6.;
pub const USER_CHANGE_WINDOW: Duration = Duration::from_millis(2000);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToggleMotion {
    pub progress: Tween,
    pub target: bool,
    pressed_at: Option<Instant>,
    pending: Option<(bool, Instant)>,
}

impl ToggleMotion {
    pub fn new(on: bool) -> Self {
        ToggleMotion {
            progress: Tween::at(if on { 1.0 } else { 0.0 }),
            target: on,
            pressed_at: None,
            pending: None,
        }
    }

    fn slide(&mut self, on: bool, now: Instant) {
        self.target = on;
        self.progress.retarget(
            if on { 1.0 } else { 0.0 },
            duration::base(),
            Curve::Enter,
            now,
        );
    }

    fn jump(&mut self, on: bool) {
        self.target = on;
        self.progress.jump(if on { 1.0 } else { 0.0 });
    }

    pub fn sync(&mut self, value: bool, now: Instant, animate_external: bool) {
        if let Some((target, at)) = self.pending {
            if value != target && now.saturating_duration_since(at) < USER_CHANGE_WINDOW {
                return;
            }
            self.pending = None;
        }
        if self.target == value {
            return;
        }
        let user = self
            .pressed_at
            .is_some_and(|at| now.saturating_duration_since(at) < USER_CHANGE_WINDOW);
        if animate_external || user {
            self.slide(value, now);
        } else {
            self.jump(value);
        }
    }

    pub fn press(&mut self, now: Instant, asks_first: bool) -> bool {
        let next = !self.target;
        self.pressed_at = Some(now);
        if !asks_first {
            self.slide(next, now);
            self.pending = Some((next, now));
        }
        next
    }
}

#[derive(IntoElement)]
pub struct Toggle {
    id: ElementId,
    observed_control: Option<u16>,
    on: bool,
    disabled: bool,
    look: ToggleLook,
    asks_first: bool,
    label: Option<SharedString>,
    p: Palette,
    on_toggle: Option<ValueHandler<bool>>,
}

impl Toggle {
    pub fn new(id: impl Into<ElementId>, on: bool, p: &Palette) -> Self {
        Toggle {
            id: id.into(),
            observed_control: None,
            on,
            disabled: false,
            look: ToggleLook::Form,
            asks_first: false,
            label: None,
            p: *p,
            on_toggle: None,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn look(mut self, look: ToggleLook) -> Self {
        self.look = look;
        self
    }

    pub fn native(self, native: bool) -> Self {
        if native {
            self.look(ToggleLook::NativeForm)
        } else {
            self
        }
    }

    pub fn panel(self) -> Self {
        self.look(ToggleLook::Panel)
    }

    pub fn asks_first(mut self, asks_first: bool) -> Self {
        self.asks_first = asks_first;
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub(crate) fn observed_control(mut self, tag: Option<u16>) -> Self {
        self.observed_control = tag;
        self
    }

    pub fn on_toggle(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Toggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        #[cfg(target_os = "macos")]
        if self.p.glass
            && let Some(handler) = self.on_toggle.clone()
        {
            let spec = gpui_macos::SwitchState {
                id: self.id.clone(),
                backing: self.p.panel.into(),
                label: self.label.clone().map(crate::i18n::shared),
                on: self.on,
                enabled: !self.disabled,
                asks_first: self.asks_first,
                appearance: if self.p.dark {
                    gpui::BackdropAppearance::Dark
                } else {
                    gpui::BackdropAppearance::Light
                },
            };
            if let Some(native) = self.look.glass_switch().element(spec, handler, window, cx) {
                return native.into_any_element();
            }
        }
        let now = motion_clock::now();
        let on = self.on;
        let look = self.look;
        let m = look.metrics();
        let (off_color, on_color, knob_border) = look.colors(&self.p);
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| ToggleMotion::new(on));
        let (progress, running) = state.update(cx, |motion, _| {
            motion.sync(on, now, look.animates_external_changes());
            (motion.progress.value(now), motion.progress.running(now))
        });
        if running {
            window.request_animation_frame();
        }
        let asks_first = self.asks_first;
        let handler = self.on_toggle.filter(|_| !self.disabled);
        let focus = keyboard_focus(&self.id, handler.is_some(), window, cx);
        let focused = handler.is_some() && focus.is_focused(window);
        let corner = capsule(m.height);
        keyboard_only(div().id(self.id), &focus)
            .a11y_maybe(Role::Switch, self.label)
            .when_some(
                self.observed_control.filter(|_| !asks_first),
                |this, tag| this.observe_control_click(tag),
            )
            .aria_disabled(self.disabled)
            .a11y_toggled(on)
            .flex_none()
            .p(px(SWITCH_HIT_SLOP))
            .m(px(-SWITCH_HIT_SLOP))
            .when(self.disabled, |this| {
                this.opacity(DISABLED_OPACITY)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            })
            .when_some(handler, |this, handler| {
                this.on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    let next = state.update(cx, |motion, cx| {
                        let next = motion.press(motion_clock::now(), asks_first);
                        cx.notify();
                        next
                    });
                    handler(next, window, cx);
                })
            })
            .child(
                div()
                    .relative()
                    .child(
                        div()
                            .relative()
                            .w(px(m.width))
                            .h(px(m.height))
                            .rounded(px(corner))
                            .bg(off_color)
                            .overflow_hidden()
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .rounded(px(corner))
                                    .bg(on_color.opacity(progress)),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top(px(m.inset))
                                    .left(px(m.inset + m.travel() * progress))
                                    .size(px(m.knob))
                                    .rounded(px(capsule(m.knob)))
                                    .bg(self.p.knob)
                                    .when_some(knob_border, |this, border| {
                                        this.border(px(crate::primitives::tokens::HAIRLINE))
                                            .border_color(border)
                                    }),
                            ),
                    )
                    .when(focused, |this| {
                        this.child(focus_ring(self.p.form_accent, corner, false))
                    }),
            )
            .into_any_element()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliderDrag(pub u64);

pub fn slider_value(position: f32, left: f32, width: f32, steps: Option<u32>) -> f32 {
    if width <= 0.0 || !position.is_finite() {
        return 0.0;
    }
    let raw = ((position - left) / width).clamp(0.0, 1.0);
    match steps {
        Some(steps) if steps > 0 => (raw * steps as f32).round() / steps as f32,
        _ => raw,
    }
}

pub fn slider_nudged(value: f32, steps: Option<u32>, by: i32) -> f32 {
    let step = match steps {
        Some(steps) if steps > 0 => 1.0 / steps as f32,
        _ => 0.1,
    };
    snapped((value + step * by as f32).clamp(0.0, 1.0), steps)
}

fn snapped(value: f32, steps: Option<u32>) -> f32 {
    match steps {
        Some(steps) if steps > 0 => (value * steps as f32).round() / steps as f32,
        _ => value,
    }
}

pub fn slider_key(keystroke: &gpui::Keystroke, value: f32, steps: Option<u32>) -> Option<f32> {
    if keystroke.modifiers.modified() {
        return None;
    }
    match keystroke.key.as_str() {
        "left" | "down" => Some(slider_nudged(value, steps, -1)),
        "right" | "up" => Some(slider_nudged(value, steps, 1)),
        "home" => Some(0.0),
        "end" => Some(1.0),
        _ => None,
    }
}

pub const SLIDER_WIDTH: f32 = 160.;
pub const SLIDER_THUMB_ROOM: f32 = 7.;

pub fn slider_well(key: &'static str) -> gpui::Div {
    div()
        .debug_selector(move || format!("slider-well:{key}"))
        .flex_none()
        .w(px(SLIDER_WIDTH))
        .px(px(SLIDER_THUMB_ROOM))
}

#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    key: u64,
    value: f32,
    steps: Option<u32>,
    keyboard: Option<(SharedString, SharedString)>,
    contained: bool,
    p: Palette,
    on_change: Option<ValueHandler<f32>>,
}

pub const SLIDER_KNOB: f32 = 16.;
const SLIDER_HEIGHT: f32 = SLIDER_KNOB + 2.0 * space::XXS;

impl Slider {
    pub fn new(id: impl Into<SharedString>, value: f32, p: &Palette) -> Self {
        let name: SharedString = id.into();
        let key = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
        Slider {
            id: ElementId::Name(name),
            key,
            value: value.clamp(0.0, 1.0),
            steps: None,
            keyboard: None,
            contained: false,
            p: *p,
            on_change: None,
        }
    }

    pub fn contained(mut self) -> Self {
        self.contained = true;
        self
    }

    pub fn steps(mut self, steps: u32) -> Self {
        self.steps = Some(steps);
        self
    }

    pub fn keyboard(
        mut self,
        label: impl Into<SharedString>,
        value: impl Into<SharedString>,
    ) -> Self {
        self.keyboard = Some((label.into(), value.into()));
        self
    }

    pub fn on_change(mut self, handler: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let track = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let steps = self.steps;
        let key = self.key;
        let knob = SLIDER_KNOB;
        let contained = self.contained;
        let value = self.value;
        let recorded = Rc::clone(&track);
        let drag_track = Rc::clone(&track);
        let pressed = self.on_change.clone();
        let dragged = self.on_change.clone();
        let keyed = self.on_change.clone();
        let focus = self
            .keyboard
            .as_ref()
            .map(|_| keyboard_focus(&self.id, true, window, cx));
        let ring = focus.as_ref().is_some_and(|focus| focus.is_focused(window));
        let accent = self.p.form_accent;
        let keyboard = focus.is_some();
        div()
            .id(self.id)
            .when_some(self.keyboard, |this, (label, shown)| {
                let nudge = |by: i32| {
                    let handler = keyed.clone();
                    move |_: Option<&gpui::accesskit::ActionData>,
                          window: &mut Window,
                          cx: &mut App| {
                        if let Some(handler) = &handler {
                            handler(slider_nudged(value, steps, by), window, cx);
                        }
                    }
                };
                this.a11y(Role::Slider, label)
                    .aria_value(shown)
                    .aria_numeric_value(f64::from(value))
                    .aria_min_numeric_value(0.0)
                    .aria_max_numeric_value(1.0)
                    .on_a11y_action(gpui::accesskit::Action::Increment, nudge(1))
                    .on_a11y_action(gpui::accesskit::Action::Decrement, nudge(-1))
            })
            .when_some(focus, |this, focus| {
                let handler = keyed.clone();
                this.track_focus(&focus).on_key_down(
                    move |event: &gpui::KeyDownEvent, window, cx| {
                        let Some(next) = slider_key(&event.keystroke, value, steps) else {
                            return;
                        };
                        cx.stop_propagation();
                        if let Some(handler) = &handler {
                            handler(next, window, cx);
                        }
                    },
                )
            })
            .relative()
            .h(px(SLIDER_HEIGHT))
            .w_full()
            .flex()
            .items_center()
            .cursor_pointer()
            .when(contained, |this| this.px(px(knob / 2.)))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(
                        canvas(move |bounds, _, _| recorded.set(bounds), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .child(
                        div()
                            .h(px(4.))
                            .w_full()
                            .rounded_full()
                            .bg(self.p.switch_off),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .h(px(4.))
                            .w(relative(self.value))
                            .rounded_full()
                            .bg(self.p.form_accent),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(relative(self.value))
                            .ml(px(-knob / 2.))
                            .size(px(knob))
                            .rounded_full()
                            .bg(self.p.knob)
                            .border(px(0.5))
                            .border_color(self.p.knob_border)
                            .shadow(vec![shadow(self.p.shadow.opacity(0.6), 1., 2.5)]),
                    ),
            )
            .when(ring, |this| {
                this.child(focus_ring(accent, radius::capsule(SLIDER_HEIGHT), false))
            })
            .on_mouse_down(
                MouseButton::Left,
                move |event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if keyboard {
                        window.prevent_default();
                    }
                    let bounds = track.get();
                    if let Some(handler) = &pressed {
                        let value = slider_value(
                            f32::from(event.position.x),
                            f32::from(bounds.left()),
                            f32::from(bounds.size.width),
                            steps,
                        );
                        handler(value, window, cx);
                    }
                },
            )
            .on_drag(SliderDrag(key), |_, _, _, cx| cx.new(|_| EmptyDrag))
            .on_drag_move(move |event: &DragMoveEvent<SliderDrag>, window, cx| {
                if event.drag(cx).0 != key {
                    return;
                }
                if let Some(handler) = &dragged {
                    let bounds = drag_track.get();
                    let value = slider_value(
                        f32::from(event.event.position.x),
                        f32::from(bounds.left()),
                        f32::from(bounds.size.width),
                        steps,
                    );
                    handler(value, window, cx);
                }
            })
    }
}

mod segmented;
mod select;
pub use segmented::{SegmentFace, Segmented, SegmentedSize, segmented_metrics};
pub use select::Select;

pub const CHECK_BOX: f32 = 14.;
pub const CHECK_GLYPH: f32 = 9.;

pub fn check_label_inset() -> f32 {
    CHECK_BOX + spacing(space::M)
}

#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    checked: bool,
    mixed: bool,
    disabled: bool,
    label: SharedString,
    verbatim: bool,
    p: Palette,
    on_toggle: Option<ValueHandler<bool>>,
}

impl Checkbox {
    pub fn new(
        id: impl Into<ElementId>,
        checked: bool,
        label: impl Into<SharedString>,
        p: &Palette,
    ) -> Self {
        Checkbox {
            id: id.into(),
            checked,
            mixed: false,
            disabled: false,
            label: crate::i18n::shared(label.into()),
            verbatim: false,
            p: *p,
            on_toggle: None,
        }
    }

    pub fn raw(
        id: impl Into<ElementId>,
        checked: bool,
        label: impl Into<SharedString>,
        p: &Palette,
    ) -> Self {
        Checkbox {
            id: id.into(),
            checked,
            mixed: false,
            disabled: false,
            label: label.into(),
            verbatim: true,
            p: *p,
            on_toggle: None,
        }
    }

    pub fn with_detail(self, detail: impl IntoElement) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(space::XXS))
            .child(self)
            .child(div().ml(px(check_label_inset())).child(detail))
    }

    pub fn mixed(mut self, mixed: bool) -> Self {
        self.mixed = mixed;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_toggle(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

pub fn check_glyph(checked: bool, mixed: bool) -> Option<Mark> {
    match (checked, mixed) {
        (true, _) => Some(Mark::Check),
        (false, true) => Some(Mark::Dash),
        (false, false) => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Check,
    Dash,
}

pub const MARK_STROKE_PER_POINT: f32 = 1.6 / CHECK_GLYPH;

pub fn mark_points(mark: Mark, glyph: f32) -> SmallVec<[(f32, f32); 3]> {
    let unit = glyph / CHECK_GLYPH;
    let points: &[(f32, f32)] = match mark {
        Mark::Check => &[(-4.4, 0.2), (-1.4, 3.3), (3.1, -3.6)],
        Mark::Dash => &[(-3.5, 0.0), (3.5, 0.0)],
    };
    points.iter().map(|(x, y)| (x * unit, y * unit)).collect()
}

pub fn mark(mark: Mark, glyph: f32, side: f32, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let center = bounds.center();
            let options = gpui::StrokeOptions {
                line_width: glyph * MARK_STROKE_PER_POINT * crate::scale::current(),
                line_cap: gpui::LineCap::Round,
                line_join: gpui::LineJoin::Round,
                ..Default::default()
            };
            let mut builder =
                gpui::PathBuilder::stroke(px(0.)).with_style(gpui::PathStyle::Stroke(options));
            for (index, (x, y)) in mark_points(mark, glyph).into_iter().enumerate() {
                let at = gpui::point(center.x + px(x), center.y + px(y));
                if index == 0 {
                    builder.move_to(at);
                } else {
                    builder.line_to(at);
                }
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        },
    )
    .flex_none()
    .size(px(side))
}

impl RenderOnce for Checkbox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = self.p;
        let checked = self.checked;
        let on = checked || self.mixed;
        let interactive = self.on_toggle.is_some() && !self.disabled;
        let focus = keyboard_focus(&self.id, interactive, window, cx);
        let ring = interactive && focus.is_focused(window);
        let (row, pressed) = pressing(
            div().id(self.id.clone()),
            press_key(&self.id, "check"),
            interactive.then_some(press_scale::ICON),
            window,
            cx,
        );
        let row = keyboard_only(row, &focus);
        let corner = badge_corner(CHECK_BOX);
        let face = div()
            .flex_none()
            .size(px(CHECK_BOX))
            .rounded(px(corner))
            .flex()
            .items_center()
            .justify_center()
            .when(on, |this| this.bg(p.form_accent))
            .when(!on, |this| {
                this.bg(p.control)
                    .border(px(THICK_HAIRLINE))
                    .border_color(p.control_border)
            })
            .when_some(check_glyph(checked, self.mixed), |this, glyph| {
                this.child(mark(glyph, CHECK_GLYPH, CHECK_BOX, p.on_accent))
            });
        let label = self.label;
        let face = press_scaled(
            div().flex_none().relative().child(face).when(ring, |this| {
                this.child(focus_ring(p.form_accent, corner, false))
            }),
            pressed.scale,
        );
        row.when(!label.is_empty(), |row| {
            let row = if self.verbatim {
                row.a11y_raw(Role::CheckBox, label.clone())
            } else {
                row.a11y(Role::CheckBox, label.clone())
            };
            row.aria_disabled(self.disabled)
        })
        .aria_toggled(match (self.mixed, checked) {
            (true, _) => crate::primitives::a11y::Toggled::Mixed,
            (false, on) => crate::primitives::a11y::toggled(on),
        })
        .flex()
        .when(label.is_empty(), |row| row.items_center())
        .when(!label.is_empty(), |row| {
            row.items_start().line_height(px(line_height::body()))
        })
        .gap(px(spacing(space::M)))
        .text_size(px(type_size::body()))
        .text_color(p.text)
        .when(self.disabled, |this| {
            this.opacity(DISABLED_OPACITY)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        })
        .when_some(self.on_toggle.filter(|_| interactive), |this, handler| {
            this.on_click(move |_, window, cx| {
                cx.stop_propagation();
                handler(!checked, window, cx)
            })
        })
        .child(face.when(!label.is_empty(), |face| {
            face.mt(px((line_height::body() - CHECK_BOX).max(0.) / 2.))
        }))
        .when(!label.is_empty(), |this| this.child(label))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadioLook {
    Form,
    Compact,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RadioInk {
    pub fill: Hsla,
    pub border: Hsla,
    pub on: Hsla,
    pub dot: Hsla,
}

pub fn radio_ink(look: RadioLook, p: &Palette) -> RadioInk {
    RadioInk {
        fill: p.control,
        border: match look {
            RadioLook::Form => p.control_border,
            RadioLook::Compact => p.field_border,
        },
        on: p.form_accent,
        dot: p.on_accent,
    }
}

pub fn radio(on: bool, look: RadioLook, p: &Palette) -> gpui::Div {
    inked_radio(on, look, radio_ink(look, p))
}

pub(super) fn inked_radio(on: bool, look: RadioLook, ink: RadioInk) -> gpui::Div {
    let side = match look {
        RadioLook::Form => 16.,
        RadioLook::Compact => 14.,
    };
    div()
        .flex_none()
        .size(px(side))
        .rounded(px(capsule(side)))
        .flex()
        .items_center()
        .justify_center()
        .when(on, |this| {
            this.bg(ink.on)
                .child(div().size(px(6.)).rounded_full().bg(ink.dot))
        })
        .when(!on, |this| {
            this.bg(ink.fill)
                .border(px(THICK_HAIRLINE))
                .border_color(ink.border)
        })
}

pub fn profile_swatch(
    id: impl Into<SharedString>,
    color: ardia_theme::ProfileColor,
    selected: bool,
) -> gpui::Stateful<gpui::Div> {
    let spec = color.spec();
    color_swatch(
        id,
        spec.name,
        crate::primitives::theme_bridge::hsla(spec.swatch),
        selected,
    )
}

pub fn color_swatch(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    fill: Hsla,
    selected: bool,
) -> gpui::Stateful<gpui::Div> {
    sized_swatch(id.into(), label.into(), fill, selected, swatch::SIZE)
}

pub fn large_profile_swatch(
    id: impl Into<SharedString>,
    color: ardia_theme::ProfileColor,
    selected: bool,
) -> gpui::Stateful<gpui::Div> {
    let spec = color.spec();
    sized_swatch(
        id.into(),
        spec.name.into(),
        crate::primitives::theme_bridge::hsla(spec.swatch),
        selected,
        32.,
    )
}

fn sized_swatch(
    id: SharedString,
    label: SharedString,
    fill: Hsla,
    selected: bool,
    size: f32,
) -> gpui::Stateful<gpui::Div> {
    let disc = size - 2. * (swatch::INSET + swatch::RING);
    super::PushButton::swatch(id.clone(), label, fill, selected, size).child(
        div()
            .size(px(if selected {
                disc - 2. * swatch::INSET
            } else {
                disc
            }))
            .rounded_full()
            .bg(fill)
            .when(!selected, |dot| {
                dot.group_hover(id, |hover| hover.size(px(disc + swatch::INSET)))
            }),
    )
}

pub mod pop_up_metrics {
    pub const HEIGHT: f32 = super::PUSH_HEIGHT;
    pub const MIN_WIDTH: f32 = 120.;
    pub const INDICATOR: f32 = 16.;
    pub const INDICATOR_GLYPH: f32 = 10.;
    pub const PLAIN_MAX_WIDTH: f32 = 260.;
    pub const PLAIN_GLYPH: f32 = 9.;
    pub const PLAIN_GLYPH_BOX: (f32, f32) = (10., 14.);
}

#[derive(IntoElement)]
pub struct PopUp {
    popup_bounds: Option<Rc<Cell<Bounds<Pixels>>>>,
    id: ElementId,
    title: SharedString,
    min_width: f32,
    disabled: bool,
    native: bool,
    label: Option<SharedString>,
    widest_of: Vec<SharedString>,
    p: Palette,
    on_click: Option<ClickHandler>,
}

impl PopUp {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>, p: &Palette) -> Self {
        Self::raw(id, crate::i18n::shared(title.into()), p)
    }

    pub fn raw(id: impl Into<ElementId>, title: impl Into<SharedString>, p: &Palette) -> Self {
        PopUp {
            popup_bounds: None,
            id: id.into(),
            title: title.into(),
            min_width: pop_up_metrics::MIN_WIDTH,
            disabled: false,
            native: false,
            label: None,
            widest_of: Vec::new(),
            p: *p,
            on_click: None,
        }
    }

    pub fn widest_of(mut self, choices: Vec<SharedString>) -> Self {
        self.widest_of = choices;
        self
    }

    pub fn min_width(mut self, min_width: f32) -> Self {
        self.min_width = min_width;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn native(mut self, native: bool) -> Self {
        self.native = native;
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn on_popup(
        mut self,
        handler: impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        let bounds = Rc::new(Cell::default());
        self.popup_bounds = Some(bounds.clone());
        self.on_click(move |_, window, cx| handler(bounds.get(), window, cx))
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for PopUp {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use pop_up_metrics as m;
        let p = self.p;
        let enabled = !self.disabled;
        if !self.native {
            return self.desktop(window, cx).into_any_element();
        }
        let focus = keyboard_focus(&self.id, enabled && self.on_click.is_some(), window, cx);
        let ring = enabled && self.on_click.is_some() && focus.is_focused(window);
        let base = keyboard_only(div().id(self.id), &focus)
            .relative()
            .a11y_maybe(Role::Button, self.label)
            .aria_disabled(self.disabled)
            .aria_value(self.title.clone())
            .h(px(m::HEIGHT))
            .rounded(px(radius::control()))
            .flex()
            .flex_row()
            .items_center()
            .text_size(px(type_size::body()))
            .text_color(p.text)
            .when(self.disabled, |this| {
                this.opacity(DISABLED_OPACITY)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            })
            .when(enabled, |this| {
                this.hover(move |style| style.bg(p.prompt_fill_hover))
                    .active(move |style| style.bg(p.prompt_fill_pressed))
            })
            .when_some(self.popup_bounds, |this, bounds| {
                this.child(
                    canvas(move |area, _, _| bounds.set(area), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
            })
            .when_some(self.on_click.filter(|_| enabled), |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            });
        let fitted = plain_width_of_widest(&self.widest_of, window);
        base.max_w(px(m::PLAIN_MAX_WIDTH))
            .when_some(fitted, |this, width| this.min_w(px(width)))
            .pl(px(spacing(space::S)))
            .pr(px(spacing(space::XXS)))
            .justify_end()
            .gap(px(spacing(space::XS)))
            .child(div().flex_shrink(1.).min_w_0().truncate().child(self.title))
            .child(
                div()
                    .flex_none()
                    .w(px(m::PLAIN_GLYPH_BOX.0))
                    .h(px(m::PLAIN_GLYPH_BOX.1))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(Icon::ChevronUpDown, m::PLAIN_GLYPH, p.text_secondary)),
            )
            .when(ring, |this| {
                this.child(focus_ring(p.form_accent, radius::control(), false))
            })
            .into_any_element()
    }
}

fn plain_width_of_widest(choices: &[SharedString], window: &mut Window) -> Option<f32> {
    super::popup_width::plain_width_of_widest(choices, window)
}

impl PopUp {
    fn desktop(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use pop_up_metrics as m;
        let p = self.p;
        let enabled = !self.disabled;
        let key = press_key(&self.id, "pop-up");
        let focus = keyboard_focus(&self.id, enabled && self.on_click.is_some(), window, cx);
        let ring = enabled && self.on_click.is_some() && focus.is_focused(window);
        let (element, shown) = pressing(
            div()
                .id(self.id)
                .a11y_maybe(Role::Button, self.label)
                .aria_disabled(!enabled)
                .aria_value(self.title.clone()),
            key,
            enabled.then_some(press_scale::CONTROL),
            window,
            cx,
        );
        let fill = match (enabled && shown.pressed, enabled && shown.hovered) {
            (true, _) => p.prompt_fill_pressed,
            (false, true) => p.prompt_fill_hover,
            _ => p.prompt_fill,
        };
        let body = div()
            .h(px(m::HEIGHT))
            .min_w(px(self.min_width))
            .rounded(px(radius::control()))
            .flex()
            .flex_row()
            .items_center()
            .pl(px(space::ML))
            .pr(px(space::M))
            .gap(px(space::S))
            .bg(fill)
            .text_size(px(type_size::body()))
            .text_color(p.text)
            .child(div().flex_1().min_w_0().truncate().child(self.title))
            .child(
                div()
                    .flex_none()
                    .size(px(m::INDICATOR))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(
                        Icon::ChevronUpDown,
                        m::INDICATOR_GLYPH,
                        p.text_secondary,
                    )),
            );
        keyboard_only(element, &focus)
            .flex_none()
            .relative()
            .when(self.disabled, |this| {
                this.opacity(DISABLED_OPACITY)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            })
            .when_some(self.popup_bounds, |this, bounds| {
                this.child(
                    canvas(move |area, _, _| bounds.set(area), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
            })
            .when_some(self.on_click.filter(|_| enabled), |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .child(press_scaled(body, shown.scale))
            .when(ring, |this| {
                this.child(focus_ring(p.form_accent, radius::control(), false))
            })
    }
}

fn press_key(id: &ElementId, part: impl Into<SharedString>) -> ElementId {
    ElementId::NamedChild(std::sync::Arc::new(id.clone()), part.into())
}

fn pressing(
    element: gpui::Stateful<gpui::Div>,
    key: ElementId,
    scale: Option<f32>,
    window: &mut Window,
    cx: &mut App,
) -> (gpui::Stateful<gpui::Div>, Interaction) {
    let state = press_state(&key, window, cx);
    let shown = resolve_interaction(&state, scale, |_, _| false, true, window, cx);
    (track_press(element, &state), shown)
}

mod fields;
pub use fields::*;

pub fn hover_fill_tween(tween: &mut Tween, shown: bool, instant: bool, now: Instant) {
    let target = if shown { 1.0 } else { 0.0 };
    if instant {
        tween.jump(target);
    } else {
        tween.retarget(
            target,
            if shown {
                hover_fade::show()
            } else {
                hover_fade::hide()
            },
            Curve::Fade,
            now,
        );
    }
}

#[cfg(test)]
mod form_tests {
    use super::*;

    #[test]
    fn switch_metrics_match_the_old_looks() {
        assert_eq!(ToggleLook::Form.metrics().travel(), 14.);
        assert_eq!(ToggleLook::NativeForm.metrics().travel(), 11.);
        assert_eq!(ToggleLook::Panel.metrics().travel(), 13.);
        assert_eq!(ToggleLook::Form.metrics().width, 32.);
        assert_eq!(ToggleLook::Form.metrics().height, 18.);
        assert!(ToggleLook::Panel.animates_external_changes());
        assert!(!ToggleLook::Form.animates_external_changes());
    }

    #[test]
    fn a_pressed_switch_slides_at_once_and_holds_until_the_value_lands() {
        let start = Instant::now();
        let mut motion = ToggleMotion::new(false);
        assert!(motion.press(start, false));
        assert!(motion.progress.running(start + Duration::from_millis(10)));
        motion.sync(false, start + Duration::from_millis(20), false);
        assert!(motion.target);
        motion.sync(true, start + Duration::from_millis(30), false);
        assert_eq!(
            motion.progress.value(start + Duration::from_millis(200)),
            1.0
        );
    }

    #[test]
    fn form_switches_jump_on_outside_changes_and_panel_switches_slide() {
        let start = Instant::now();
        let mut form = ToggleMotion::new(false);
        form.sync(true, start, false);
        assert!(!form.progress.running(start));
        assert_eq!(form.progress.value(start), 1.0);
        let mut panel = ToggleMotion::new(false);
        panel.sync(true, start, true);
        assert!(panel.progress.running(start + Duration::from_millis(10)));
    }

    #[test]
    fn an_asking_switch_waits_for_the_answer() {
        let start = Instant::now();
        let mut motion = ToggleMotion::new(false);
        assert!(motion.press(start, true));
        assert!(!motion.target);
        motion.sync(true, start + Duration::from_millis(500), false);
        assert!(motion.progress.running(start + Duration::from_millis(510)));
    }

    #[test]
    fn a_refused_press_slides_back_after_the_window() {
        let start = Instant::now();
        let mut motion = ToggleMotion::new(false);
        motion.press(start, false);
        motion.sync(false, start + USER_CHANGE_WINDOW, false);
        assert!(!motion.target);
    }

    #[test]
    fn segment_and_check_geometry_match_the_control_tokens() {
        assert_eq!(
            segmented_metrics::segment_radius(),
            ardia_theme::tokens::concentric(radius::control(), space::XXS)
        );
        assert_eq!(check_glyph(true, true), Some(Mark::Check));
        assert_eq!(check_glyph(false, true), Some(Mark::Dash));
        assert_eq!(mark_points(Mark::Dash, 18.)[1], (7., 0.));
        assert_eq!(check_glyph(false, false), None);
    }

    #[test]
    fn hover_fills_fade_in_fast_and_out_slow() {
        let start = Instant::now();
        let mut tween = Tween::at(0.0);
        hover_fill_tween(&mut tween, true, false, start);
        assert_eq!(tween.duration, hover_fade::SHOW);
        hover_fill_tween(&mut tween, false, false, start + Duration::from_millis(60));
        assert_eq!(tween.duration, hover_fade::HIDE);
        hover_fill_tween(&mut tween, true, true, start);
        assert!(!tween.running(start));
    }
}
