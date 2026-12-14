use std::rc::Rc;

use crate::scale::px;
use crate::sidebar::motion_clock;
use gpui::{
    AnyElement, App, ClickEvent, ElementId, FocusHandle, FontWeight, Hsla, IntoElement,
    KeyDownEvent, ParentElement, RenderOnce, SharedString, Styled, Window, div, prelude::*,
};
use smallvec::SmallVec;

use crate::content::web_slot::{PageHoleShell, page_hole_shell};
use crate::look::Palette;
use crate::primitives::controls::{ClickHandler, material_layer};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::tokens::{
    Curve, HAIRLINE, ShadowLevel, SheetSize, Tween, capsule, duration, line_height, radius, shadow,
    shadows, space, spacing, toast_layout, type_size,
};

pub const DIALOG_REST_SCALE: f32 = 0.96;
pub const TOAST_MATERIAL: gpui::VisualEffectMaterial = gpui::VisualEffectMaterial::HudWindow;

pub fn dialog_scale(appear: f32) -> f32 {
    DIALOG_REST_SCALE + (1.0 - DIALOG_REST_SCALE) * appear
}

pub fn panel_surface(p: &Palette, corner: f32, level: ShadowLevel) -> PageHoleShell<gpui::Div> {
    page_hole_shell(
        if p.glass {
            crate::primitives::glass::liquid_glass_shell(corner, p.glass_panel_tint)
        } else {
            div()
                .rounded(px(corner))
                .bg(p.panel)
                .border(px(HAIRLINE))
                .border_color(p.panel_border)
                .shadow(shadows(&level, p.dark))
        },
        corner,
    )
}

enum SheetEscape {
    FromSheet(DismissHandler),
    WhenUnfocused(DismissHandler),
}

type SheetDismiss = Rc<std::cell::RefCell<Option<SheetEscape>>>;

struct SheetScope {
    surface: FocusHandle,
    restore: Option<FocusHandle>,
    dismiss: SheetDismiss,
    _keys: gpui::Subscription,
}

pub fn sheet_tab_back(keystroke: &gpui::Keystroke) -> Option<bool> {
    let m = keystroke.modifiers;
    (keystroke.key == "tab" && !(m.platform || m.control || m.alt || m.function)).then_some(m.shift)
}

fn sheet_keys(
    scope: FocusHandle,
    own: gpui::AnyWindowHandle,
    dismiss: SheetDismiss,
    cx: &mut App,
) -> gpui::Subscription {
    cx.intercept_keystrokes(move |event, window, cx| {
        if window.window_handle() != own || !scope.is_rendered(window) {
            return;
        }
        let lost = window
            .focused(cx)
            .is_none_or(|focused| !focused.is_rendered(window));
        if !lost && !scope.contains_focused(window, cx) {
            return;
        }
        if let Some(back) = sheet_tab_back(&event.keystroke) {
            cx.stop_propagation();
            ardia_telemetry::counts::count("sheet_tab_moves");
            if back {
                window.focus_prev_in(&scope, cx);
            } else {
                window.focus_next_in(&scope, cx);
            }
        } else if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
            let handler = match &*dismiss.borrow() {
                Some(SheetEscape::FromSheet(handler)) => Some(handler.clone()),
                Some(SheetEscape::WhenUnfocused(handler)) if lost => Some(handler.clone()),
                _ => None,
            };
            if let Some(handler) = handler {
                cx.stop_propagation();
                handler(window, cx);
            }
        }
    })
}

pub fn sheet_focus(
    id: &ElementId,
    owned: Option<&FocusHandle>,
    dismiss: Option<DismissHandler>,
    window: &mut Window,
    cx: &mut App,
) -> FocusHandle {
    sheet_focus_with_escape(id, owned, dismiss.map(SheetEscape::FromSheet), window, cx)
}

