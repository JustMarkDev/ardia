use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use ardia_state::settings::PeekButtons;
use ardia_state::tabs::Tab;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Div, Element, ElementId, GlobalElementId, Hsla,
    InspectorElementId, IntoElement, LayoutId, MouseButton, ParentElement, Pixels, Point,
    SharedString, Style, Styled, Window, div, prelude::*,
};

use crate::content::peek_overlay::{PEEK_BAR, SIDE_GAP, buttons, peek_label};
use crate::little_ardia::small_chrome::{
    SMALL_BAR_BUTTON, SMALL_BAR_GAP, SMALL_FIELD_GAP, SMALL_FIELD_HEIGHT, SMALL_INSET,
    SMALL_WINDOW_RADIUS, buttons_width, page_label, shaped_small_button, small_button,
    small_window_frame,
};
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::shadow;
use crate::primitives::theme_bridge::{hsla, rgba, themed_fill, vibrancy_under};
use crate::scale::px;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;

pub const SNAPSHOT_MARGIN: f32 = 2.0 * crate::content::peek_overlay::SIDE_ROOM;

#[derive(Clone, Copy, Debug)]
pub struct CardLook {
    pub at: Rect,
    pub scale: f32,
    pub alpha: f32,
    pub live: bool,
    pub page_above: bool,
}

fn color((white, alpha): (f32, f32)) -> Hsla {
    hsla(ardia_theme::RgbaColor::gray(white).with_alpha(alpha))
}

pub fn card_chrome(c: &Chrome, tab: &Tab, card: Rect, look: CardLook) -> gpui::Stateful<Div> {
    let p = c.p;
    let frame = small_window_frame(p.dark);
    let vibrancy = vibrancy_under(p.dark);
    let fill = themed_fill(&c.look.treatment, [card.w, card.h], vibrancy);
    let tint: Hsla = rgba(c.look.treatment.base_tint).into();
    let bar_buttons = if c.state.settings.peek_buttons == PeekButtons::Top {
        buttons(c, tab).len()
    } else {
        0
    };
    let field_right = SMALL_INSET + buttons_width(bar_buttons) + SMALL_FIELD_GAP;
    let label = SharedString::from(peek_label(tab));
    let shown = look.alpha >= crate::content::peek_overlay::LEAST_SHOWN_OPACITY;
    let id = if look.live {
        "peek-card"
    } else {
        "peek-card-shot"
    };
    div()
        .id(id)
        .when(look.live, |this| this.debug_selector(|| "peek-card".into()))
        .absolute()
        .left(px(look.at.x))
        .top(px(look.at.y))
        .w(px(card.w))
        .h(px(card.h))
        .when((look.scale - 1.0).abs() > 1e-4, |this| {
            this.scale(look.scale)
        })
        .opacity(look.alpha.clamp(0.0, 1.0))
        .rounded(px(SMALL_WINDOW_RADIUS))
        .when(look.live && shown, |this| {
            this.occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        })
        .when(look.live && shown && look.page_above, |this| {
            this.child(crate::content::web_slot::page_hole(SMALL_WINDOW_RADIUS))
        })
        .shadow(vec![shadow(
            hsla(ardia_theme::tokens::SHADE).opacity(frame.shadow_opacity),
            frame.shadow_y,
            frame.shadow_radius,
        )])
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(SMALL_WINDOW_RADIUS))
                .overflow_hidden()
                .bg(vibrancy)
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(SMALL_WINDOW_RADIUS))
                        .bg(tint),
                )
                .children(fill.layers.iter().map(|layer| {
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(SMALL_WINDOW_RADIUS))
                        .bg(layer.background())
                }))
                .child(
                    div()
                        .id("peek-bar")
                        .when(look.live, |this| this.debug_selector(|| "peek-bar".into()))
                        .absolute()
                        .left_0()
                        .top_0()
                        .w_full()
                        .h(px(PEEK_BAR))
                        .child(
                            div()
                                .id("peek-label")
                                .when(look.live, |this| {
                                    this.a11y(crate::primitives::a11y::Role::Group, {
                                        let host =
                                            crate::content::toolbar::page_host_label(&tab.url);
                                        if host.is_empty() {
                                            "Peek".to_owned()
                                        } else {
                                            format!("Peek: {host}")
                                        }
                                    })
                                    .tooltip(crate::primitives::controls::tooltip(label, p))
                                })
                                .absolute()
                                .left(px(SMALL_INSET))
                                .right(px(field_right))
                                .top(px((PEEK_BAR - SMALL_FIELD_HEIGHT) / 2.0))
                                .h(px(SMALL_FIELD_HEIGHT))
                                .child(page_label(c, tab, false)),
                        )
                        .when(bar_buttons > 0, |this| {
                            this.child(
                                div()
                                    .absolute()
                                    .right(px(SMALL_INSET))
                                    .top(px((PEEK_BAR - SMALL_BAR_BUTTON) / 2.0))
                                    .flex()
                                    .gap(px(SMALL_BAR_GAP))
                                    .children(
                                        buttons(c, tab)
                                            .into_iter()
                                            .map(|button| small_button(c, button)),
                                    ),
                            )
                        }),
                ),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(SMALL_WINDOW_RADIUS))
                .border(px(0.5))
                .border_color(color(frame.inner_rim)),
        )
        .child(
            div()
                .absolute()
                .left(px(-0.5))
                .top(px(-0.5))
                .right(px(-0.5))
                .bottom(px(-0.5))
                .rounded(px(SMALL_WINDOW_RADIUS + 0.5))
                .border(px(0.5))
                .border_color(color(frame.outer_rim)),
        )
}

