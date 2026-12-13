use super::*;

use crate::onboarding::intro_window::{LandingFrame, LandingTarget};
use crate::onboarding::parts::{COLUMN, MOCK_ASPECT, MOCK_MAX_WIDTH, PANE_MARGIN, PANE_PAD};

struct SourcePage {
    body: AnyElement,
    height: f32,
    opacity: f32,
    target: LandingTarget,
}

pub(in crate::onboarding) struct PreviewFrame {
    pub(super) browser: Geo,
    pub pins: pins::PinFrame,
    source: Option<SourcePage>,
    pub width: f32,
    pub height: f32,
    pub new_tab: f32,
    pub dim: f32,
    offset: f32,
}

impl PreviewFrame {
    pub fn in_window(window: &gpui::Window) -> Self {
        let size = window.viewport_size();
        let room_w =
            f32::from(size.width) / crate::scale::current() - COLUMN - PANE_MARGIN - PANE_PAD * 2.;
        let room_h =
            f32::from(size.height) / crate::scale::current() - (PANE_MARGIN + PANE_PAD) * 2.;
        let width = MOCK_MAX_WIDTH.min(room_w).min(room_h * MOCK_ASPECT).max(0.);
        Self::new(width, width / MOCK_ASPECT)
    }

    pub fn total_width(&self) -> f32 {
        self.width + INSET_X * 2.
    }

    pub fn new(width: f32, height: f32) -> Self {
        let w = (width - INSET_X * 2.0).max(1.0);
        let h = (height - INSET_TOP - INSET_BOTTOM).max(1.0);
        let browser = Geo::of(w, h);
        Self {
            browser,
            pins: Default::default(),
            source: None,
            width: w,
            height: h,
            new_tab: 0.0,
            dim: 0.0,
            offset: (INSET_TOP - INSET_BOTTOM) * 0.5,
        }
    }

    pub fn show_source(
        &mut self,
        (body, height): (AnyElement, f32),
        opacity: f32,
        target: LandingTarget,
    ) {
        self.source = Some(SourcePage {
            body,
            height,
            opacity,
            target,
        });
    }

    pub(super) fn browser_content(
        &self,
        k: Kit,
        motion: &Values,
        inset: f32,
        accent: RgbaColor,
    ) -> AnyElement {
        if self.source.as_ref().is_some_and(|page| page.opacity == 1.) {
            return fill().into_any_element();
        }
        let slots = |active| self.pins.slots(k, motion, active);
        let welcome = || {
            window_state(
                k,
                &Values {
                    site: 0.0,
                    ..*motion
                },
                inset,
                Slots {
                    welcome: Some(nearest_preset(accent)),
                    crumb: Some(None),
                    ..slots(BLANK)
                },
            )
        };
        if self.new_tab == 1.0 {
            return welcome();
        }
        let regular = window_state(k, motion, inset, slots(tab(0)));
        if self.new_tab == 0.0 {
            return regular;
        }
        fill()
            .child(regular)
            .child(fading_layer(self.new_tab).child(welcome()))
            .into_any_element()
    }