fn sheet_focus_with_escape(
    id: &ElementId,
    owned: Option<&FocusHandle>,
    dismiss: Option<SheetEscape>,
    window: &mut Window,
    cx: &mut App,
) -> FocusHandle {
    let key = ElementId::NamedChild(std::sync::Arc::new(id.clone()), "sheet-focus".into());
    let mut opened = false;
    let scope = window.use_keyed_state(key, cx, |window, cx| {
        opened = true;
        let surface = owned.cloned().unwrap_or_else(|| cx.focus_handle());
        let own = window.window_handle();
        cx.on_release(move |scope: &mut SheetScope, cx| {
            let Some(restore) = scope.restore.take() else {
                return;
            };
            cx.defer(move |cx| {
                let _ = own.update(cx, |_, window, cx| {
                    let lost = window
                        .focused(cx)
                        .is_none_or(|focused| !focused.is_rendered(window));
                    if lost && restore.is_rendered(window) {
                        window.focus(&restore, cx);
                    }
                });
            });
        })
        .detach();
        let dismiss = SheetDismiss::default();
        SheetScope {
            _keys: sheet_keys(surface.clone(), own, dismiss.clone(), cx),
            restore: window.focused(cx).filter(|focused| focused != &surface),
            dismiss,
            surface,
        }
    });
    let surface = scope.read(cx).surface.clone();
    *scope.read(cx).dismiss.borrow_mut() = dismiss;
    if opened {
        let take = surface.clone();
        window.defer(cx, move |window, cx| {
            if !take.contains_focused(window, cx) {
                window.focus(&take, cx);
            }
        });
    }
    surface
}

type FocusedSurface = Box<dyn FnOnce(&FocusHandle) -> AnyElement>;

#[derive(IntoElement)]
pub struct SheetFocus {
    id: ElementId,
    surface: FocusedSurface,
    dismiss: Option<DismissHandler>,
}

impl SheetFocus {
    pub fn new(
        id: impl Into<ElementId>,
        surface: impl gpui::InteractiveElement + IntoElement + 'static,
    ) -> Self {
        SheetFocus {
            id: id.into(),
            surface: Box::new(move |focus| {
                surface
                    .track_focus(focus)
                    .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                        window.prevent_default()
                    })
                    .into_any_element()
            }),
            dismiss: None,
        }
    }

    pub fn on_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.dismiss = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for SheetFocus {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = sheet_focus(&self.id, None, self.dismiss, window, cx);
        (self.surface)(&focus)
    }
}

pub(crate) type DismissHandler = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Dialog {
    id: ElementId,
    width: f32,
    pad: f32,
    animated: bool,
    max_height: Option<gpui::Length>,
    backdrop_closes: bool,
    p: Palette,
    on_dismiss: Option<DismissHandler>,
    on_submit: Option<DismissHandler>,
    children: SmallVec<[AnyElement; 4]>,
}

impl Dialog {
    pub fn new(id: impl Into<ElementId>, width: SheetSize, p: &Palette) -> Self {
        Dialog {
            id: id.into(),
            width: width.width(),
            pad: spacing(space::XXL),
            animated: false,
            max_height: None,
            backdrop_closes: true,
            p: *p,
            on_dismiss: None,
            on_submit: None,
            children: SmallVec::new(),
        }
    }

    pub fn sheet(id: impl Into<ElementId>, size: SheetSize, p: &Palette) -> Self {
        Dialog::new(id, size, p).max_height(gpui::relative(0.9).into())
    }

    pub fn pad(mut self, pad: f32) -> Self {
        self.pad = pad;
        self
    }

    pub fn max_width(mut self, width: f32) -> Self {
        self.width = self.width.min(width);
        self
    }

    pub fn animated(mut self, animated: bool) -> Self {
        self.animated = animated;
        self
    }

    pub fn max_height(mut self, max_height: gpui::Length) -> Self {
        self.max_height = Some(max_height);
        self
    }

    pub fn backdrop_closes(mut self, closes: bool) -> Self {
        self.backdrop_closes = closes;
        self
    }

