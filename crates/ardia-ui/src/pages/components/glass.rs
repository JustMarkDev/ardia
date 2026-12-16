use super::*;
use crate::primitives::a11y::Accessible;

use crate::primitives::glass::{self, GlassState};
use crate::primitives::glass_states::{
    GLASS_CONTROL_GROUP, GlassBacking, GlassStates, stateful_glass,
};
use crate::sidebar::hover_card;
use ardia_theme::layout::sidebar::PINNED_TILE_RADIUS;
use gpui::{
    AnimationExt, BackdropAppearance, BackdropGradient, BackdropGradients, SpringAnimation,
    SpringConfig, SpringPlayback, VisualEffectLayers, VisualEffectMaterial,
};

#[derive(Default)]
pub(super) struct Comparison {
    joined: bool,
}

#[derive(Clone, Copy)]
pub(super) struct GlassPreview {
    pub(super) enabled: bool,
    pub(super) native_dark: bool,
    pub(super) tint: usize,
}

impl GlassPreview {
    pub(super) fn tint_amount(self) -> f64 {
        [0., 0.5, 1.][self.tint]
    }
}

impl Gallery {
    pub(super) fn material_tools(
        &self,
        p: &Palette,
        available: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let status = if self.contrast || crate::look::system_increase_contrast() {
            "Classic · High contrast"
        } else if !available {
            "Classic · Glass unavailable"
        } else if !p.glass {
            "Classic"
        } else if window.composites_liquid_glass() {
            "Native glass"
        } else {
            "Painted fallback"
        };
        let tint = Segmented::new("gallery-tint", self.glass.tint, p)
            .option("Off", None)
            .option("50%", None)
            .option("100%", None)
            .on_select(cx.processor(|this, index: usize, _, cx| {
                this.glass.tint = index;
                cx.notify();
            }));
        row()
            .min_h(px(crate::primitives::controls::segmented_metrics::HEIGHT))
            .justify_between()
            .child(
                row()
                    .id("gallery-profile")
                    .a11y(crate::primitives::a11y::Role::RadioGroup, "Profile color")
                    .child(self.profile_swatches(cx))
                    .child(caption(p, self.profile.spec().name)),
            )
            .child(
                row()
                    .child(caption(p, status).when(!available, |label| {
                        label.debug_selector(|| "gallery-glass-fallback".into())
                    }))
                    .when(
                        p.glass
                            && matches!(
                                self.section,
                                Section::Playground | Section::Calibration | Section::Materials
                            ),
                        |row| row.child(caption(p, "Theme tint")).child(tint),
                    ),
            )
    }

    pub(super) fn glass_backdrop(&self, p: &Palette) -> impl IntoElement + use<> {
        let base = p.canvas();
        let layers = VisualEffectLayers {
            gradients: BackdropGradients {
                base: Some(BackdropGradient::new(
                    [(base.into(), 0.), (base.into(), 1.)],
                    [0., 0.],
                    [1., 1.],
                )),
                ..Default::default()
            },
            ..Default::default()
        };
        glass::vibrancy_backdrop(
            VisualEffectMaterial::Sidebar,
            "gallery-backdrop",
            self.layout.frame.radius,
            true,
            if p.dark {
                BackdropAppearance::Dark
            } else {
                BackdropAppearance::Light
            },
            layers,
            base.into(),
        )
    }

