use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use crate::scale::px;
use ardia_theme::tokens::{
    DISABLED_OPACITY, IconButtonSize, TypeSize, bar_button, capsule, hairline, icon_button,
    pill_height, push_button, radius, space,
};
use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, Hsla, IntoElement, MouseButton,
    ParentElement, RenderOnce, SharedString, Stateful, Styled, TimedTransformation, Transformation,
    Window, canvas, div, point, prelude::*, svg,
};

use crate::icon_picker::symbols::SymbolWeight;
use crate::look::{Look, Palette};
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::glass_states::GLASS_CONTROL_GROUP;
use crate::primitives::hover_fill::{Interaction, press_state, resolve_interaction, track_press};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::tokens::press_scale::{
    CONTROL as CONTROL_PRESS_SCALE, ICON as ICON_PRESS_SCALE,
};

use super::*;

pub const BORDER_WIDTH: f32 = hairline::PANEL * 2.0;
pub const ROW_GLYPH: f32 = 13.0;
pub const PUSH_HEIGHT: f32 = push_button::HEIGHT;
pub const PUSH_GLYPH: f32 = 11.0;
pub const PUSH_GLYPH_BOX: f32 = 13.0;
pub const STEPPER_WIDTH: f32 = 24.0;
pub const STEPPER_HEIGHT: f32 = 20.0;
pub const STEPPER_GLYPH: f32 = 10.0;
pub const STEPPER_GLYPH_BOX: f32 = 12.0;
pub const CHIP_DIM: f32 = 0.85;
pub const PANEL_CLOSE_BOX: f32 = 22.0;
pub const PANEL_CLOSE_GLYPH: f32 = PUSH_GLYPH;
pub const PANEL_CLOSE_GLYPH_BOX: f32 = 14.0;
pub const TOOLBAR_CHIP_PADDING: f32 = space::M;
pub const TOOLBAR_CHIP_GAP: f32 = space::S;
pub const TOOLBAR_DROP_RING: f32 = 1.5;

fn fill_layer(color: Hsla, corner: f32) -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .rounded(px(corner))
        .bg(color)
}

fn hover_fill(shown: Interaction, color: Hsla, corner: f32) -> Option<Div> {
    (shown.fill > 0.0).then(|| fill_layer(color.opacity(shown.fill), corner))
}