    pub fn on_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }

    pub fn on_submit(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_submit = Some(Rc::new(handler));
        self
    }
}

impl ParentElement for Dialog {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

pub fn dialog_backdrop_closes(animated: bool, backdrop_closes: bool) -> bool {
    animated || backdrop_closes
}

impl RenderOnce for Dialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let now = motion_clock::now();
        let p = self.p;
        let animated = self.animated;
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| {
            let mut appear = Tween::at(if animated { 0.0 } else { 1.0 });
            if animated {
                appear.retarget(1.0, duration::BASE, Curve::Enter, now);
            }
            appear
        });
        let (appear, running) = state.update(cx, |tween, _| (tween.value(now), tween.running(now)));
        if running {
            window.request_animation_frame();
        }
        let dismiss = self.on_dismiss.clone();
        let focus = sheet_focus_with_escape(
            &self.id,
            None,
            dismiss.clone().map(SheetEscape::WhenUnfocused),
            window,
            cx,
        );
        let closes = dialog_backdrop_closes(animated, self.backdrop_closes);
        let key_dismiss = self.on_dismiss;
        let submit = self.on_submit;
        let key_focus = focus.clone();
        let surface = panel_surface(&p, radius::sheet(), shadow::DIALOG)
            .id(ElementId::NamedChild(
                std::sync::Arc::new(self.id.clone()),
                "surface".into(),
            ))
            .occlude()
            .w(px(self.width))
            .when_some(self.max_height, |this, max| this.max_h(max))
            .p(px(self.pad))
            .flex()
            .flex_col()
            .text_color(p.text)
            .text_size(px(type_size::body()))
            .opacity(appear)
            .when(appear < 1.0, |this| this.scale(dialog_scale(appear)))
            .track_focus(&focus)
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                window.prevent_default()
            })
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => {
                        if let Some(dismiss) = &key_dismiss {
                            cx.stop_propagation();
                            dismiss(window, cx);
                        }
                    }
                    "enter" if key_focus.is_focused(window) => {
                        if let Some(submit) = &submit {
                            cx.stop_propagation();
                            submit(window, cx);
                        }
                    }
                    _ => {}
                }
            })
            .children(self.children);
        div()
            .id(self.id)
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("dialog-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(p.scrim.opacity(appear))
                    .child(crate::content::web_slot::page_cover())
                    .when_some(dismiss.filter(|_| closes), |this, dismiss| {
                        this.on_click(move |_, window, cx| dismiss(window, cx))
                    }),
            )
            .child(surface)
    }
}

pub fn dialog_title(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    leading: Option<AnyElement>,
    p: &Palette,
) -> gpui::Div {
    let text = div()
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(px(type_size::title()))
                .line_height(px(line_height::title()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(crate::i18n::shared(title.into())),
        )
        .when_some(subtitle, |this, subtitle| {
            this.child(
                div()
                    .mt(px(spacing(space::S)))
                    .text_size(px(type_size::small()))
                    .line_height(px(line_height::PROSE_SMALL))
                    .text_color(p.text_secondary)
                    .child(crate::i18n::shared(subtitle)),
            )
        });
    match leading {
        None => text,
        Some(leading) => div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(spacing(space::L)))
            .child(leading)
            .child(text.flex_1().min_w_0()),
    }
}

pub fn sheet_label(p: &Palette) -> gpui::Div {
    div()
        .mt(px(12.))
        .mb(px(4.))
        .text_size(px(type_size::caption()))
        .text_color(p.text_secondary)
}

pub fn sheet_note(color: Hsla) -> gpui::Div {
    div()
        .mt(px(10.))
        .text_size(px(type_size::caption()))
        .text_color(color)
}