    fn comparison_background(&self, p: &Palette) -> VisualEffectLayers {
        let swatch = hsla(self.profile.spec().swatch);
        let secondary = if self.profile == ProfileColor::Blue {
            ProfileColor::Purple
        } else {
            ProfileColor::Blue
        };
        let stop =
            |color: gpui::Hsla, strength, at| (p.panel.blend(color.opacity(strength)).into(), at);
        VisualEffectLayers {
            gradients: BackdropGradients {
                base: Some(BackdropGradient::new(
                    [
                        stop(swatch, 0.80, 0.),
                        stop(swatch, 0.38, 0.47),
                        stop(hsla(secondary.spec().swatch), 0.54, 0.54),
                        stop(hsla(secondary.spec().swatch), 0.24, 1.),
                    ],
                    [0., 0.15],
                    [1., 0.85],
                )),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    pub(super) fn materials_stage(&self, id: &'static str, p: &Palette, content: Div) -> Div {
        let corner = radius::card();
        let primary = hsla(self.profile.spec().swatch);
        let warm = hsla(ProfileColor::Orange.spec().swatch);
        let cool = hsla(ProfileColor::Blue.spec().swatch);
        let layers = VisualEffectLayers {
            gradients: BackdropGradients {
                base: Some(BackdropGradient::new(
                    [
                        (p.panel.blend(primary.opacity(0.92)).into(), 0.),
                        (p.panel.blend(warm.opacity(0.78)).into(), 0.48),
                        (p.panel.blend(cool.opacity(0.88)).into(), 1.),
                    ],
                    [0., 0.],
                    [1., 1.],
                )),
                ..Default::default()
            },
            ..Default::default()
        };
        let marks = div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .rounded(px(corner))
            .child(
                div()
                    .absolute()
                    .left(px(space::L))
                    .top(px(space::M))
                    .size(px(space::HUGE * 2.))
                    .rounded_full()
                    .bg(warm.opacity(0.75)),
            )
            .child(
                div()
                    .absolute()
                    .right(px(space::XL))
                    .bottom(px(space::M))
                    .w(px(space::HUGE * 3.))
                    .h(px(space::HUGE * 1.4))
                    .rounded(px(radius::card()))
                    .bg(cool.opacity(0.75)),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_around()
                    .text_size(px(type_size::hero()))
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.on_accent.opacity(0.35))
                    .child("Aa")
                    .child("01"),
            );
        div()
            .relative()
            .overflow_hidden()
            .rounded(px(corner))
            .child(glass::vibrancy_backdrop(
                VisualEffectMaterial::Sidebar,
                id,
                corner,
                true,
                if p.dark {
                    BackdropAppearance::Dark
                } else {
                    BackdropAppearance::Light
                },
                layers,
                p.panel.into(),
            ))
            .child(marks)
            .child(content.relative().w_full().p(px(space::XL)))
    }

    pub(super) fn preview_stage(&self, id: &'static str, p: &Palette, content: Div) -> Div {
        let corner = radius::card();
        div()
            .relative()
            .rounded(px(corner))
            .child(glass::vibrancy_backdrop(
                VisualEffectMaterial::Sidebar,
                id,
                corner,
                true,
                if p.dark {
                    BackdropAppearance::Dark
                } else {
                    BackdropAppearance::Light
                },
                self.comparison_background(p),
                p.panel.into(),
            ))
            .child(content.relative().w_full().p(px(space::XXL)))
    }

    pub(super) fn toolbar_example(&self, look: &Look, cx: &Context<Self>) -> Div {
        let p = &look.p;
        let pages = ["General", "Appearance", "Privacy"];
        let navigation = crate::primitives::controls::NavigationCapsule {
            id: "gallery-navigation",
            p: *p,
            labels: ["Previous page", "Next page"],
            enabled: [self.demo_page != 0, self.demo_page + 1 < pages.len()],
            on_navigate: std::rc::Rc::new(cx.processor(move |this, index: usize, _, cx| {
                this.demo_page = if index == 0 {
                    this.demo_page.saturating_sub(1)
                } else {
                    (this.demo_page + 1).min(pages.len() - 1)
                };
                cx.notify();
            })),
        };
        let actions = row()
            .gap(px(space::S))
            .child(
                PushButton::new("toolbar-cancel", "Cancel", p)
                    .on_click(Self::activate(cx, "Cancel")),
            )
            .child(
                PushButton::new("toolbar-save", "Save", p)
                    .kind(crate::primitives::controls::ButtonKind::Primary)
                    .on_click(Self::activate(cx, "Save")),
            );
        stack()
            .child(
                row().justify_between().child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Floating navigation"),
                ),
            )
            .child(
                self.preview_stage(
                    "gallery-navigation-backdrop",
                    p,
                    row()
                        .child(div().flex_1().flex().child(navigation))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child(pages[self.demo_page]),
                        )
                        .child(div().flex_1().flex().justify_end().child(actions)),
                ),
            )
    }