pub struct SideLook {
    pub alpha: f32,
    pub live: bool,
    pub pressable: bool,
    pub page_above: bool,
}

pub fn side_buttons(
    c: &Chrome,
    tab: &Tab,
    card: Rect,
    look: SideLook,
) -> Option<gpui::Stateful<Div>> {
    let placement = c.state.settings.peek_buttons;
    (placement != PeekButtons::Top).then(|| {
        let left = if placement == PeekButtons::Left {
            card.x - SIDE_GAP - SMALL_BAR_BUTTON
        } else {
            card.right() + SIDE_GAP
        };
        div()
            .id(if look.live {
                "peek-side-buttons"
            } else {
                "peek-side-buttons-shot"
            })
            .when(look.live, |this| {
                this.debug_selector(|| "peek-side-buttons".into())
            })
            .absolute()
            .left(px(left))
            .top(px(card.y + (PEEK_BAR - SMALL_BAR_BUTTON) / 2.0))
            .flex()
            .flex_col()
            .gap(px(SIDE_GAP))
            .opacity(look.alpha.clamp(0.0, 1.0))
            .when(look.live && look.pressable, |this| {
                this.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            })
            .children(buttons(c, tab).into_iter().rev().map(|button| {
                crate::primitives::controls::floating_plate(SMALL_BAR_BUTTON, c.p)
                    .child(shaped_small_button(c, button, SMALL_BAR_BUTTON / 2.0))
                    .when(look.live && look.pressable && look.page_above, |this| {
                        this.child(crate::content::web_slot::page_hole(SMALL_BAR_BUTTON / 2.0))
                    })
            }))
    })
}

#[derive(Clone, Debug, Default)]
pub struct ChromeShot {
    pub key: u64,
    pub tab: String,
    pub image: Option<Arc<image::RgbaImage>>,
    pub bounds: Rect,
}

pub type ShotSink = Rc<RefCell<ChromeShot>>;

impl ChromeShot {
    pub fn rides_for(&self, tab: &Tab) -> bool {
        self.image.is_some() && self.tab == tab.id.as_str()
    }
}

pub const SHOT_SETTLE: f64 = 0.25;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShotNeed {
    pub key: Option<u64>,
    pub shot: u64,
    pub has_image: bool,
    pub warping: bool,
    pub opening: bool,
    pub steady_for: f64,
}

impl ShotNeed {
    fn fresh(&self) -> bool {
        self.key == Some(self.shot)
    }

    pub fn rides(&self) -> bool {
        self.has_image && self.fresh()
    }

    pub fn ready(&self) -> bool {
        self.key.is_none() || self.fresh()
    }

    pub fn wanted(&self) -> Option<u64> {
        self.key.filter(|_| {
            !self.fresh()
                && (!self.has_image
                    || self.opening
                    || (!self.warping && self.steady_for >= SHOT_SETTLE))
        })
    }

    pub fn settling(&self) -> bool {
        self.key.is_some() && !self.fresh() && self.wanted().is_none() && !self.warping
    }
}

pub fn appearance_key(treatment: &ardia_theme::profile_theme::WindowTreatment, dark: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    format!("{treatment:?}{dark}").hash(&mut hasher);
    hasher.finish()
}