pub fn dialog_actions(
    leading: Option<AnyElement>,
    note: Option<SharedString>,
    buttons: impl IntoIterator<Item = AnyElement>,
    p: &Palette,
) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(spacing(space::M)))
        .mt(px(spacing(space::XL)))
        .children(leading)
        .child(div().flex_1().when_some(note, |this, note| {
            this.text_size(px(type_size::caption()))
                .line_height(px(line_height::caption()))
                .text_color(p.text_secondary)
                .child(note)
        }))
        .children(buttons)
}

pub const TOAST_ICON: f32 = 15.;
pub const TOAST_ICON_BOX: f32 = 20.;
pub const TOAST_CHIP_HEIGHT: f32 = 24.;

pub fn toast_width(room: Option<f32>, two_actions: bool) -> f32 {
    let cap = if two_actions {
        toast_layout::TWO_ACTION_MAX_WIDTH
    } else {
        toast_layout::MAX_WIDTH
    };
    match room {
        None => cap,
        Some(room) => cap.min(room - 2.0 * toast_layout::EDGE).max(0.0),
    }
}

pub fn toast_tint(p: &Palette, corner: f32) -> gpui::Div {
    div()
        .debug_selector(|| "toast-tint".into())
        .absolute()
        .top(px(-HAIRLINE))
        .left(px(-HAIRLINE))
        .right(px(-HAIRLINE))
        .bottom(px(-HAIRLINE))
        .rounded(px(corner))
        .bg(p.toast_fill)
        .border(px(HAIRLINE))
        .border_color(p.popover_border)
}

pub fn toast_shell(p: &Palette, corner: f32) -> PageHoleShell<gpui::Div> {
    page_hole_shell(
        if p.glass {
            crate::primitives::glass::liquid_glass_shell(corner, p.glass_panel_tint)
        } else {
            div()
                .rounded(px(corner))
                .border(px(HAIRLINE))
                .border_color(gpui::transparent_black())
                .shadow(shadows(&shadow::CARD, p.dark))
                .relative()
                .child(material_layer(
                    TOAST_MATERIAL,
                    corner,
                    HAIRLINE,
                    p.surface_dark,
                ))
                .child(toast_tint(p, corner))
        },
        corner,
    )
}

pub fn toast_glyph(glyph: impl IntoElement) -> gpui::Div {
    div()
        .flex_none()
        .size(px(TOAST_ICON_BOX))
        .flex()
        .items_center()
        .justify_center()
        .child(glyph)
}

pub fn toast_card(
    p: &Palette,
    title: impl Into<SharedString>,
    message: Option<SharedString>,
    glyph: Option<Icon>,
    room: Option<f32>,
    actions: Vec<AnyElement>,
) -> PageHoleShell<gpui::Div> {
    toast_card_lines(
        p,
        title.into(),
        message,
        glyph.map(|glyph| toast_glyph(icon(glyph, TOAST_ICON, p.icon)).into_any_element()),
        room,
        actions,
        None,
    )
}

pub const TOAST_PRESS_GROUP: &str = "toast-press";

pub fn toast_capsule(
    p: &Palette,
    title: impl Into<SharedString>,
    glyph: Option<AnyElement>,
    room: Option<f32>,
    pressed_hover: Option<gpui::Hsla>,
) -> PageHoleShell<gpui::Div> {
    let corner = capsule(toast_layout::CAPSULE_HEIGHT);
    toast_shell(p, corner)
        .when_some(pressed_hover, |this, fill| {
            this.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(corner))
                    .group_hover(TOAST_PRESS_GROUP, move |style| style.bg(fill)),
            )
        })
        .max_w(px(toast_width(room, false)))
        .h(px(toast_layout::CAPSULE_HEIGHT))
        .pl(px(if glyph.is_some() {
            toast_layout::CAPSULE_ICON_INSET
        } else {
            toast_layout::CAPSULE_PAD
        }))
        .pr(px(toast_layout::CAPSULE_PAD))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(toast_layout::CAPSULE_GAP))
        .text_size(px(type_size::body()))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text)
        .children(glyph)
        .child(
            div()
                .min_w_0()
                .whitespace_nowrap()
                .text_ellipsis()
                .overflow_hidden()
                .line_height(px(line_height::body()))
                .child(title.into()),
        )
}

