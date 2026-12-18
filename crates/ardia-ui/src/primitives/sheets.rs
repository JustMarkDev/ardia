use std::rc::Rc;

use crate::scale::px;
use gpui::{
    AnyElement, App, ElementId, FocusHandle, FontWeight, Hsla, IntoElement, KeyDownEvent,
    ParentElement, RenderOnce, SharedString, Styled, Window, div, prelude::*,
};
use smallvec::SmallVec;

use crate::content::web_slot::{PageHoleShell, page_hole_shell};
use crate::look::Palette;
use crate::primitives::controls::theme_backdrop_layer;
use crate::primitives::presence::{Showing, inert};
use crate::primitives::tokens::{
    HAIRLINE, ShadowLevel, SheetSize, line_height, radius, shadow, shadows, space, spacing,
    type_size,
};

pub const WINDOW_DRAG_HEIGHT: f32 = ardia_theme::layout::lights::SETTINGS_CENTER[1]
    + crate::primitives::theme_bridge::TRAFFIC_LIGHT_BUTTON;

pub fn window_scroll_body(
    id: &'static str,
    inset: f32,
    scroll: &gpui::ScrollHandle,
    canvas: Hsla,
    high_contrast: bool,
    body: impl IntoElement,
) -> gpui::Div {
    let viewport = div()
        .id(id)
        .debug_selector(move || id.into())
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .px(px(inset))
        .pt(px(space::S))
        .pb(px(space::XXL))
        .child(body);
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(crate::sidebar::header::frame_window_drag(
            div().flex_none().h(px(WINDOW_DRAG_HEIGHT)),
        ))
        .child(super::edge_fade::scroll_edges(
            viewport,
            scroll,
            px(space::XL),
            px(space::XL),
            canvas,
            high_contrast,
        ))
}

pub const DIALOG_REST_SCALE: f32 = 0.96;

pub fn dialog_scale(appear: f32) -> f32 {
    DIALOG_REST_SCALE + (1.0 - DIALOG_REST_SCALE) * appear
}