fn hover_swap(shown: Interaction, rest: Hsla, color: Hsla, corner: f32) -> Vec<Div> {
    [
        (shown.fill < 1.0).then(|| fill_layer(rest.opacity(1.0 - shown.fill), corner)),
        hover_fill(shown, color, corner),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn scaled_glyph(
    glyph: Icon,
    side: f32,
    frame: f32,
    color: Hsla,
    scale: f32,
    weight: SymbolWeight,
) -> Div {
    div()
        .flex_none()
        .size(px(frame))
        .flex()
        .items_center()
        .justify_center()
        .map(|this| press_scaled(this, scale))
        .child(icon(glyph, side, color).weight(weight))
}

pub fn press_scaled<E: Styled>(element: E, scale: f32) -> E {
    if scale == 1.0 {
        element
    } else {
        element.scale(scale)
    }
}

struct Pressable {
    element: Stateful<Div>,
    shown: Interaction,
    focused: bool,
}

fn interactive(
    id: ElementId,
    press_scale: Option<f32>,
    activatable: bool,
    window: &mut Window,
    cx: &mut App,
    shown: impl FnOnce(bool, bool) -> bool,
    instant: bool,
) -> Pressable {
    let focus = keyboard_focus(&id, activatable, window, cx);
    let focused = activatable && focus.is_focused(window);
    let state = press_state(&id, window, cx);
    let shown = resolve_interaction(&state, press_scale, shown, instant, window, cx);
    let element = keyboard_only(track_press(div().id(id), &state), &focus)
        .child(crate::primitives::hover_fill::bounds_probe(&state));
    Pressable {
        element,
        shown,
        focused,
    }
}

fn block_disabled_mouse(element: Stateful<Div>, enabled: bool) -> Stateful<Div> {
    element.when(!enabled, |this| {
        this.on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
    })
}

fn clicks(
    element: Stateful<Div>,
    handler: Option<ClickHandler>,
    label: Option<SharedString>,
) -> Stateful<Div> {
    element
        .a11y_maybe(Role::Button, label)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .when_some(handler, |this, handler| {
            this.on_click(move |event, window, cx| {
                cx.stop_propagation();
                handler(event, window, cx);
            })
        })
}

#[derive(Clone, Copy, Default)]
struct ButtonActivity {
    disabled: bool,
    loading: bool,
}

impl ButtonActivity {
    fn enabled(self) -> bool {
        !self.disabled && !self.loading
    }

    fn accessibility(self, button: Stateful<Div>) -> Stateful<Div> {
        button
            .aria_disabled(!self.enabled())
            .when(self.loading, |this| {
                this.aria_busy(true)
                    .aria_description(crate::i18n::t("Loading"))
            })
    }
}

#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    observed_control: u16,
    icon: Icon,
    glyph: f32,
    square: f32,
    radius: f32,
    color: Hsla,
    custom_color: bool,
    hover: Hsla,
    pressed: Hsla,
    rest: Option<Hsla>,
    toggled: Option<Hsla>,
    activity: ButtonActivity,
    disabled_color: Option<Hsla>,
    icon_disabled: Hsla,
    tip: Option<(SharedString, Palette)>,
    label: Option<SharedString>,
    on_click: Option<ClickHandler>,
    on_context_menu: Option<ClickHandler>,
    symbol: Option<(Arc<dyn crate::host::UiHost>, SharedString)>,
    symbol_name: Option<SharedString>,
    weight: SymbolWeight,
    centres_ink: bool,
    selector: Option<SharedString>,
    keyboard: Option<(gpui::FocusHandle, Hsla)>,
    press_scale: Option<f32>,
    bar_border: Option<Hsla>,
    ring: Hsla,
}

const PLAY_SYMBOL_OPTICAL_X: f32 = 1.0;

impl IconButton {
    pub(crate) fn navigation_surface(
        id: impl Into<ElementId>,
        label: SharedString,
        (side, corner): (f32, f32),
        fills: Option<(Hsla, Hsla)>,
        accent: Hsla,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        let corner = corner.min(capsule(side));
        let enabled = fills.is_some();
        let Pressable {
            element,
            shown,
            focused,
        } = interactive(
            id.into(),
            None,
            enabled,
            window,
            cx,
            |hovered, pressed| enabled && (hovered || pressed),
            true,
        );
        element
            .a11y_button(label)
            .aria_disabled(!enabled)
            .flex_none()
            .relative()
            .size(px(side))
            .rounded(px(corner))
            .flex()
            .items_center()
            .justify_center()
            .when_some(fills, |this, (hover, pressed)| {
                this.children(hover_fill(
                    shown,
                    if shown.pressed { pressed } else { hover },
                    corner,
                ))
            })
            .when(focused, |this| {
                this.child(focus_ring(accent, corner, false))
            })
    }

    pub fn toolbar_surface(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        side: f32,
        corner: f32,
        open: bool,
        p: &Palette,
    ) -> Stateful<Div> {
        Self::toolbar_surface_on(
            div(),
            id,
            label,
            side,
            corner,
            open,
            (p.toolbar_hover, p.toolbar_pressed),
        )
    }

    pub(crate) fn toolbar_surface_on(
        base: Div,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        side: f32,
        corner: f32,
        open: bool,
        (hover, pressed): (Hsla, Hsla),
    ) -> Stateful<Div> {
        let corner = corner.min(capsule(side));
        base.id(id)
            .a11y_button(label)
            .flex_none()
            .relative()
            .size(px(side))
            .rounded(px(corner))
            .flex()
            .items_center()
            .justify_center()
            .when(open, |this| this.bg(pressed))
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(pressed))
    }

    pub(crate) fn toolbar_chip_on(
        base: Div,
        id: impl Into<ElementId>,
        height: f32,
        titled: bool,
        open: bool,
        fills: (Hsla, Hsla),
    ) -> Stateful<Div> {
        Self::toolbar_surface_on(base, id, "", height, radius::toolbar(), open, fills)
            .w_auto()
            .min_w(px(height))
            .gap(px(TOOLBAR_CHIP_GAP))
            .when(titled, |this| this.px(px(TOOLBAR_CHIP_PADDING)))
    }

    pub(crate) fn toolbar_chip_drop_target(
        chip: Stateful<Div>,
        dropping: bool,
        (fill, ring): (Hsla, Hsla),
    ) -> Stateful<Div> {
        chip.when(dropping, |this| {
            this.bg(fill)
                .border(px(TOOLBAR_DROP_RING))
                .border_color(ring)
        })
    }

    pub fn new(id: impl Into<ElementId>, icon: Icon, p: &Palette) -> Self {
        IconButton {
            id: id.into(),
            observed_control: crate::press_telemetry::dead_click::ICON_BUTTON,
            icon,
            glyph: ROW_GLYPH,
            square: icon_button::TOOLBAR.box_size,
            radius: radius::toolbar().min(capsule(icon_button::TOOLBAR.box_size)),
            color: p.icon,
            custom_color: false,
            hover: p.toolbar_hover,
            pressed: p.toolbar_pressed,
            rest: None,
            toggled: None,
            activity: ButtonActivity::default(),
            disabled_color: None,
            icon_disabled: p.icon_disabled,
            tip: None,
            label: None,
            on_click: None,
            on_context_menu: None,
            symbol: None,
            symbol_name: None,
            weight: SymbolWeight::Regular,
            centres_ink: false,
            selector: None,
            keyboard: None,
            press_scale: None,
            bar_border: None,
            ring: p.form_accent,
        }
    }

    pub fn bar(mut self, look: &Look) -> Self {
        self.square = pill_height::BAR;
        self.radius = capsule(pill_height::BAR);
        self.glyph = bar_button::ICON_GLYPH;
        self.color = look.p.chip_text;
        self.custom_color = true;
        self.bar_border = Some(look.p.chip_border);
        self.hover = look.p.row_hover;
        self.pressed = look.p.toolbar_pressed;
        self
    }

    pub fn selector(mut self, name: impl Into<SharedString>) -> Self {
        self.selector = Some(name.into());
        self
    }

    pub fn keyboard(mut self, focus: gpui::FocusHandle, p: &Palette) -> Self {
        self.keyboard = Some((focus, p.form_accent));
        self
    }

    pub fn shrinks_on_press(mut self) -> Self {
        self.press_scale = Some(ICON_PRESS_SCALE);
        self
    }

    pub fn symbol(
        mut self,
        host: Arc<dyn crate::host::UiHost>,
        name: impl Into<SharedString>,
    ) -> Self {
        self.symbol = Some((host, name.into()));
        self
    }

    pub fn symbol_name(mut self, name: impl Into<SharedString>) -> Self {
        self.symbol_name = Some(name.into());
        self
    }

    pub fn size(mut self, size: IconButtonSize) -> Self {
        self.glyph = size.glyph;
        let corner = if size == icon_button::TOOLBAR {
            radius::toolbar()
        } else {
            radius::control()
        };
        self.square(size.box_size, corner)
    }

    pub fn capsule(mut self) -> Self {
        self.radius = capsule(self.square);
        self
    }

    pub fn disabled_color(mut self, color: Hsla) -> Self {
        self.disabled_color = Some(color);
        self
    }

    pub fn weight(mut self, weight: SymbolWeight) -> Self {
        self.weight = weight;
        self
    }

    pub fn centres_ink(mut self) -> Self {
        self.centres_ink = true;
        self
    }

    pub fn glyph(mut self, glyph: f32) -> Self {
        self.glyph = glyph;
        self
    }

    pub fn square(mut self, square: f32, radius: f32) -> Self {
        self.square = square;
        self.radius = radius.min(capsule(square));
        self
    }

    pub fn color(mut self, color: Hsla) -> Self {
        self.color = color;
        self.custom_color = true;
        self
    }

    pub fn fills(mut self, hover: Hsla, pressed: Hsla) -> Self {
        self.hover = hover;
        self.pressed = pressed;
        self
    }

    pub fn washed(mut self, p: &Palette) -> Self {
        let wash = push_look(p, ButtonKind::Plain);
        self.rest = wash.rest;
        self.hover = wash.hover.unwrap_or(p.prompt_fill_hover);
        self.pressed = wash.pressed.unwrap_or(p.prompt_fill_pressed);
        self
    }

    pub fn toggled(mut self, fill: Option<Hsla>) -> Self {
        self.toggled = fill;
        self
    }

    pub fn loading(mut self, loading: bool) -> Self {
        self.activity.loading = loading;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.activity.disabled = disabled;
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>, p: &Palette) -> Self {
        self.tip = Some((crate::i18n::shared(text.into()), *p));
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    pub(crate) fn observed_control(mut self, tag: u16) -> Self {
        self.observed_control = tag;
        self
    }

    pub fn on_context_menu(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_context_menu = Some(Rc::new(handler));
        self
    }

    pub fn ink(&self) -> Hsla {
        match (
            self.activity.disabled,
            self.disabled_color,
            self.custom_color,
        ) {
            (false, _, _) => self.color,
            (true, Some(dimmed), _) => dimmed,
            (true, None, false) => self.icon_disabled,
            (true, None, true) => self.color.opacity(DISABLED_OPACITY),
        }
    }

    fn glyph_size(&self) -> f32 {
        self.glyph.min(self.square)
    }

    fn stock(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let enabled = self.activity.enabled();
        let ink = self.ink();
        let glyph_size = self.glyph_size();
        let toggled = self.toggled.filter(|_| !self.activity.disabled);
        let handler = self.on_click.filter(|_| enabled);
        let keyboard = self
            .keyboard
            .map(|(focus, ring)| (focus.tab_stop(enabled), ring));
        let Pressable {
            element,
            shown,
            focused,
        } = interactive(
            self.id,
            self.press_scale.filter(|_| enabled),
            handler.is_some() && keyboard.is_none(),
            window,
            cx,
            |hovered, pressed| (enabled && (hovered || pressed)) || toggled.is_some(),
            self.bar_border.is_some() || toggled.is_some(),
        );
        let ring = match &keyboard {
            Some((focus, ring)) => (enabled && focus.is_focused(window)).then_some(*ring),
            None => focused.then_some(self.ring),
        };
        let fill = match toggled {
            Some(fill) if !shown.pressed => fill,
            _ if shown.pressed => self.pressed,
            _ => self.hover,
        };
        let context_menu = self.on_context_menu.filter(|_| enabled);
        let tip = self.tip.as_ref().map(|(text, _)| text.clone());
        let description = tip
            .as_ref()
            .filter(|text| self.label.as_ref().is_some_and(|label| label != *text))
            .cloned();
        let label = self.label.or(tip);
        let selector = self.selector;
        block_disabled_mouse(clicks(element, handler, label), enabled)
            .observe_control_click(self.observed_control)
            .when_some(keyboard, |this, (focus, _)| keyboard_only(this, &focus))
            .when_some(description, |this, text| this.aria_description(text))
            .when_some(selector, |this, name| {
                this.debug_selector(move || name.to_string())
            })
            .map(|button| self.activity.accessibility(button))
            .relative()
            .flex_none()
            .size(px(self.square))
            .rounded(px(self.radius))
            .flex()
            .items_center()
            .justify_center()
            .map(|this| press_scaled(this, shown.scale))
            .map(|this| match self.bar_border {
                Some(border) => bar_surface(this, border, fill, self.radius, shown),
                None => match self.rest {
                    Some(rest) => this.children(hover_swap(shown, rest, fill, self.radius)),
                    None => this.children(hover_fill(shown, fill, self.radius)),
                },
            })
            .when_some(context_menu, |this, handler| {
                this.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    let click = ClickEvent::Mouse(gpui::MouseClickEvent {
                        down: event.clone(),
                        up: gpui::MouseUpEvent {
                            button: event.button,
                            position: event.position,
                            modifiers: event.modifiers,
                            click_count: event.click_count,
                        },
                    });
                    handler(&click, window, cx);
                })
            })
            .when_some(self.tip, |this, (text, p)| this.tooltip(tooltip(text, &p)))
            .when_some(ring, |this, ring| {
                this.child(focus_ring(ring, self.radius, false))
            })
            .child(if self.activity.loading {
                spinner(glyph_size, ink).into_any_element()
            } else {
                match self.symbol {
                    Some((host, name)) => div()
                        .relative()
                        .when(name == "play.fill", |this| {
                            this.left(px(PLAY_SYMBOL_OPTICAL_X))
                        })
                        .child(crate::icon_picker::symbols::symbol(
                            host.as_ref(),
                            &name,
                            glyph_size,
                            self.square,
                            self.weight,
                            ink,
                        ))
                        .into_any_element(),
                    None => {
                        let glyph = match self.symbol_name {
                            Some(name) => crate::primitives::icons::symbol_icon(
                                name, self.icon, glyph_size, ink,
                            ),
                            None => icon(self.icon, glyph_size, ink),
                        }
                        .weight(self.weight);
                        if self.centres_ink {
                            glyph.centres_ink().into_any_element()
                        } else {
                            glyph.into_any_element()
                        }
                    }
                }
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PillTone {
    Prompt,
    Chip,
    Bar,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PillLook {
    pub fill: Hsla,
    pub text: Hsla,
    pub dim: bool,
}

pub fn pill_look(
    p: &Palette,
    tone: PillTone,
    primary: bool,
    pressed: bool,
    hovered: bool,
) -> PillLook {
    let (fill, text, dim) = match (tone, primary) {
        (PillTone::Chip, true) => (p.text, p.on_go, pressed || hovered),
        (PillTone::Chip, false) => (
            if pressed {
                p.toolbar_pressed
            } else if hovered {
                p.toolbar_hover
            } else {
                p.url_pill
            },
            p.text,
            false,
        ),
        (PillTone::Bar, false) => (gpui::transparent_black(), p.chip_text, false),
        (PillTone::Prompt | PillTone::Bar, true) => (
            if pressed {
                p.go_pressed
            } else if hovered {
                p.go_hover
            } else {
                p.go
            },
            p.on_go,
            false,
        ),
        (PillTone::Prompt, false) => (
            if pressed {
                p.prompt_fill_pressed
            } else if hovered {
                p.prompt_fill_hover
            } else {
                p.prompt_fill
            },
            p.text,
            false,
        ),
    };
    PillLook { fill, text, dim }
}

#[derive(IntoElement)]
pub struct PillButton {
    id: ElementId,
    title: SharedString,
    tone: PillTone,
    primary: bool,
    activity: ButtonActivity,
    p: Palette,
    quiet_bar_glyph: Option<Hsla>,
    leading: Option<Icon>,
    trailing: Option<Icon>,
    icon_only: bool,
    min_width: f32,
    selector: Option<&'static str>,
    on_click: Option<ClickHandler>,
}

impl PillButton {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>, p: &Palette) -> Self {
        PillButton {
            id: id.into(),
            title: crate::i18n::shared(title.into()),
            tone: PillTone::Prompt,
            primary: false,
            activity: ButtonActivity::default(),
            p: *p,
            quiet_bar_glyph: None,
            leading: None,
            trailing: None,
            icon_only: false,
            min_width: 0.,
            selector: None,
            on_click: None,
        }
    }

    pub fn bar(id: impl Into<ElementId>, title: impl Into<SharedString>, look: &Look) -> Self {
        PillButton {
            tone: PillTone::Bar,
            quiet_bar_glyph: Some(crate::primitives::theme_bridge::hsla(
                look.theme.quiet_bar_glyph(),
            )),
            ..PillButton::new(id, title, &look.p)
        }
    }

    pub fn leading(mut self, glyph: Icon) -> Self {
        self.leading = Some(glyph);
        self
    }

    pub fn trailing(mut self, glyph: Icon) -> Self {
        self.trailing = Some(glyph);
        self
    }

    pub fn icon_only(mut self, icon_only: bool) -> Self {
        self.icon_only = icon_only;
        self
    }

    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    pub fn selector(mut self, name: &'static str) -> Self {
        self.selector = Some(name);
        self
    }

    pub fn chip(mut self) -> Self {
        self.tone = PillTone::Chip;
        self.quiet_bar_glyph = None;
        self
    }

    pub fn primary(mut self, primary: bool) -> Self {
        self.primary = primary;
        self
    }

    pub fn loading(mut self, loading: bool) -> Self {
        self.activity.loading = loading;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.activity.disabled = disabled;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    pub fn metrics(&self) -> (f32, f32) {
        match self.tone {
            PillTone::Bar => (pill_height::BAR, capsule(pill_height::BAR)),
            PillTone::Chip => (pill_height::CHIP, capsule(pill_height::CHIP)),
            PillTone::Prompt => (
                pill_height::PROMPT,
                radius::control().min(capsule(pill_height::PROMPT)),
            ),
        }
    }
}

impl PillButton {
    fn stock(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tone = self.tone;
        let enabled = self.activity.enabled();
        let (height, corner) = self.metrics();
        let handler = self.on_click.filter(|_| enabled);
        let Pressable {
            element,
            shown,
            focused,
        } = interactive(
            self.id,
            (enabled && tone != PillTone::Bar).then_some(CONTROL_PRESS_SCALE),
            handler.is_some(),
            window,
            cx,
            |hovered, pressed| enabled && (hovered || pressed),
            tone == PillTone::Bar,
        );
        let (pressed, hovered) = (enabled && shown.pressed, enabled && shown.hovered);
        let quiet = self.quiet_bar_glyph.filter(|_| self.activity.disabled);
        let primary = self.primary && quiet.is_none();
        let look = pill_look(&self.p, tone, primary, pressed, hovered);
        let rest = pill_look(&self.p, tone, primary, false, false);
        let ink = quiet.unwrap_or(look.text);
        let secondary = tone == PillTone::Bar && !primary;
        let selector = self.selector;
        let part = move |slot: &str| selector.map(|name| format!("{name}-{slot}"));
        let hint = if primary {
            ink.opacity(bar_button::HINT_ALPHA)
        } else {
            ink
        };
        let body = div()
            .relative()
            .h(px(height))
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .map(|this| {
                if secondary {
                    let fill = if pressed {
                        self.p.toolbar_pressed
                    } else {
                        self.p.row_hover
                    };
                    bar_surface(this, self.p.chip_border, fill, corner, shown)
                } else {
                    this.children(hover_swap(shown, rest.fill, look.fill, corner))
                }
            })
            .text_color(ink)
            .whitespace_nowrap()
            .map(|this| match tone {
                PillTone::Chip => this
                    .px(px(space::M))
                    .when(look.dim, |this| this.opacity(CHIP_DIM))
                    .text_size(px(TypeSize::Small.points()))
                    .font_weight(FontWeight::MEDIUM),
                PillTone::Prompt => this
                    .px(px(space::L))
                    .text_size(px(TypeSize::Body.points()))
                    .font_weight(FontWeight::MEDIUM),
                PillTone::Bar => this
                    .min_w(px(self.min_width.max(height)))
                    .gap(px(space::S))
                    .text_size(px(TypeSize::Body.points()))
                    .font_weight(if self.primary {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .map(|this| {
                        if self.icon_only {
                            this.w(px(height))
                        } else {
                            this.pl(px(bar_edge(self.leading.is_some())))
                                .pr(px(bar_edge(self.trailing.is_some())))
                        }
                    }),
            })
            .children(self.leading.map(|glyph| {
                bar_glyph(glyph, ink, part("leading"))
                    .when(self.activity.loading, |icon| icon.opacity(0.))
            }))
            .children((!self.icon_only).then(|| {
                div()
                    .when_some(part("label"), |this, name| {
                        this.debug_selector(move || name)
                    })
                    .relative()
                    .when(self.activity.loading, |label| label.opacity(0.))
                    .child(self.title.clone())
            }))
            .children(self.trailing.map(|glyph| {
                bar_glyph(glyph, hint, part("trailing"))
                    .when(self.activity.loading, |icon| icon.opacity(0.))
            }))
            .when(self.activity.loading, |body| {
                body.child(button_spinner(ink))
            });
        let tip = self.icon_only.then(|| self.title.clone());
        block_disabled_mouse(clicks(element, handler, Some(self.title)), enabled)
            .when_some(selector, |this, name| {
                this.debug_selector(move || name.into())
            })
            .when_some(tip, |this, text| this.tooltip(tooltip(text, &self.p)))
            .map(|button| self.activity.accessibility(button))
            .flex_none()
            .relative()
            .when(self.activity.disabled && tone != PillTone::Bar, |this| {
                this.opacity(DISABLED_OPACITY)
            })
            .child(press_scaled(body, shown.scale))
            .when(focused, |this| {
                this.child(focus_ring(self.p.form_accent, corner, false))
            })
    }
}

#[derive(IntoElement)]
pub struct StepperButton {
    id: ElementId,
    glyph: Icon,
    width: f32,
    height: f32,
    disabled: bool,
    tip: SharedString,
    p: Palette,
    on_click: Option<ClickHandler>,
}

impl StepperButton {
    pub fn new(
        id: impl Into<ElementId>,
        glyph: Icon,
        tooltip: impl Into<SharedString>,
        p: &Palette,
    ) -> Self {
        StepperButton {
            id: id.into(),
            glyph,
            width: STEPPER_WIDTH,
            height: STEPPER_HEIGHT,
            disabled: false,
            tip: crate::i18n::shared(tooltip.into()),
            p: *p,
            on_click: None,
        }
    }

    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl StepperButton {
    fn stock(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let enabled = !self.disabled;
        let p = self.p;
        let handler = self.on_click.filter(|_| enabled);
        let Pressable {
            element,
            shown,
            focused,
        } = interactive(
            self.id,
            Some(ICON_PRESS_SCALE),
            handler.is_some(),
            window,
            cx,
            |hovered, pressed| enabled && (hovered || pressed),
            false,
        );
        let fill = if shown.pressed {
            p.control_pressed
        } else {
            p.control_hover
        };
        let tip = self.tip;
        let corner = radius::control().min(capsule(self.width.min(self.height)));
        block_disabled_mouse(clicks(element, handler, Some(tip.clone())), enabled)
            .aria_disabled(!enabled)
            .relative()
            .flex_none()
            .w(px(self.width))
            .h(px(self.height))
            .flex()
            .items_center()
            .justify_center()
            .when(!enabled, |this| this.opacity(DISABLED_OPACITY))
            .children(hover_swap(shown, p.control, fill, corner))
            .child(div().relative().child(scaled_glyph(
                self.glyph,
                STEPPER_GLYPH,
                STEPPER_GLYPH_BOX,
                p.icon,
                shown.scale,
                SymbolWeight::Semibold,
            )))
            .child(border_layer(p.control_border, BORDER_WIDTH, corner))
            .when(focused, |this| {
                this.child(focus_ring(p.form_accent, corner, false))
            })
            .tooltip(tooltip(tip, &p))
    }
}

#[derive(IntoElement)]
pub struct CloseButton {
    id: ElementId,
    tip: SharedString,
    p: Palette,
    ink: Option<Hsla>,
    on_click: Option<ClickHandler>,
}

impl CloseButton {
    pub fn new(id: impl Into<ElementId>, p: &Palette) -> Self {
        CloseButton {
            id: id.into(),
            tip: "Dismiss".into(),
            p: *p,
            ink: None,
            on_click: None,
        }
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tip = crate::i18n::shared(text.into());
        self
    }

    pub fn color(mut self, ink: Hsla) -> Self {
        self.ink = Some(ink);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl CloseButton {
    fn stock(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = self.p;
        let Pressable {
            element,
            shown,
            focused,
        } = interactive(
            self.id,
            Some(ICON_PRESS_SCALE),
            self.on_click.is_some(),
            window,
            cx,
            |hovered, _| hovered,
            false,
        );
        let corner = radius::control().min(capsule(PANEL_CLOSE_BOX));
        clicks(element, self.on_click, Some(self.tip.clone()))
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .tooltip(tooltip(self.tip, &p))
            .size(px(PANEL_CLOSE_BOX))
            .children(hover_fill(shown, p.toolbar_hover, corner))
            .child(div().relative().child(scaled_glyph(
                Icon::XMark,
                PANEL_CLOSE_GLYPH,
                PANEL_CLOSE_GLYPH_BOX,
                self.ink.unwrap_or(p.text_secondary),
                shown.scale,
                SymbolWeight::Semibold,
            )))
            .when(focused, |this| {
                this.child(focus_ring(p.form_accent, corner, false))
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BadgeTone {
    Neutral,
    Accent,
    Chip,
    Scrim,
    Custom { fill: Hsla, ink: Hsla },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeSize {
    Xs,
    S,
    M,
    L,
}

impl BadgeSize {
    pub const fn metrics(self) -> (f32, TypeSize, FontWeight) {
        match self {
            BadgeSize::Xs => (
                TypeSize::Tiny.base_line_height(),
                TypeSize::Tiny,
                FontWeight::SEMIBOLD,
            ),
            BadgeSize::S => (14.0, TypeSize::Badge, FontWeight::BOLD),
            BadgeSize::M => (18.0, TypeSize::Tiny, FontWeight::SEMIBOLD),
            BadgeSize::L => (20.0, TypeSize::Small, FontWeight::NORMAL),
        }
    }

    pub const fn padding(self) -> f32 {
        match self {
            BadgeSize::L => space::M,
            BadgeSize::Xs | BadgeSize::S | BadgeSize::M => space::XS,
        }
    }
}

pub fn badge_look(p: &Palette, tone: BadgeTone) -> (Hsla, Hsla) {
    match tone {
        BadgeTone::Accent => (p.accent, p.on_accent),
        BadgeTone::Chip => (p.chip_fill, p.text_secondary),
        BadgeTone::Neutral => (p.badge_fill, p.text_tab),
        BadgeTone::Scrim => (
            p.scrim,
            crate::primitives::theme_bridge::hsla(ardia_theme::tokens::media::FOREGROUND),
        ),
        BadgeTone::Custom { fill, ink } => (fill, ink),
    }
}

mod action_tile;
#[cfg(test)]
mod action_tile_tests;
mod artwork;
pub use artwork::{ARTWORK_PRESS_GROUP, ARTWORK_SCRIM, ArtworkButton, ArtworkTile};
mod badge_face;
pub use badge_face::{BADGE_RING_WIDTH, Badge, BadgeShape};
mod bar;
mod keyboard;
pub use keyboard::{FOCUS_RING_ALPHA, FOCUS_RING_WIDTH, presses_focused_button};
pub(crate) use keyboard::{focus_ring, keyboard_focus, keyboard_only};
#[cfg(test)]
mod keyboard_tests;
mod push_variants;
mod slots;

pub use action_tile::{
    ACTION_TILE_CAPTION_RISE, ACTION_TILE_GROUP, ActionTile, ActionTileLabel, ActionTileLook,
    ActionTileSize, ActionTileState, CARD_LIFT, TileGlyph, TileLift, action_tile_look,
};
pub use bar::bar_pill_width;
use bar::{bar_edge, bar_glyph, bar_surface};
pub use push_variants::{
    PushTint, QUIET_LINK_GLYPH_GAP, QUIET_LINK_ROLE, QuietLinkInk, QuietLinkSize,
    TINTED_LABEL_ROLE, TINTED_PRESSED_OPACITY, quiet_link_ink,
};

pub fn badge(text: impl Into<SharedString>, p: &Palette) -> Badge {
    Badge::new(text, p)
}

const SPINNER_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 12 12\" fill=\"none\" stroke=\"#000\" stroke-width=\"1.5\"><circle cx=\"6\" cy=\"6\" r=\"4.75\" stroke-opacity=\"0.18\"/><circle cx=\"6\" cy=\"6\" r=\"4.75\" stroke-linecap=\"round\" stroke-dasharray=\"21.49 29.85\" transform=\"rotate(-90 6 6)\"/></svg>";

fn button_spinner(ink: Hsla) -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(spinner(PUSH_GLYPH_BOX, ink))
}

pub fn spinner(side: f32, color: Hsla) -> impl IntoElement {
    let period = Duration::from_millis(ardia_theme::motion::SPINNER_PERIOD_MS);
    svg()
        .data(SPINNER_SVG.as_bytes())
        .flex_none()
        .size(px(side))
        .text_color(color)
        .with_timed_transformation(TimedTransformation::rotation(
            period,
            Transformation::default(),
        ))
}

pub fn progress_ring(side: f32, fraction: f32, track: Hsla, color: Hsla) -> impl IntoElement {
    let fraction = fraction.clamp(0.0, 1.0);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let center = bounds.center();
            let radius =
                (f32::from(bounds.size.width.min(bounds.size.height)) / 2.0 - 1.25).max(1.0);
            let ring = |end: f32| {
                let mut builder = gpui::PathBuilder::stroke(px(1.5));
                let steps = 48;
                let count = ((steps as f32 * end).ceil() as usize).max(1);
                for step in 0..=count {
                    let angle = -std::f32::consts::FRAC_PI_2
                        + std::f32::consts::TAU * end * step as f32 / count as f32;
                    let at = point(
                        center.x + px(radius * angle.cos()),
                        center.y + px(radius * angle.sin()),
                    );
                    if step == 0 {
                        builder.move_to(at);
                    } else {
                        builder.line_to(at);
                    }
                }
                builder.build()
            };
            if let Ok(path) = ring(1.0) {
                window.paint_path(path, track);
            }
            if fraction > 0.0
                && let Ok(path) = ring(fraction)
            {
                window.paint_path(path, color);
            }
        },
    )
    .flex_none()
    .size(px(side))
}

pub fn progress_bar(
    fraction: f32,
    track: Hsla,
    color: Hsla,
) -> crate::primitives::shapes::ProgressTrack {
    crate::primitives::shapes::ProgressTrack::new(fraction, track, color)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Plain,
    Primary,
    Destructive,
    Link,
    DestructiveLink,
    QuietLink,
}

impl ButtonKind {
    pub const fn is_link(self) -> bool {
        matches!(
            self,
            ButtonKind::Link | ButtonKind::DestructiveLink | ButtonKind::QuietLink
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkSize {
    #[default]
    Small,
    Caption,
}

impl LinkSize {
    pub const fn role(self) -> crate::primitives::tokens::typography::TextRole {
        use crate::primitives::tokens::typography::TextRole;
        match self {
            LinkSize::Small => TextRole::Supporting,
            LinkSize::Caption => TextRole::CaptionEmphasis,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PushLook {
    pub rest: Option<Hsla>,
    pub hover: Option<Hsla>,
    pub pressed: Option<Hsla>,
    pub ink: Hsla,
}

pub fn push_look(p: &Palette, kind: ButtonKind) -> PushLook {
    match kind {
        ButtonKind::Plain | ButtonKind::Destructive => PushLook {
            rest: Some(p.prompt_fill),
            hover: Some(p.prompt_fill_hover),
            pressed: Some(p.prompt_fill_pressed),
            ink: if kind == ButtonKind::Destructive {
                p.panel_text.destructive
            } else {
                p.text
            },
        },
        ButtonKind::Primary => PushLook {
            rest: Some(p.text.opacity(0.92)),
            hover: Some(p.text),
            pressed: Some(p.text.opacity(0.8)),
            ink: p.on_go,
        },
        ButtonKind::Link | ButtonKind::DestructiveLink | ButtonKind::QuietLink => PushLook {
            rest: None,
            hover: None,
            pressed: None,
            ink: match kind {
                ButtonKind::DestructiveLink => p.panel_text.destructive,
                ButtonKind::QuietLink => p.panel_text.supporting,
                _ => p.panel_text.link,
            },
        },
    }
}

#[derive(IntoElement)]
pub struct PushButton {
    id: ElementId,
    label: SharedString,
    selector: Option<&'static str>,
    kind: ButtonKind,
    glyph: Option<Icon>,
    height: f32,
    link_size: LinkSize,
    activity: ButtonActivity,
    tip: Option<SharedString>,
    p: Palette,
    on_click: Option<ClickHandler>,
}

impl PushButton {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, p: &Palette) -> Self {
        PushButton {
            id: id.into(),
            label: crate::i18n::shared(label.into()),
            selector: None,
            kind: ButtonKind::Plain,
            glyph: None,
            height: PUSH_HEIGHT,
            link_size: LinkSize::Small,
            activity: ButtonActivity::default(),
            tip: None,
            p: *p,
            on_click: None,
        }
    }

    pub fn selector(mut self, selector: &'static str) -> Self {
        self.selector = Some(selector);
        self
    }

    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn icon(mut self, glyph: Icon) -> Self {
        self.glyph = Some(glyph);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn link_size(mut self, size: LinkSize) -> Self {
        self.link_size = size;
        self
    }

    pub fn caption(self) -> Self {
        self.link_size(LinkSize::Caption)
    }

    pub fn text_metrics(&self) -> (f32, Option<FontWeight>) {
        if self.kind.is_link() {
            let (size, _, weight) = self.link_size.role().metrics();
            let weight = (self.link_size != LinkSize::Small).then_some(weight);
            (size, weight)
        } else {
            (TypeSize::Body.points(), None)
        }
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tip = Some(crate::i18n::shared(text.into()));
        self
    }

    pub fn loading(mut self, loading: bool) -> Self {
        self.activity.loading = loading;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.activity.disabled = disabled;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl PushButton {
    fn stock(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (text_size, text_weight) = self.text_metrics();
        let enabled = self.activity.enabled();
        let kind = self.kind;
        let look = push_look(&self.p, kind);
        let link = kind.is_link();
        let swaps = look.hover.is_some();
        let Pressable {
            element,
            shown,
            focused,
        } = interactive(
            self.id,
            enabled.then_some(CONTROL_PRESS_SCALE),
            enabled && self.on_click.is_some(),
            window,
            cx,
            |hovered, pressed| enabled && swaps && (hovered || pressed),
            false,
        );
        let corner = radius::control().min(capsule(self.height));
        let swap = if shown.pressed {
            look.pressed
        } else {
            look.hover
        };
        let layers = look.rest.map_or_else(Vec::new, |rest| {
            hover_swap(shown, rest, swap.unwrap_or(rest), corner)
        });
        let underline = link && enabled && shown.hovered;
        let body = div()
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(px(space::XS))
            .when(!link, |this| this.h(px(self.height)).px(px(space::ML)))
            .children(layers)
            .text_size(px(text_size))
            .when_some(text_weight, |this, weight| this.font_weight(weight))
            .text_color(look.ink)
            .whitespace_nowrap()
            .when(underline, |this| this.underline())
            .when_some(self.glyph, |this, glyph| {
                this.child(
                    div()
                        .relative()
                        .when(self.activity.loading, |glyph| glyph.opacity(0.))
                        .child(scaled_glyph(
                            glyph,
                            PUSH_GLYPH,
                            PUSH_GLYPH_BOX,
                            look.ink,
                            1.0,
                            SymbolWeight::Regular,
                        )),
                )
            })
            .child(
                div()
                    .relative()
                    .when(self.activity.loading, |label| label.opacity(0.))
                    .child(self.label.clone()),
            )
            .when(self.activity.loading, |body| {
                body.child(button_spinner(look.ink))
            });
        let on_click = self
            .on_click
            .filter(|_| enabled)
            .map(|press| -> ClickHandler {
                Rc::new(move |event, window, cx| {
                    if matches!(event, ClickEvent::Keyboard(_)) {
                        ardia_telemetry::counts::count("sheet_button_key_presses");
                    }
                    press(event, window, cx);
                })
            });
        block_disabled_mouse(clicks(element, on_click, Some(self.label)), enabled)
            .when_some(self.selector, |button, name| {
                button.debug_selector(move || name.into())
            })
            .map(|button| self.activity.accessibility(button))
            .flex_none()
            .relative()
            .when(self.activity.disabled, |this| {
                this.opacity(DISABLED_OPACITY)
            })
            .child(press_scaled(body, shown.scale))
            .when_some(self.tip, |this, text| this.tooltip(tooltip(text, &self.p)))
            .when(focused, |this| {
                this.child(focus_ring(self.p.form_accent, corner, link))
            })
    }
}

pub(super) fn badge_corner(side: f32) -> f32 {
    radius::badge().min(capsule(side))
}

pub const KEY_CAP_HEIGHT: f32 = 22.0;
pub const KEY_CAP_MIN_WIDTH: f32 = KEY_CAP_HEIGHT;
pub const KEY_CAP_EDITING_RING: f32 = 1.5;
pub const KEY_CAP_EDITING_FILL: f32 = 0.2;

#[derive(IntoElement)]
pub struct KeyCap {
    keys: SharedString,
    editing: bool,
    empty: bool,
    hovered: bool,
    hover_group: Option<SharedString>,
    scale: f32,
    p: Palette,
}

impl KeyCap {
    pub fn hint(key: &'static str, p: &Palette) -> Div {
        div()
            .relative()
            .size(px(space::XL))
            .rounded(px(badge_corner(space::XL)))
            .bg(p.control)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(TypeSize::Caption.points()))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text_secondary)
            .child(key)
    }

    pub fn new(keys: impl Into<SharedString>, p: &Palette) -> Self {
        KeyCap {
            keys: keys.into(),
            editing: false,
            empty: false,
            hovered: false,
            hover_group: None,
            scale: 1.0,
            p: *p,
        }
    }

    pub fn editing(mut self, editing: bool) -> Self {
        self.editing = editing;
        self
    }

    pub fn empty(mut self, empty: bool) -> Self {
        self.empty = empty;
        self
    }

    pub fn hover_group(mut self, group: SharedString) -> Self {
        self.hover_group = Some(group);
        self
    }

    pub fn hovered(mut self, hovered: bool) -> Self {
        self.hovered = hovered;
        self
    }

    pub fn scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    pub fn colors(&self) -> (Hsla, Hsla, f32, Hsla) {
        let p = &self.p;
        let fill = if self.editing {
            p.form_accent.opacity(KEY_CAP_EDITING_FILL)
        } else if self.hovered {
            p.control_hover
        } else if self.empty {
            p.row_hover.opacity(0.)
        } else {
            p.row_hover
        };
        let (ring, ring_width) = if self.editing {
            (p.form_accent, KEY_CAP_EDITING_RING)
        } else {
            (p.control_border, 0.)
        };
        let ink = if self.editing {
            p.form_accent
        } else if self.empty {
            p.panel_text.supporting
        } else {
            p.panel_text.label
        };
        (fill, ring, ring_width, ink)
    }
}

fn key_parts(mut chord: &str) -> Vec<&str> {
    let mut keys = Vec::new();
    while let Some(key) = chord.chars().next() {
        if matches!(key, '⌃' | '⌥' | '⇧' | '⌘' | '🌐') {
            let (modifier, rest) = chord.split_at(key.len_utf8());
            keys.push(modifier);
            chord = rest;
        } else if let Some((modifier, rest)) = chord.split_once('+')
            && matches!(modifier, "Ctrl" | "Super" | "Alt" | "Win" | "Shift")
            && !rest.is_empty()
        {
            keys.push(modifier);
            chord = rest;
        } else {
            keys.push(chord);
            break;
        }
    }
    keys
}

impl RenderOnce for KeyCap {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (fill, ring, ring_width, ink) = self.colors();
        let scale = self.scale;
        let keys = if self.editing || self.empty || self.keys.is_empty() {
            vec![self.keys.as_ref()]
        } else {
            key_parts(&self.keys)
        };
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(space::XS * scale))
            .children(keys.into_iter().map(|key| {
                div()
                    .flex_none()
                    .min_w(px(KEY_CAP_MIN_WIDTH * scale))
                    .h(px(KEY_CAP_HEIGHT * scale))
                    .px(px(if key.chars().count() == 1 {
                        space::XXS
                    } else {
                        space::S
                    } * scale))
                    .rounded(px(badge_corner(KEY_CAP_HEIGHT) * scale))
                    .bg(fill)
                    .border(px(ring_width * scale))
                    .border_color(ring)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(TypeSize::Small.points() * scale))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(ink)
                    .whitespace_nowrap()
                    .child(SharedString::from(key.to_owned()))
            }))
    }
}

pub fn keycap(text: impl Into<SharedString>, p: &Palette) -> AnyElement {
    KeyCap::new(text, p).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::Palette;

    pub(super) fn palettes() -> [Palette; 2] {
        let state = ardia_state::BrowserState::from_session(
            ardia_state::persistence::session::SessionData::fresh(
                ardia_state::persistence::session::LoadOptions::default(),
            ),
            0,
        );
        [gpui::WindowAppearance::Dark, gpui::WindowAppearance::Light]
            .map(|appearance| crate::look::Look::new(&state, "missing", appearance).p)
    }

    #[test]
    fn action_buttons_use_neutral_surfaces_and_distinct_interaction_states() {
        for p in palettes() {
            let plain = push_look(&p, ButtonKind::Plain);
            assert_eq!(plain.rest, Some(p.prompt_fill));
            assert_eq!(plain.hover, Some(p.prompt_fill_hover));
            assert_eq!(plain.pressed, Some(p.prompt_fill_pressed));
            assert_eq!(plain.ink, p.text);
            assert_eq!(
                push_look(&p, ButtonKind::Destructive).ink,
                p.panel_text.destructive
            );
            let primary = push_look(&p, ButtonKind::Primary);
            assert_eq!(primary.rest, Some(p.text.opacity(0.92)));
            assert_eq!(primary.hover, Some(p.text));
            assert_eq!(primary.pressed, Some(p.text.opacity(0.8)));
            assert_eq!(primary.ink, p.on_go);
            let link = push_look(&p, ButtonKind::Link);
            assert_eq!(link.rest, None);
            assert_eq!(link.ink, p.panel_text.link);
        }
        assert_eq!(PUSH_HEIGHT, 28.0);
        assert_eq!(BORDER_WIDTH, 1.0);
    }

    #[test]
    fn quiet_and_caption_links_keep_the_link_shell() {
        for p in palettes() {
            let quiet = push_look(&p, ButtonKind::QuietLink);
            assert_eq!((quiet.rest, quiet.hover, quiet.pressed), (None, None, None));
            assert_eq!(quiet.ink, p.panel_text.supporting);
            assert!(ButtonKind::QuietLink.is_link());
            let link = PushButton::new("l", "Learn more", &p).kind(ButtonKind::Link);
            assert_eq!(link.text_metrics(), (TypeSize::Small.points(), None));
            let caption = PushButton::new("l", "Learn more", &p)
                .kind(ButtonKind::QuietLink)
                .caption();
            assert_eq!(
                caption.text_metrics(),
                (TypeSize::Caption.points(), Some(FontWeight::MEDIUM))
            );
            let plain = PushButton::new("b", "Done", &p).caption();
            assert_eq!(plain.text_metrics(), (TypeSize::Body.points(), None));
        }
    }

    #[test]
    fn pills_pick_their_fill_by_tone_and_state() {
        for p in palettes() {
            assert_eq!(
                pill_look(&p, PillTone::Prompt, false, false, false).fill,
                p.prompt_fill
            );
            assert_eq!(
                pill_look(&p, PillTone::Prompt, false, false, true).fill,
                p.prompt_fill_hover
            );
            assert_eq!(
                pill_look(&p, PillTone::Prompt, false, true, true).fill,
                p.prompt_fill_pressed
            );
            assert_eq!(
                pill_look(&p, PillTone::Prompt, true, false, true).fill,
                p.go_hover
            );
            assert_eq!(
                pill_look(&p, PillTone::Prompt, true, true, true).text,
                p.on_go
            );
            assert_eq!(
                pill_look(&p, PillTone::Chip, false, false, false).fill,
                p.url_pill
            );
            assert_eq!(
                pill_look(&p, PillTone::Chip, false, true, true).fill,
                p.toolbar_pressed
            );
            let primary_chip = pill_look(&p, PillTone::Chip, true, false, true);
            assert_eq!(primary_chip.fill, p.text);
            assert!(primary_chip.dim);
            assert!(!pill_look(&p, PillTone::Chip, true, false, false).dim);
            let prompt = PillButton::new("pill", "Go", &p);
            assert_eq!(prompt.metrics(), (28.0, radius::control()));
            assert_eq!(
                PillButton::new("chip", "Go", &p).chip().metrics(),
                (24.0, 12.0)
            );
        }
    }

    #[test]
    fn loading_does_not_replace_explicit_disablement() {
        for p in palettes() {
            let push = PushButton::new("save", "Save", &p)
                .disabled(true)
                .loading(true)
                .loading(false);
            let pill = PillButton::new("apply", "Apply", &p)
                .loading(true)
                .disabled(true)
                .loading(false);
            let icon = IconButton::new("close", Icon::XMark, &p)
                .label("Close")
                .disabled(true)
                .loading(true)
                .loading(false);
            for activity in [push.activity, pill.activity, icon.activity] {
                assert!(!activity.enabled() && !activity.loading);
            }
        }
    }

    #[test]
    fn disabled_icon_buttons_use_the_disabled_ink_role() {
        for p in palettes() {
            let button = IconButton::new("b", Icon::XMark, &p).disabled(true);
            assert_eq!(button.ink(), p.icon_disabled);
            let tinted = IconButton::new("b", Icon::XMark, &p)
                .color(p.accent)
                .disabled(true);
            assert_eq!(tinted.ink(), p.accent.opacity(DISABLED_OPACITY));
            let dimmed = IconButton::new("b", Icon::XMark, &p)
                .disabled_color(p.text_tertiary)
                .disabled(true);
            assert_eq!(dimmed.ink(), p.text_tertiary);
            assert_eq!(IconButton::new("b", Icon::XMark, &p).ink(), p.icon);
        }
        let p = palettes()[0];
        let small = IconButton::new("b", Icon::XMark, &p).size(ardia_theme::tokens::icon_button::S);
        assert_eq!(
            (small.square, small.glyph, small.radius),
            (22.0, 10.0, radius::control())
        );
        let toolbar = IconButton::new("b", Icon::XMark, &p).size(icon_button::TOOLBAR);
        assert_eq!(
            (toolbar.square, toolbar.glyph, toolbar.radius),
            (30.0, 15.0, radius::toolbar())
        );
        assert_eq!(
            IconButton::new("b", Icon::XMark, &p)
                .square(24.0, 4.0)
                .capsule()
                .radius,
            12.0
        );
    }

    #[test]
    fn icon_glyph_fits_the_final_square_in_either_builder_order() {
        let p = palettes()[0];
        let button = || IconButton::new("b", Icon::XMark, &p);
        for side in 1..=32 {
            let side = side as f32;
            for glyph in 1..=32 {
                let glyph = glyph as f32;
                for icon in [
                    button().glyph(glyph).square(side, 0.),
                    button().square(side, 0.).glyph(glyph),
                    button().square(1., 0.).glyph(glyph).square(side, 0.),
                ] {
                    assert_eq!(icon.glyph_size(), glyph.min(side));
                }
            }
        }
    }

    #[test]
    fn badge_corners_fit_even_below_the_default_diameter() {
        for side in 1..=24 {
            let side = side as f32;
            assert_eq!(BadgeShape::Tag.corner(side), radius::badge().min(side / 2.));
        }
    }

    #[test]
    fn icon_corners_fit_every_button_size_even_with_oversized_theme_tokens() {
        use ardia_theme::tokens::icon_button::{L, M, S, TOOLBAR, XS};
        let p = palettes()[0];
        for size in [XS, S, M, L, TOOLBAR] {
            let side = size.box_size;
            for requested in [0., 4., capsule(side), side, 256.] {
                let button = IconButton::new("b", Icon::XMark, &p).square(side, requested);
                assert_eq!(button.radius, requested.min(capsule(side)));
            }
        }
    }

    #[test]
    fn badges_use_semantic_colors_and_sizes() {
        assert_eq!(
            BadgeSize::S.metrics(),
            (14.0, TypeSize::Badge, FontWeight::BOLD)
        );
        assert_eq!(
            BadgeSize::M.metrics(),
            (18.0, TypeSize::Tiny, FontWeight::SEMIBOLD)
        );
        for p in palettes() {
            assert_eq!(
                badge_look(&p, BadgeTone::Neutral),
                (p.badge_fill, p.text_tab)
            );
            assert_eq!(badge_look(&p, BadgeTone::Accent), (p.accent, p.on_accent));
            assert_eq!(
                badge_look(&p, BadgeTone::Chip),
                (p.chip_fill, p.text_secondary)
            );
            assert_eq!(
                badge_look(&p, BadgeTone::Scrim),
                (
                    p.scrim,
                    crate::primitives::theme_bridge::hsla(ardia_theme::tokens::media::FOREGROUND)
                )
            );
            assert_eq!(
                badge_look(
                    &p,
                    BadgeTone::Custom {
                        fill: p.warning,
                        ink: p.text
                    }
                ),
                (p.warning, p.text)
            );
        }
    }

    #[test]
    fn badge_shapes_rings_and_extra_small_size() {
        assert_eq!(
            BadgeSize::Xs.metrics(),
            (13.0, TypeSize::Tiny, FontWeight::SEMIBOLD)
        );
        for p in palettes() {
            let pill = Badge::new("3", &p);
            assert_eq!(pill.corner(), 9.0);
            assert_eq!(pill.ring_color(), None);
            assert_eq!(Badge::new("3", &p).tag().capsule().corner(), 9.0);
            let tag = Badge::new("0:42", &p)
                .size(BadgeSize::Xs)
                .tone(BadgeTone::Scrim)
                .tag()
                .ring(p.card);
            assert_eq!(tag.corner(), radius::badge());
            assert_eq!(tag.ring_color(), Some(p.card));
            assert_eq!(tag.colors(), badge_look(&p, BadgeTone::Scrim));
            assert_eq!(Badge::new("1", &p).small().corner(), 7.0);
        }
        assert_eq!(BADGE_RING_WIDTH, 1.0);
    }

    #[test]
    fn a_large_badge_leads_with_an_icon_at_its_text_size() {
        assert_eq!(
            BadgeSize::L.metrics(),
            (20.0, TypeSize::Small, FontWeight::NORMAL)
        );
        assert_eq!(BadgeSize::L.padding(), space::M);
        assert_eq!(BadgeSize::M.padding(), space::XS);
        for p in palettes() {
            assert_eq!(Badge::new("Incognito", &p).glyph(), None);
            let badge = Badge::new("Incognito", &p)
                .size(BadgeSize::L)
                .icon(Icon::Incognito);
            assert_eq!(
                badge.glyph(),
                Some((Icon::Incognito, TypeSize::Small.points()))
            );
            assert_eq!(badge.corner(), 10.0);
        }
    }

    #[test]
    fn key_caps_keep_named_keys_and_literal_plus_intact() {
        assert_eq!(key_parts("⌃⇧⇥"), ["⌃", "⇧", "⇥"]);
        assert_eq!(key_parts("⌘Space"), ["⌘", "Space"]);
        assert_eq!(key_parts("⌘+"), ["⌘", "+"]);
        assert_eq!(key_parts("Ctrl+Shift++"), ["Ctrl", "Shift", "+"]);
        assert_eq!(key_parts("Mouse 4"), ["Mouse 4"]);
    }

    #[test]
    fn key_caps_show_editing_hover_and_empty_states() {
        let p = palettes()[1];
        let rest = KeyCap::new("⌘K", &p).colors();
        assert_eq!(
            rest,
            (p.row_hover, p.control_border, 0., p.panel_text.label)
        );
        assert_eq!(
            KeyCap::new("", &p).hovered(true).colors().0,
            p.control_hover
        );
        let empty = KeyCap::new("—", &p).empty(true).colors();
        assert_eq!(empty.0.a, 0.);
        assert_eq!(empty.3, p.panel_text.supporting);
        let editing = KeyCap::new("", &p).editing(true).empty(true).colors();
        assert_eq!(
            editing,
            (
                p.form_accent.opacity(0.2),
                p.form_accent,
                1.5,
                p.form_accent
            )
        );
    }

    #[test]
    fn a_toolbar_chip_drop_target_rings_only_while_dropping() {
        let p = palettes()[0];
        let chip = || {
            IconButton::toolbar_chip_on(
                gpui::div(),
                "chip",
                26.0,
                true,
                false,
                (p.toolbar_hover, p.toolbar_pressed),
            )
        };
        let mut dropping =
            IconButton::toolbar_chip_drop_target(chip(), true, (p.toolbar_hover, p.accent));
        let style = dropping.style();
        assert_eq!(style.background, Some(p.toolbar_hover.into()));
        assert_eq!(style.border_color, Some(p.accent));
        assert_eq!(style.border_widths.left, Some(px(TOOLBAR_DROP_RING).into()));
        let mut resting =
            IconButton::toolbar_chip_drop_target(chip(), false, (p.toolbar_hover, p.accent));
        let style = resting.style();
        assert_eq!(style.background, None);
        assert_eq!(style.border_widths.left, None);
    }
}