pub fn toast_card_lines(
    p: &Palette,
    title: impl IntoElement,
    message: Option<SharedString>,
    glyph: Option<AnyElement>,
    room: Option<f32>,
    actions: Vec<AnyElement>,
    title_lines: Option<usize>,
) -> PageHoleShell<gpui::Div> {
    let two_actions = actions.len() > 1;
    toast_shell(p, radius::panel())
        .max_w(px(toast_width(room, two_actions)))
        .px(px(spacing(space::XL)))
        .py(px(spacing(space::ML)))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(spacing(space::ML)))
        .text_size(px(type_size::body()))
        .text_color(p.text)
        .children(glyph)
        .child(
            div()
                .flex_shrink(1.)
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(px(line_height::body()))
                        .when_some(title_lines, |this, lines| {
                            this.overflow_hidden().line_clamp(lines).text_ellipsis()
                        })
                        .child(title),
                )
                .when_some(message, |this, message| {
                    this.child(
                        div()
                            .text_size(px(type_size::small()))
                            .line_height(px(line_height::small()))
                            .text_color(p.text_secondary)
                            .child(message),
                    )
                }),
        )
        .when(!actions.is_empty(), |this| {
            this.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .gap(px(spacing(space::ML)))
                    .children(actions),
            )
        })
}

fn chip_base(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    p: &Palette,
) -> gpui::Stateful<gpui::Div> {
    let (hover, pressed) = (p.toolbar_hover, p.toolbar_pressed);
    div()
        .id(id.into())
        .flex_none()
        .h(px(TOAST_CHIP_HEIGHT))
        .px(px(spacing(space::M)))
        .rounded(px(capsule(TOAST_CHIP_HEIGHT)))
        .bg(p.url_pill)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(spacing(space::XS)))
        .text_size(px(type_size::small()))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text)
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .child(title.into())
}

pub fn chip_button(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    p: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let handler: ClickHandler = Rc::new(on_click);
    chip_base(id, title, p).on_click(move |event, window, cx| handler(event, window, cx))
}

type PressHandler = Rc<dyn Fn(&mut Window, &mut App)>;

pub fn chip_button_focusable(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    p: &Palette,
    focus: &FocusHandle,
    tab_index: isize,
    on_press: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let handler: PressHandler = Rc::new(on_press);
    let keyed = handler.clone();
    let ring = p.accent;
    chip_base(id, title, p)
        .track_focus(focus)
        .tab_index(tab_index)
        .focus_visible(move |style| style.border(px(2.)).border_color(ring))
        .on_click(move |_, window, cx| handler(window, cx))
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if is_press_key(&event.keystroke.key) {
                cx.stop_propagation();
                keyed(window, cx);
            }
        })
}