pub fn shot_key(tab: &Tab, crop: Rect, appearance: u64, buttons: PeekButtons, scale: f32) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    tab.id.as_str().hash(&mut hasher);
    tab.url.hash(&mut hasher);
    tab.title.hash(&mut hasher);
    tab.favicon.hash(&mut hasher);
    tab.live.loading.hash(&mut hasher);
    format!("{:?}{buttons:?}", tab.live.security).hash(&mut hasher);
    appearance.hash(&mut hasher);
    [crop.x, crop.y, crop.w, crop.h, scale]
        .map(f32::to_bits)
        .hash(&mut hasher);
    hasher.finish()
}

pub fn snapshot_crop(area: Rect, card: Rect) -> Rect {
    Rect::new(
        area.x + card.x - SNAPSHOT_MARGIN,
        area.y + card.y - SNAPSHOT_MARGIN,
        card.w + 2.0 * SNAPSHOT_MARGIN,
        card.h + 2.0 * SNAPSHOT_MARGIN,
    )
}

pub struct ChromeSnapshot {
    element: Option<AnyElement>,
    area: Rect,
    crop: Rect,
    sink: ShotSink,
    key: u64,
    tab: String,
}

impl ChromeSnapshot {
    pub fn new(c: &Chrome, tab: &Tab, card: Rect, sink: ShotSink, key: u64) -> Self {
        let area = c.layout.card;
        let copy = div()
            .w(px(area.w))
            .h(px(area.h))
            .child(card_chrome(
                c,
                tab,
                card,
                CardLook {
                    at: card,
                    scale: 1.0,
                    alpha: 1.0,
                    live: false,
                    page_above: false,
                },
            ))
            .children(side_buttons(
                c,
                tab,
                card,
                SideLook {
                    alpha: 1.0,
                    live: false,
                    pressable: false,
                    page_above: false,
                },
            ));
        ChromeSnapshot {
            element: Some(copy.into_any_element()),
            area,
            crop: snapshot_crop(area, card),
            sink,
            key,
            tab: tab.id.as_str().to_owned(),
        }
    }
}

fn window_bounds(window: &Window) -> Bounds<Pixels> {
    Bounds::new(Point::default(), window.viewport_size())
}

fn bounds_of(r: Rect) -> Bounds<Pixels> {
    Bounds::new(gpui::point(px(r.x), px(r.y)), gpui::size(px(r.w), px(r.h)))
}

impl Element for ChromeSnapshot {
    type RequestLayoutState = ();
    type PrepaintState = bool;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            position: gpui::Position::Absolute,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let Some(element) = self.element.as_mut() else {
            return false;
        };
        let area = bounds_of(self.area);
        element.layout_as_root(area.size.map(AvailableSpace::Definite), window, cx);
        let whole = window_bounds(window);
        window.prepaint_inert_for_snapshot(whole, |window| {
            element.prepaint_at(area.origin, window, cx);
        });
        true
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepared: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(mut element) = self.element.take().filter(|_| *prepared) else {
            return;
        };
        let whole = window_bounds(window);
        let snapshot = window.capture_scene_snapshot(whole, |window| element.paint(window, cx));
        let image = window
            .render_scene_snapshot_to_image(&snapshot, bounds_of(self.crop))
            .ok()
            .filter(|image| image.width() > 0 && image.height() > 0)
            .map(Arc::new);
        *self.sink.borrow_mut() = ChromeShot {
            key: self.key,
            tab: self.tab.clone(),
            image,
            bounds: self.crop,
        };
        window.request_animation_frame();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn need(
        key: Option<u64>,
        shot: u64,
        has_image: bool,
        warping: bool,
        steady_for: f64,
    ) -> ShotNeed {
        ShotNeed {
            key,
            shot,
            has_image,
            warping,
            opening: false,
            steady_for,
        }
    }