    pub(super) fn compose(self, k: Kit, browser: Div) -> AnyElement {
        let edge = RgbaColor::hexa(if k.look.dark { 0xFFFFFF2E } else { 0x0000002A });
        let radius = px((DEFAULT_WINDOW_CORNER_RADIUS * k.g.s - FRAME_BORDER).max(0.0));
        let source = self.source.map(
            |SourcePage {
                 body,
                 height,
                 opacity,
                 target,
             }| {
                let s = k.g.s;
                let top = STRIP_H * s;
                let inset = CARD_INSET * s;
                let fit = ((self.width - 4. * inset) / crate::onboarding::source::ROW_WIDTH)
                    .min((self.height - top - 3. * inset) / height)
                    .clamp(0.01, 1.);
                let tint = k.look.tint.map(c);
                let scale = s * crate::scale::current();
                fading_layer(opacity)
                    .child(backdrop(k, DEFAULT_WINDOW_CORNER_RADIUS))
                    .child(
                        fill()
                            .debug_selector(|| "onboarding-import-page".into())
                            .top(px(top))
                            .left(px(inset))
                            .right(px(inset))
                            .bottom(px(inset))
                            .rounded(px(card_radius(CARD_INSET) * s))
                            .bg(c(k.look.page))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(div().flex_none().scale(fit).child(body)),
                    )
                    .child(
                        gpui::canvas(
                            move |mut bounds, window, _| {
                                bounds.origin += window.bounds().origin;
                                target.set(Some(LandingFrame {
                                    bounds,
                                    scale,
                                    tint,
                                }));
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
            },
        );
        let content = fill()
            .rounded(radius)
            .overflow_hidden()
            .child(browser)
            .children(source)
            .when(k.external_lights, |el| {
                el.child(frame_lights(k.g.s * crate::scale::current()))
            })
            .when(self.dim > 0., |el| {
                el.child(fill().rounded(radius).bg(c(RgbaColor::black(self.dim))))
            });
        div()
            .relative()
            .flex_none()
            .w(px(self.width))
            .h(px(self.height))
            .child(
                window_frame(k, edge, DEFAULT_WINDOW_CORNER_RADIUS)
                    .top(px(self.offset))
                    .left_0()
                    .size_full()
                    .child(content),
            )
            .into_any_element()
    }
}

pub(super) fn page_corners(inset: f32, layout: f32) -> gpui::Corners<f32> {
    if inset > 0.0 {
        return gpui::Corners::all(card_radius(inset));
    }
    let radius = DEFAULT_WINDOW_CORNER_RADIUS;
    gpui::Corners {
        top_left: 0.,
        top_right: (radius - layout * STRIP_H).max(0.),
        bottom_right: radius,
        bottom_left: (radius - (1. - layout) * SIDEBAR_W).max(0.),
    }
}

impl Kit<'_> {
    pub(super) fn page_border(self, el: Div) -> Div {
        let r = self.page_corners.map(|radius| px(radius * self.g.s));
        el.rounded_tl(r.top_left)
            .rounded_tr(r.top_right)
            .rounded_bl(r.bottom_left)
            .rounded_br(r.bottom_right)
    }

    pub(super) fn inner_corners(self) -> gpui::Corners<f32> {
        self.page_corners
            .map(|radius| (radius * self.g.s - FRAME_BORDER).max(0.))
    }

    pub(super) fn toolbar_corners(self, el: Div) -> Div {
        let r = self.inner_corners();
        el.rounded_tl(px(r.top_left)).rounded_tr(px(r.top_right))
    }

    pub(super) fn page_header(self, el: Div) -> Div {
        let r = self.inner_corners();
        let top = self.toolbar_height * self.g.s;
        el.rounded_tl(px((r.top_left - top).max(0.)))
            .rounded_tr(px((r.top_right - top).max(0.)))
    }

    pub(super) fn page_fill(self, top: f32, color: RgbaColor) -> Div {
        let r = self.inner_corners();
        self.page_header(fill())
            .top(px(top * self.g.s))
            .rounded_bl(px(r.bottom_left))
            .rounded_br(px(r.bottom_right))
            .bg(c(color))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flush_pages_follow_only_the_window_corners_they_touch() {
        let radius = DEFAULT_WINDOW_CORNER_RADIUS;
        let top = page_corners(0., 1.);
        assert_eq!(
            (
                top.top_left,
                top.top_right,
                top.bottom_left,
                top.bottom_right
            ),
            (0., 0., radius, radius)
        );
        let side = page_corners(0., 0.);
        assert_eq!(
            (
                side.top_left,
                side.top_right,
                side.bottom_left,
                side.bottom_right
            ),
            (0., radius, 0., radius)
        );
        for step in 0..=100 {
            let t = step as f32 / 100.;
            let corners = page_corners(0., t);
            assert_eq!(corners.bottom_right, radius);
            assert!(corners.bottom_left + (1. - t) * SIDEBAR_W >= radius);
            assert!(corners.top_right + t * STRIP_H >= radius);
            assert_eq!(
                page_corners(CARD_INSET, t),
                gpui::Corners::all(card_radius(CARD_INSET))
            );
        }
    }

    #[test]
    fn browser_insets_stay_fixed_at_different_preview_sizes() {
        for (w, h) in [(760.0, 536.0), (420.0, 300.0)] {
            let frame = PreviewFrame::new(w, h);
            assert_eq!(
                (frame.width, frame.height, frame.offset),
                (w - 16., h - 18., -4.)
            );
        }
    }
}