pub fn is_press_key(key: &str) -> bool {
    matches!(key, "enter" | "space")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ToastProbe {
        p: Palette,
    }

    impl gpui::Render for ToastProbe {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            div().size_full().p(px(40.)).child(toast_card(
                &self.p,
                "Copied Current URL",
                None,
                Some(Icon::Link),
                None,
                Vec::new(),
            ))
        }
    }

    #[gpui::test]
    fn a_toast_paints_its_fill_and_border_over_its_material_in_light_and_dark(
        cx: &mut gpui::TestAppContext,
    ) {
        use ardia_state::BrowserState;
        use ardia_state::persistence::session::{LoadOptions, SessionData};
        let state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0);
        for appearance in [gpui::WindowAppearance::Dark, gpui::WindowAppearance::Light] {
            let mut p = crate::look::Look::new(&state, "missing", appearance).p;
            p.glass = false;
            let window = cx.add_window(move |_, _| ToastProbe { p });
            gpui::VisualTestContext::from_window(window.into(), cx)
                .set_composites_visual_effects(true);
            let (material, fill, border, edges) = cx
                .update_window(window.into(), |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                    let scale = window.scale_factor();
                    let scene = window.rendered_scene();
                    let mut edges: Vec<[f32; 7]> = scene
                        .quads
                        .iter()
                        .filter(|quad| quad.border_color == p.popover_border)
                        .map(|quad| {
                            let widths = quad.border_widths;
                            let radii = quad.corner_radii;
                            let b = quad.bounds;
                            [
                                widths.top.0.max(widths.left.0) / scale,
                                widths.top.0.min(widths.right.0).min(widths.bottom.0) / scale,
                                radii.top_left.0.min(radii.bottom_right.0) / scale,
                                b.origin.x.0,
                                b.origin.y.0,
                                b.size.width.0,
                                b.size.height.0,
                            ]
                        })
                        .collect();
                    edges.dedup();
                    let edges: Vec<(f32, f32, f32)> =
                        edges.iter().map(|e| (e[0], e[1], e[2])).collect();
                    let material = scene
                        .visual_effect_regions
                        .first()
                        .map(|region| region.order)
                        .expect("the toast's material");
                    let fill = scene
                        .quads
                        .iter()
                        .filter(|quad| quad.background.as_solid() == Some(p.toast_fill))
                        .map(|quad| quad.order)
                        .max()
                        .expect("the toast's fill");
                    let border = scene
                        .quads
                        .iter()
                        .filter(|quad| quad.border_color == p.popover_border)
                        .map(|quad| quad.order)
                        .max()
                        .expect("the toast's border");
                    (material, fill, border, edges)
                })
                .expect("the probe window is open");
            assert!(
                fill > material && border > material,
                "{appearance:?}: the toast's tint and edge sit on its blur (material {material}, fill {fill}, border {border})"
            );
            assert_eq!(
                edges,
                vec![(HAIRLINE, HAIRLINE, radius::panel())],
                "{appearance:?}: one even hairline at the panel radius, as the old Panel drew it, never a second edge thickening the corners"
            );

            p.glass = true;
            let glass_window = cx.add_window(move |_, _| ToastProbe { p });
            gpui::VisualTestContext::from_window(glass_window.into(), cx)
                .set_composites_liquid_glass(true);
            let glass_tint = cx
                .update_window(glass_window.into(), |_, window, cx| {
                    window.set_background_appearance(gpui::WindowBackgroundAppearance::LiquidGlass);
                    window.refresh();
                    window.draw(cx).clear(cx);
                    window
                        .rendered_scene()
                        .liquid_glass_regions
                        .first()
                        .map(|region| region.tint)
                })
                .expect("the glass probe window is open");
            assert_eq!(
                glass_tint,
                Some(Some(gpui::Rgba::from(p.glass_panel_tint))),
                "{appearance:?}: liquid glass toast uses the theme's glass panel tint"
            );
        }
    }

    #[test]
    fn toasts_fit_the_room_left_by_the_edges() {
        assert_eq!(toast_width(None, false), 420.);
        assert_eq!(toast_width(None, true), 600.);
        assert_eq!(toast_width(Some(300.), false), 276.);
        assert_eq!(toast_width(Some(1000.), true), 600.);
        assert_eq!(toast_width(Some(10.), false), 0.);
    }

    #[test]
    fn animated_dialogs_always_close_from_the_backdrop() {
        assert!(dialog_backdrop_closes(true, false));
        assert!(!dialog_backdrop_closes(false, false));
        assert!(dialog_backdrop_closes(false, true));
    }

    #[test]
    fn dialogs_grow_from_ninety_six_percent_as_they_fade_in() {
        assert_eq!(dialog_scale(0.0), 0.96);
        assert!((dialog_scale(0.5) - 0.98).abs() < 1e-6);
        assert_eq!(dialog_scale(1.0), 1.0);
    }
}