    pub(super) fn glass_comparison(&self, look: &Look, cx: &Context<Self>) -> Div {
        let p = &look.p;
        let radius = PINNED_TILE_RADIUS;
        let tint = glass::control_glass_tint(&look.theme, GlassState::Rest, look.glass_tint);
        let backdrop = self.comparison_background(p);
        let (label, glyph) = if self.sidebar.pinned(0) {
            ("Unpin tab", Icon::PinSlash)
        } else {
            ("Pin tab", Icon::Pin)
        };
        let examples = [
            ("AppKit", "Clear · Untinted", glass::glass_reference(radius)),
            (
                "Unscaled",
                "Clear · Full strength",
                glass::clear_glass_plate(
                    None,
                    radius,
                    1.,
                    crate::primitives::theme_bridge::rgba(tint),
                ),
            ),
            (
                "Ardia",
                "Clear · 50% strength",
                stateful_glass(look, radius, GlassStates::TILE, GlassBacking::Native)
                    .into_any_element(),
            ),
        ];
        let samples =
            row()
                .items_start()
                .children(examples.into_iter().map(|(name, detail, layer)| {
                    let button = crate::primitives::controls::PushButton::surface(
                        name,
                        format!("{label} · {name}"),
                        cx.listener(move |this, _, _, cx| {
                            this.sidebar.toggle_pin(0);
                            this.last = Some(name);
                            cx.notify();
                        }),
                    )
                    .group(GLASS_CONTROL_GROUP)
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(space::M))
                    .h(px(hover_card::ACTION_HEIGHT))
                    .w(px(hover_card::WIDTH / 2.))
                    .rounded(px(radius))
                    .continuous_corners()
                    .cursor_pointer()
                    .text_color(p.text)
                    .child(layer)
                    .child(icon(glyph, type_size::body(), p.text))
                    .child(label);

                    stack()
                        .flex_1()
                        .min_w(px(hover_card::WIDTH * 0.7))
                        .child(
                            row()
                                .justify_between()
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                                .child(caption(&look.p, detail)),
                        )
                        .child(
                            row()
                                .id(SharedString::from(format!("glass-sample-{name}")))
                                .justify_center()
                                .py(px(space::XXL))
                                .rounded(px(radius::card()))
                                .relative()
                                .child(glass::vibrancy_backdrop(
                                    VisualEffectMaterial::Sidebar,
                                    name,
                                    radius::card(),
                                    true,
                                    if p.dark {
                                        BackdropAppearance::Dark
                                    } else {
                                        BackdropAppearance::Light
                                    },
                                    backdrop,
                                    p.panel.into(),
                                ))
                                .child(button),
                        )
                }));
        stack()
            .debug_selector(|| "gallery-glass-comparison".into())
            .child(samples)
            .child(self.glass_group(look, cx))
    }

    pub(super) fn glass_group(&self, look: &Look, cx: &Context<Self>) -> Div {
        let joined = self.comparison.joined;
        let diameter = hover_card::ACTION_HEIGHT;
        let radius = crate::primitives::tokens::capsule(diameter);
        let gap = if joined { space::XS } else { diameter };
        let mode = if cx.reduce_motion() {
            SpringPlayback::Completed
        } else {
            SpringPlayback::Running
        };
        let motion = SpringAnimation::new(SpringConfig::new(256., 32., 1.))
            .to(px(gap))
            .playback(mode);
        let pair = row()
            .flex_nowrap()
            .children(
                [("Pin", Icon::Pin), ("Bookmark", Icon::Bookmark)].map(|(name, glyph)| {
                    crate::primitives::controls::PushButton::surface(
                        SharedString::from(format!("glass-pair-{name}")),
                        format!("{name} in glass group"),
                        Self::activate(cx, name),
                    )
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(diameter))
                    .cursor_pointer()
                    .rounded_full()
                    .child(glass::merging_glass(
                        radius,
                        glass::GlassRole::Control.tint(look.p.glass_panel_tint),
                        0x676c617373,
                    ))
                    .child(icon(glyph, type_size::large(), look.p.text))
                }),
            )
            .with_spring("glass-spacing", motion, |pair, distance| pair.gap(distance));
        row()
            .justify_between()
            .pt(px(space::M))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Glass grouping"),
            )
            .child(div().flex_1().flex().justify_center().child(pair))
            .child(
                PushButton::new(
                    "toggle-glass-group",
                    if joined {
                        "Separate controls"
                    } else {
                        "Merge controls"
                    },
                    &look.p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.comparison.joined = !this.comparison.joined;
                    cx.notify();
                })),
            )
    }
}