pub fn panel_surface(p: &Palette, corner: f32, level: ShadowLevel) -> PageHoleShell<gpui::Div> {
    page_hole_shell(
        if p.glass {
            crate::primitives::glass::sheet_shell(corner, p.glass_panel_tint)
        } else {
            div()
                .relative()
                .rounded(px(corner))
                .bg(p.theme_panel)
                .border(px(HAIRLINE))
                .border_color(p.panel_border)
                .shadow(shadows(&level, p.dark))
                .child(theme_backdrop_layer(corner, HAIRLINE, p))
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
    showing: Showing,
    max_height: Option<gpui::Length>,
    backdrop_closes: bool,
    focus: Option<FocusHandle>,
    selector: Option<&'static str>,
    p: Palette,
    on_dismiss: Option<DismissHandler>,
    on_submit: Option<DismissHandler>,
    children: SmallVec<[AnyElement; 4]>,
}

impl Dialog {
    pub(crate) fn backdrop(
        id: impl Into<ElementId>,
        fill: gpui::Hsla,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .absolute()
            .inset_0()
            .bg(fill)
            .child(crate::content::web_slot::page_cover())
    }

    pub fn new(id: impl Into<ElementId>, width: SheetSize, p: &Palette) -> Self {
        Dialog {
            id: id.into(),
            width: width.width(),
            pad: spacing(space::XXL),
            showing: Showing::SETTLED,
            max_height: None,
            backdrop_closes: true,
            focus: None,
            selector: None,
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

    pub fn showing(mut self, showing: Showing) -> Self {
        self.showing = showing;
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

    pub fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    pub fn selector(mut self, selector: &'static str) -> Self {
        self.selector = Some(selector);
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

impl RenderOnce for Dialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = self.p;
        let appear = self.showing.shown;
        let leaving = self.showing.leaving;
        let dismiss = self.on_dismiss.clone().filter(|_| !leaving);
        let focus = (!leaving).then(|| {
            sheet_focus_with_escape(
                &self.id,
                self.focus.as_ref(),
                dismiss.clone().map(SheetEscape::WhenUnfocused),
                window,
                cx,
            )
        });
        let closes = self.backdrop_closes;
        let action_dismiss = dismiss.clone();
        let key_dismiss = dismiss.clone();
        let submit = self.on_submit.filter(|_| !leaving);
        let key_focus = focus.clone();
        let surface = panel_surface(&p, radius::sheet(), shadow::DIALOG)
            .id(ElementId::NamedChild(
                std::sync::Arc::new(self.id.clone()),
                "surface".into(),
            ))
            .when_some(self.selector, |this, selector| {
                this.debug_selector(move || selector.into())
            })
            .occlude()
            .w(px(self.width))
            .when_some(self.max_height, |this, max| this.max_h(max))
            .p(px(self.pad))
            .flex()
            .flex_col()
            .text_color(p.text)
            .text_size(px(type_size::body()))
            .opacity(appear)
            .when(appear < 1.0, |this| {
                this.opacity_group().scale(dialog_scale(appear))
            })
            .when_some(focus.as_ref(), |this, focus| this.track_focus(focus))
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                window.prevent_default()
            })
            .when_some(action_dismiss, |this, dismiss| {
                this.on_action(move |_: &crate::keybindings::Dismiss, window, cx| {
                    dismiss(window, cx)
                })
            })
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => {
                        if let Some(dismiss) = &key_dismiss {
                            cx.stop_propagation();
                            dismiss(window, cx);
                        }
                    }
                    "enter" if key_focus.as_ref().is_some_and(|f| f.is_focused(window)) => {
                        if let Some(submit) = &submit {
                            cx.stop_propagation();
                            submit(window, cx);
                        }
                    }
                    _ => {}
                }
            })
            .children(self.children);
        let layer = Self::layer(self.id)
            .child(
                Self::backdrop("dialog-backdrop", p.scrim.opacity(appear))
                    .when_some(dismiss.filter(|_| closes), |this, dismiss| {
                        this.on_click(move |_, window, cx| dismiss(window, cx))
                    }),
            )
            .child(surface);
        if leaving {
            inert(layer)
        } else {
            layer.into_any_element()
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::icons::Icon;
    use crate::primitives::toasts::{toast_card, toast_width};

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
            let (material, layers_match, border, edges) = cx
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
                    let region = scene
                        .visual_effect_regions
                        .first()
                        .expect("the toast's material");
                    let layers_match = region.material == p.theme_backdrop.material
                        && region.layers.as_deref() == Some(&p.theme_backdrop.layers);
                    let material = region.order;
                    let border = scene
                        .quads
                        .iter()
                        .filter(|quad| quad.border_color == p.popover_border)
                        .map(|quad| quad.order)
                        .max()
                        .expect("the toast's border");
                    (material, layers_match, border, edges)
                })
                .expect("the probe window is open");
            assert!(
                layers_match && border > material,
                "{appearance:?}: the toast uses the profile theme backdrop under its edge (layers_match {layers_match}, material {material}, border {border})"
            );
            assert_eq!(
                edges,
                vec![(HAIRLINE, HAIRLINE, radius::card())],
                "{appearance:?}: one even hairline at the panel radius, as the old Panel drew it, never a second edge thickening the corners"
            );

            p.glass = true;
            p.glass_panel_tint.a = 0.575;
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
                "{appearance:?}: liquid glass toast keeps the theme's glass panel tint and its alpha"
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
    fn dialogs_grow_from_ninety_six_percent_as_they_fade_in() {
        assert_eq!(dialog_scale(0.0), 0.96);
        assert!((dialog_scale(0.5) - 0.98).abs() < 1e-6);
        assert_eq!(dialog_scale(1.0), 1.0);
    }
}