    #[test]
    fn a_new_peek_waits_for_its_first_shot_then_rides_it() {
        let first = need(Some(7), 0, false, false, 0.0);
        assert_eq!(first.wanted(), Some(7));
        assert!(!first.ready() && !first.rides());
        let shot = need(Some(7), 7, true, false, 0.0);
        assert!(shot.ready() && shot.rides());
        assert_eq!(shot.wanted(), None);
        let failed = need(Some(7), 7, false, false, 0.0);
        assert!(
            failed.ready() && !failed.rides(),
            "a shot that can't draw opens without it"
        );
        assert!(need(None, 0, false, false, 0.0).ready());
        let loaded_before_open = ShotNeed {
            opening: true,
            ..need(Some(8), 7, true, false, 0.0)
        };
        assert!(
            !loaded_before_open.ready(),
            "a stale sheet never opens a Peek"
        );
        assert!(!loaded_before_open.rides());
        assert_eq!(
            loaded_before_open.wanted(),
            Some(8),
            "an opening Peek redraws at once"
        );
    }

    #[test]
    fn a_changed_card_is_never_redrawn_mid_warp_and_only_once_it_settles() {
        for steady_for in [0.0, 1.0, 10.0] {
            let mid = need(Some(8), 7, true, true, steady_for);
            assert_eq!(mid.wanted(), None, "redrawn mid warp after {steady_for}");
            assert!(!mid.settling());
        }
        let fresh_change = need(Some(8), 7, true, false, 0.1);
        assert_eq!(fresh_change.wanted(), None);
        assert!(fresh_change.settling());
        assert!(!fresh_change.rides(), "a stale shot never starts a ride");
        let settled = need(Some(8), 7, true, false, SHOT_SETTLE);
        assert_eq!(settled.wanted(), Some(8));
        assert!(!settled.settling());
    }

    #[test]
    fn a_toolbar_that_changes_height_redraws_the_sheet_for_the_new_card() {
        use crate::content::peek_motion::{StageInput, stage_geometry};
        use ardia_state::{ProfileId, TabId, WindowId};
        let tab = Tab::new(
            TabId::new("p"),
            WindowId::new("w"),
            ProfileId::default_profile(),
            "https://example.org/",
            0,
        );
        let area = Rect::new(240.0, 0.0, 1200.0, 800.0);
        let key = |page_top: f32| {
            let card = stage_geometry(StageInput {
                width: area.w,
                height: area.h,
                page_top,
                inset: 9.0,
                radius: 10.0,
                buttons: PeekButtons::Top,
                from: None,
                at_tab_size: false,
            })
            .card;
            (
                card,
                shot_key(&tab, snapshot_crop(area, card), 0, PeekButtons::Top, 2.0),
            )
        };
        let (with_toolbar, shot) = key(40.0);
        let (without_toolbar, now) = key(0.0);
        assert_ne!(
            with_toolbar, without_toolbar,
            "the card follows the toolbar"
        );
        assert_ne!(shot, now, "the sheet is keyed by the card it draws");
        let stale = ShotNeed {
            key: Some(now),
            shot,
            has_image: true,
            warping: false,
            opening: false,
            steady_for: SHOT_SETTLE,
        };
        assert!(!stale.rides(), "an old-sized sheet never rides a close");
        assert_eq!(stale.wanted(), Some(now));
    }

    #[test]
    fn a_new_profile_theme_redraws_the_sheet_before_the_next_close() {
        use ardia_state::{ProfileId, TabId, WindowId};
        use ardia_theme::RgbaColor;
        use ardia_theme::profile_theme::{VibrancyMaterial, WindowTreatment};
        let tab = Tab::new(
            TabId::new("p"),
            WindowId::new("w"),
            ProfileId::default_profile(),
            "https://example.org/",
            0,
        );
        let tinted = |tint: f32| WindowTreatment {
            dark: false,
            material: VibrancyMaterial::HudWindow,
            base_tint: RgbaColor::gray(tint),
            gradient: None,
            gradient_opacity: 0.0,
            custom: None,
            content_fill: RgbaColor::gray(1.0),
        };
        let crop = Rect::new(0.0, 0.0, 1200.0, 800.0);
        let key = |treatment: &WindowTreatment| {
            shot_key(
                &tab,
                crop,
                appearance_key(treatment, false),
                PeekButtons::Top,
                2.0,
            )
        };
        let (old, new) = (key(&tinted(0.2)), key(&tinted(0.8)));
        assert_eq!(old, key(&tinted(0.2)));
        assert_ne!(old, new, "the sheet is keyed by the theme it is drawn in");
        let stale = ShotNeed {
            key: Some(new),
            shot: old,
            has_image: true,
            warping: false,
            opening: false,
            steady_for: SHOT_SETTLE,
        };
        assert!(!stale.rides(), "an old-colored sheet never rides a close");
        assert_eq!(stale.wanted(), Some(new));
    }
}
