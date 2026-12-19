use crate::primitives::theme_bridge::hsla;
use ardia_theme::tokens::{SPECULAR, switcher_roles};
use std::sync::Arc;

use ardia_state::TabId;
use ardia_state::tabs::Tab;
use gpui::{
    AnyElement, IntoElement, ParentElement, RenderImage, SharedString, Styled, div,
    linear_color_stop, linear_gradient, prelude::*,
};

use crate::primitives::glass;
use crate::primitives::glass_glow::gradient_rim;
use crate::primitives::tokens::typography::TextRole;
use crate::primitives::tokens::{line_height, space};
use crate::scale::px;
use crate::sidebar::tab_switcher::motion::{FrameSample, focus_proximity};
use crate::sidebar::tab_switcher::profiles;
use crate::sidebar::tab_switcher::{
    self, LABEL_INSET, PAD, PANE_GAP, PANE_LABEL_GAP, RING_FOCUSED, RING_REST, SwitcherColors,
    WINDOW_MARGIN,
};
use crate::window::chrome::Chrome;
use ardia_theme::motion::ease::lerp;

pub const CARD_WIDTH: f32 = 224.0;
pub const CARD_HEIGHT: f32 = 144.0;
pub const CARD_INSET: f32 = ardia_theme::tokens::space::S;
pub const CARD_LABEL_HEIGHT: f32 = 22.0;
pub const STAGE_TOP_PAD: f32 = ardia_theme::tokens::space::ML;
pub const STAGE_BOTTOM_PAD: f32 = ardia_theme::tokens::space::XXL;
pub const STAGE_HEIGHT: f32 = STAGE_TOP_PAD + CARD_HEIGHT + STAGE_BOTTOM_PAD;
pub const PILL_GAP: f32 = ardia_theme::tokens::space::S;
pub const PILL_HEIGHT: f32 = 36.0;
pub const PILL_RADIUS: f32 = ardia_theme::tokens::radius::capsule(PILL_HEIGHT);
pub const PILL_WIDTH: f32 = CARD_WIDTH;
pub const PILL_ICON: f32 = 14.0;
pub const SHOULDER_BADGE_SIDE: f32 = 22.0;
pub const SHOULDER_BADGE_INSET: f32 = 7.0;
pub const SHOULDER_BADGE_ICON: f32 = 13.0;
pub const MAX_VISIBLE_DIST: f32 = 3.6;
pub const STAGE_WIDTH_SINGLE: f32 = 272.0;
pub const STAGE_WIDTH_PAIR: f32 = 400.0;
pub const STAGE_WIDTH_TRIPLE: f32 = 592.0;
pub const STAGE_WIDTH_FULL: f32 = 688.0;
pub const PAIR_STEP: f32 = 148.0;
pub const MAX_DOTS: usize = 5;

const DEPTH_KNOTS: [f32; 5] = [0.0, 1.0, 2.0, 3.0, MAX_VISIBLE_DIST];
const SCALE_VALUES: [f32; 5] = [1.0, 0.88, 0.78, 0.70, 0.65];
const SCALE_TANGENTS: [f32; 5] = [0.0, -0.11, -0.09, -0.0816, -0.0833];
const OPACITY_VALUES: [f32; 5] = [1.0, 0.86, 0.62, 0.34, 0.0];
const OPACITY_TANGENTS: [f32; 5] = [0.0, -0.19, -0.26, -0.42, -0.5667];
const Y_VALUES: [f32; 5] = [0.0, 4.0, 8.0, 11.0, 13.0];
const Y_TANGENTS: [f32; 5] = [0.0, 4.0, 3.5, 3.16, 3.3333];
const X_VALUES: [f32; 5] = [0.0, 114.0, 188.0, 240.0, 264.0];
const X_TANGENTS: [f32; 5] = [114.0, 94.0, 63.0, 46.0, 40.0];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardPose {
    pub index: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub opacity: f32,
    pub focus_weight: f32,
    pub z_order: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeckLayout {
    pub panel_width: f32,
    pub panel_height: f32,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub cards: Vec<CardPose>,
}

pub struct DeckRenderArgs<'a> {
    pub chrome: &'a Chrome<'a>,
    pub window_key: &'a Arc<str>,
    pub total_count: usize,
    pub active_id: Option<&'a TabId>,
    pub visible_ids: &'a [(usize, TabId)],
    pub index: usize,
    pub names_profiles: bool,
    pub frame: FrameSample,
    pub panel_dark: bool,
    pub colors: &'a SwitcherColors,
    pub pictures: &'a [(TabId, Arc<RenderImage>)],
    pub overflows: bool,
    pub scroll_content: f32,
    pub scroll_viewport: f32,
}

pub fn hides_cards(count: usize) -> bool {
    count as f32 - 1.0 >= MAX_VISIBLE_DIST - 0.001
}

pub fn pill_width(viewport_width: f32) -> f32 {
    PILL_WIDTH.min(viewport_width)
}

#[inline]
fn eval_depth(a: f32) -> (f32, f32, f32, f32) {
    if a <= 0.0 {
        return (SCALE_VALUES[0], OPACITY_VALUES[0], Y_VALUES[0], X_VALUES[0]);
    }
    if a >= MAX_VISIBLE_DIST {
        return (SCALE_VALUES[4], OPACITY_VALUES[4], Y_VALUES[4], X_VALUES[4]);
    }
    let i = (a as usize).min(3);
    let x0 = DEPTH_KNOTS[i];
    let h = DEPTH_KNOTS[i + 1] - x0;
    let t = (a - x0) / h;
    let t2 = t * t;
    let t3 = t2 * t;
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = (t3 - 2.0 * t2 + t) * h;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = (t3 - t2) * h;
    let eval = |ys: &[f32; 5], ms: &[f32; 5]| {
        h00 * ys[i] + h10 * ms[i] + h01 * ys[i + 1] + h11 * ms[i + 1]
    };
    (
        eval(&SCALE_VALUES, &SCALE_TANGENTS),
        eval(&OPACITY_VALUES, &OPACITY_TANGENTS),
        eval(&Y_VALUES, &Y_TANGENTS),
        eval(&X_VALUES, &X_TANGENTS),
    )
}

fn stage_width_for(count: usize, window_width: f32) -> f32 {
    let available = (window_width - WINDOW_MARGIN - 2.0 * PAD).max(CARD_WIDTH + 16.0);
    let ideal = match count {
        0 | 1 => STAGE_WIDTH_SINGLE,
        2 => STAGE_WIDTH_PAIR,
        3 => STAGE_WIDTH_TRIPLE,
        _ => STAGE_WIDTH_FULL,
    };
    ideal.min(available)
}

fn pair_horizontal_bias(count: usize, safe_focus: f32, viewport_width: f32) -> f32 {
    if count != 2 {
        return 0.0;
    }
    let compress = (viewport_width / STAGE_WIDTH_PAIR).clamp(0.45, 1.0);
    let half_span = PAIR_STEP * 0.5;
    let visual_shift = CARD_WIDTH * (1.0 - SCALE_VALUES[1]) * 0.25;
    lerp(
        -half_span + visual_shift,
        half_span - visual_shift,
        safe_focus,
    ) * compress
}

pub fn layout_for(count: usize, focus_pos: f32, window_width: f32) -> DeckLayout {
    let viewport_width = stage_width_for(count, window_width);
    let viewport_height = STAGE_HEIGHT + PILL_GAP + PILL_HEIGHT;
    let panel_width = viewport_width + 2.0 * PAD;
    let panel_height = viewport_height + 2.0 * PAD;

    if count == 0 {
        return DeckLayout {
            panel_width,
            panel_height,
            viewport_width,
            viewport_height,
            cards: Vec::new(),
        };
    }

    let safe_focus = if focus_pos.is_finite() {
        focus_pos.clamp(0.0, (count - 1) as f32)
    } else {
        0.0
    };

    let lo = (safe_focus - MAX_VISIBLE_DIST).floor().max(0.0) as usize;
    let hi = ((safe_focus + MAX_VISIBLE_DIST).ceil().max(0.0) as usize).min(count - 1);
    let center_x = viewport_width * 0.5;
    let compress = if count == 2 {
        (viewport_width / STAGE_WIDTH_PAIR).clamp(0.45, 1.0)
    } else {
        (viewport_width / STAGE_WIDTH_FULL).clamp(0.45, 1.0)
    };
    let pair_bias = pair_horizontal_bias(count, safe_focus, viewport_width);

    let mut cards = Vec::with_capacity(hi.saturating_sub(lo) + 1);
    for i in lo..=hi {
        let d = i as f32 - safe_focus;
        let a = d.abs();
        if a >= MAX_VISIBLE_DIST - 0.001 {
            continue;
        }
        let (scale, opacity, y_shift, x_abs) = eval_depth(a);
        let dx = if count == 2 {
            d * PAIR_STEP * compress + pair_bias
        } else {
            d.signum() * x_abs * compress
        };
        let x = center_x - CARD_WIDTH * 0.5 + dx;
        let y = STAGE_TOP_PAD + y_shift;
        let focus_weight = focus_proximity(i, safe_focus, 1.0);
        let z_order = 1000 - (a * 100.0).round() as i32;
        cards.push(CardPose {
            index: i,
            x,
            y,
            width: CARD_WIDTH,
            height: CARD_HEIGHT,
            scale,
            opacity,
            focus_weight,
            z_order,
        });
    }
    cards.sort_by_key(|pose| pose.z_order);

    DeckLayout {
        panel_width,
        panel_height,
        viewport_width,
        viewport_height,
        cards,
    }
}

fn card_corner(requested: f32, count: usize, height: f32) -> f32 {
    let width = (CARD_WIDTH - 2.0 * CARD_INSET - (count - 1) as f32 * PANE_GAP) / count as f32;
    requested.min(CARD_INSET + width.min(height) / 2.0)
}

fn pane_corners(index: usize, count: usize, preview: f32, badge: f32) -> [f32; 2] {
    let inner = badge.min(preview);
    [
        if index == 0 { preview } else { inner },
        if index + 1 == count { preview } else { inner },
    ]
}

fn render_deck_card(
    args: &DeckRenderArgs<'_>,
    pose: CardPose,
    entry: &TabId,
    panes: &[&Tab],
    is_center: bool,
) -> AnyElement {
    let c = args.chrome;
    let dark = args.panel_dark;
    let roles = switcher_roles(dark);
    let split = panes.len() > 1;
    let preview_w = CARD_WIDTH - 2.0 * CARD_INSET;
    let preview_h = if split {
        CARD_HEIGHT - CARD_LABEL_HEIGHT - 2.0 * CARD_INSET
    } else {
        CARD_HEIGHT - 2.0 * CARD_INSET
    };
    let glint = (1.0 - args.frame.pulse_t).clamp(0.0, 1.0);
    let d = pose.index as f32 - args.frame.focus_pos;
    let ring = if is_center {
        if c.p.glass {
            c.p.accent.opacity(roles.focus_ring_glass_alpha)
        } else {
            c.p.accent
        }
    } else if c.p.glass {
        hsla(args.colors.deck.card_edge_glass)
    } else {
        args.colors.rest_ring
    };

    let card_radius = card_corner(ardia_theme::tokens::radius::card(), panes.len(), preview_h);
    let preview_radius = ardia_theme::tokens::concentric(card_radius, CARD_INSET);
    let badge = ardia_theme::tokens::radius::badge();
    let shots = panes.iter().enumerate().map(|(index, pane)| {
        let picture = args
            .pictures
            .iter()
            .find_map(|(id, image)| (id == &pane.id).then(|| Arc::clone(image)));
        let radius = pane_corners(index, panes.len(), preview_radius, badge);
        let pane_id = pane.id.clone();
        tab_switcher::pane_shot(c, pane, args.colors, picture, radius)
            .when(split, |this| {
                this.debug_selector(move || format!("switcher-pane:{pane_id}"))
            })
            .into_any_element()
    });

    let shoulder_badge = (!is_center).then(|| {
        let lead = panes[0];
        div()
            .absolute()
            .top(px(SHOULDER_BADGE_INSET))
            .when(d < 0.0, |this| this.left(px(SHOULDER_BADGE_INSET)))
            .when(d >= 0.0, |this| this.right(px(SHOULDER_BADGE_INSET)))
            .size(px(SHOULDER_BADGE_SIDE))
            .rounded(px(ardia_theme::tokens::concentric(
                card_radius,
                SHOULDER_BADGE_INSET + 1.0,
            )))
            .bg(hsla(args.colors.deck.shoulder_badge_fill))
            .border(px(1.0))
            .border_color(hsla(args.colors.deck.shoulder_badge_edge))
            .flex()
            .items_center()
            .justify_center()
            .child(tab_switcher::tab_glyph(
                c,
                lead,
                SHOULDER_BADGE_ICON,
                args.colors.on_panel,
            ))
    });

    let profile = profiles::profile_to_name(c, panes[0], args.names_profiles);
    let profile_badge = profile.filter(|_| !is_center).map(|profile| {
        profiles::card_badge(
            c,
            entry,
            profile,
            hsla(args.colors.deck.card_receded),
            d < 0.0,
        )
    });
    let veil_color = hsla(roles.veil).opacity(1.0 - pose.focus_weight);

    let card_id = SharedString::from(format!("switcher-card:{entry}"));
    let debug_id = card_id.clone();
    let card_label = tab_switcher::entry_label(tab_switcher::entry_tab(panes, entry), profile);
    let key = Arc::clone(args.window_key);
    let emit = c.emit.clone();

    let card = crate::primitives::controls::PushButton::preview_on_press(
        card_id,
        card_label,
        tab_switcher::pick_on_press(Arc::clone(&key), entry.clone(), args.overflows, emit),
        &args.colors.deck,
        dark,
        card_radius,
        (!is_center).then(|| {
            (
                pose.focus_weight,
                hsla(args.colors.deck.card_edge(c.p.glass)),
            )
        }),
    )
    .debug_selector(move || debug_id.to_string())
    .absolute()
    .left(px(pose.x))
    .top(px(pose.y))
    .w(px(pose.width))
    .h(px(pose.height))
    .when(pose.opacity < 0.999, |this| {
        this.opacity(pose.opacity).opacity_group()
    })
    .when((pose.scale - 1.0).abs() > 1e-4, |this| {
        this.scale(pose.scale)
    })
    .occlude()
    .when(args.overflows, |this| {
        this.on_scroll(tab_switcher::wheel(
            Arc::clone(&key),
            false,
            args.scroll_content,
            args.scroll_viewport,
        ))
    })
    .on_mouse_move(tab_switcher::highlight_on_move(
        Arc::clone(&key),
        entry.clone(),
    ));

    card.child(
        div()
            .relative()
            .size_full()
            .p(px(CARD_INSET))
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .w(px(preview_w))
                    .h(px(preview_h))
                    .rounded(px(preview_radius))
                    .overflow_hidden()
                    .flex()
                    .flex_row()
                    .gap(px(PANE_GAP))
                    .children(shots)
                    .when(is_center && glint > 0.01, |this| {
                        this.child(div().absolute().inset_0().rounded(px(preview_radius)).bg(
                            linear_gradient(
                                135.0,
                                linear_color_stop(
                                    hsla(SPECULAR).opacity(roles.card_glint_alpha * glint),
                                    0.0,
                                ),
                                linear_color_stop(hsla(SPECULAR).opacity(0.0), 0.56),
                            ),
                        ))
                    })
                    .when(!is_center && pose.focus_weight < 0.999, |this| {
                        this.child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(px(preview_radius))
                                .bg(veil_color),
                        )
                    })
                    .children(shoulder_badge)
                    .children(profile_badge)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(preview_radius))
                            .border(px(if is_center {
                                if c.p.glass { 1.5 } else { RING_FOCUSED }
                            } else {
                                RING_REST
                            }))
                            .border_color(ring),
                    ),
            )
            .when(split, |this| {
                this.child(
                    div()
                        .h(px(CARD_LABEL_HEIGHT))
                        .px(px(LABEL_INSET))
                        .flex()
                        .items_center()
                        .gap(px(PANE_LABEL_GAP))
                        .opacity(if is_center { 1.0 } else { 0.0 })
                        .children(panes.iter().map(|pane| {
                            tab_switcher::pane_label(
                                c,
                                pane,
                                tab_switcher::pane_ink(pane, entry, args.colors),
                                args.colors,
                            )
                        })),
                )
            })
            .when(!split, |this| {
                let label_id = panes[0].id.clone();
                this.child(
                    div()
                        .debug_selector(move || format!("switcher-pane-label:{label_id}"))
                        .absolute()
                        .left(px(CARD_INSET))
                        .bottom(px(CARD_INSET))
                        .size(px(1.0)),
                )
            }),
    )
    .into_any_element()
}

fn render_capsule_pill(args: &DeckRenderArgs<'_>, viewport_width: f32) -> Option<AnyElement> {
    let count = args.total_count;
    if count == 0 {
        return None;
    }
    let active_idx = args.index.min(count - 1);
    let active_id = args.active_id?;
    let active_tab = args.chrome.state.tab(active_id.as_str())?;
    let c = args.chrome;
    let dark = args.panel_dark;
    let roles = switcher_roles(dark);
    let profile = profiles::profile_to_name(c, active_tab, args.names_profiles);
    let pill_w = pill_width(viewport_width);
    let safe_focus = if args.frame.focus_pos.is_finite() {
        args.frame.focus_pos.clamp(0.0, (count - 1) as f32)
    } else {
        active_idx as f32
    };
    let pill_x = ((viewport_width - pill_w) * 0.5
        + pair_horizontal_bias(count, safe_focus, viewport_width))
    .clamp(0.0, (viewport_width - pill_w).max(0.0));
    let glint = (1.0 - args.frame.pulse_t).clamp(0.0, 1.0);

    let max_dots = count.min(MAX_DOTS);
    let start_dot = if count <= MAX_DOTS {
        0
    } else {
        active_idx
            .saturating_sub(MAX_DOTS / 2)
            .min(count - MAX_DOTS)
    };
    let dots = (count > 1).then(|| {
        let items = (0..max_dots).map(|slot| {
            let idx = start_dot + slot;
            let is_active = idx == active_idx;
            let edge_shrink = count > MAX_DOTS
                && ((slot == 0 && start_dot > 0)
                    || (slot + 1 == max_dots && start_dot + max_dots < count));
            let dot_w = if is_active {
                9.0
            } else if edge_shrink {
                2.5
            } else {
                3.5
            };
            let dot_h = if edge_shrink { 2.5 } else { 3.5 };
            div()
                .w(px(dot_w))
                .h(px(dot_h))
                .rounded_full()
                .bg(if is_active {
                    c.p.accent
                } else {
                    hsla(args.colors.deck.page_dot)
                })
        });
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(space::XXS))
            .children(items)
    });

    let pill_fill = SPECULAR.with_alpha(roles.pill_fill.at(glint));
    let rim = roles.pill_rim(c.p.glass);
    let rim_stroke = if c.p.glass { 0.75 } else { 1.0 };
    let counter_text = format!("{} / {}", active_idx + 1, count);

    let shell = div()
        .debug_selector(|| "switcher-pill".into())
        .absolute()
        .left(px(pill_x))
        .top(px(STAGE_HEIGHT + PILL_GAP))
        .w(px(pill_w))
        .h(px(PILL_HEIGHT))
        .rounded(px(PILL_RADIUS))
        .bg(hsla(pill_fill))
        .shadow(glass::glass_shadow(glass::GlassShadowSize::Control))
        .shadow_outside_only();

    Some(
        shell
            .child(gradient_rim(
                px(PILL_RADIUS),
                gpui::px(rim_stroke),
                linear_gradient(
                    180.0,
                    linear_color_stop(hsla(SPECULAR).opacity(rim.top.at(glint)), 0.0),
                    linear_color_stop(hsla(SPECULAR).opacity(rim.bottom.at(glint)), 1.0),
                ),
            ))
            .child(
                div()
                    .relative()
                    .size_full()
                    .px(px(space::ML))
                    .flex()
                    .items_center()
                    .gap(px(space::S))
                    .child(div().flex_none().child(tab_switcher::tab_glyph(
                        c,
                        active_tab,
                        PILL_ICON,
                        args.colors.on_panel,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                TextRole::SupportingStrong
                                    .apply(div().truncate())
                                    .when(profile.is_some(), |this| {
                                        this.line_height(px(line_height::small()))
                                    })
                                    .text_color(args.colors.title)
                                    .child(SharedString::from(
                                        crate::window::chrome::display_title(active_tab),
                                    )),
                            )
                            .children(
                                profile.map(|profile| profiles::pill_profile(profile, args.colors)),
                            ),
                    )
                    .children(dots)
                    .child(
                        TextRole::Tiny
                            .apply(div().flex_none())
                            .text_color(args.colors.on_panel)
                            .child(counter_text),
                    ),
            )
            .into_any_element(),
    )
}

pub fn render_body(args: &DeckRenderArgs<'_>, layout: &DeckLayout) -> AnyElement {
    let c = args.chrome;
    let selected_idx = if args.total_count == 0 {
        0
    } else {
        args.index.min(args.total_count - 1)
    };

    let mut card_elements = Vec::with_capacity(layout.cards.len());
    for &pose in &layout.cards {
        let Some((_, entry)) = args.visible_ids.iter().find(|(idx, _)| *idx == pose.index) else {
            continue;
        };
        let pane_ids = tab_switcher::entry_panes(c.state, args.window_key, entry);
        let tabs: Vec<&Tab> = pane_ids
            .iter()
            .filter_map(|pane| c.state.tab(pane.as_str()).map(|tab| tab.as_ref()))
            .collect();
        if tabs.is_empty() {
            continue;
        }
        let is_center = pose.index == selected_idx;
        card_elements.push(render_deck_card(args, pose, entry, &tabs, is_center));
    }

    let pill = render_capsule_pill(args, layout.viewport_width);

    div()
        .relative()
        .w(px(layout.viewport_width))
        .h(px(layout.viewport_height))
        .child(
            div()
                .relative()
                .w(px(layout.viewport_width))
                .h(px(STAGE_HEIGHT))
                .overflow_hidden()
                .children(card_elements),
        )
        .children(pill)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposed_pane_corners_match_the_preview_without_parent_clipping() {
        for count in 1..=ardia_state::splits::MAX_SPLIT_PANES {
            for requested in 0..=256 {
                let height = CARD_HEIGHT
                    - 2.0 * CARD_INSET
                    - if count > 1 { CARD_LABEL_HEIGHT } else { 0.0 };
                let card = card_corner(requested as f32, count, height);
                let preview = ardia_theme::tokens::concentric(card, CARD_INSET);
                assert!(2.0 * preview <= height);
                assert!(
                    2.0 * preview * count as f32 + (count - 1) as f32 * PANE_GAP
                        <= CARD_WIDTH - 2.0 * CARD_INSET
                );
                let corners = |index| pane_corners(index, count, preview, 4.0);
                assert_eq!(corners(0)[0], preview);
                assert_eq!(corners(count - 1)[1], preview);
                for index in 1..count {
                    assert_eq!(corners(index - 1)[1], preview.min(4.0));
                    assert_eq!(corners(index)[0], preview.min(4.0));
                }
            }
        }
    }

    #[test]
    fn receding_does_not_add_a_layout_border_to_the_preview() {
        let colors = tab_switcher::switcher_colors(false).deck;
        for receded in [None, Some((0.0, hsla(colors.card_edge(false))))] {
            let mut card = crate::primitives::controls::PushButton::preview_on_press(
                "card",
                "Preview",
                |_, _| {},
                &colors,
                false,
                ardia_theme::tokens::radius::card(),
                receded,
            );
            assert_eq!(card.style().border_widths.left, None);
            assert_eq!(card.style().border_widths.right, None);
        }
    }

    #[test]
    fn deck_handles_1_2_5_8_and_16_tabs_compactly_with_active_on_top() {
        for count in [1usize, 2, 5, 8, 16] {
            for index in [0, count / 2, count - 1] {
                let layout = layout_for(count, index as f32, 1440.0);
                assert!(layout.panel_width.is_finite() && layout.panel_width > 0.0);
                assert!(layout.panel_width <= STAGE_WIDTH_FULL + 2.0 * PAD + 0.5);
                assert!(layout.panel_width <= 1440.0 - WINDOW_MARGIN + 0.5);
                let active = layout
                    .cards
                    .iter()
                    .find(|card| card.index == index)
                    .expect("active card present");
                assert!((active.scale - 1.0).abs() < 1e-4);
                assert!((active.opacity - 1.0).abs() < 1e-4);
                assert!(
                    layout
                        .cards
                        .iter()
                        .all(|card| card.index == index || card.z_order < active.z_order)
                );
            }
        }
    }

    #[test]
    fn deck_balances_two_tab_stage_without_lopsided_empty_space() {
        let left_active = layout_for(2, 0.0, 1440.0);
        let c0 = left_active.cards.iter().find(|c| c.index == 0).unwrap();
        let c1 = left_active.cards.iter().find(|c| c.index == 1).unwrap();
        let left_margin = c0.x;
        let right_margin = left_active.viewport_width - (c1.x + c1.width * (0.5 + 0.5 * c1.scale));
        assert!((left_margin - right_margin).abs() < 4.0);
    }

    #[test]
    fn deck_matches_graduated_depth_curve_and_continuous_motion() {
        let settled = layout_for(9, 4.0, 1440.0);
        let at = |idx: usize| settled.cards.iter().find(|c| c.index == idx).unwrap();
        assert!((at(4).scale - 1.0).abs() < 1e-4);
        assert!((at(5).scale - 0.88).abs() < 1e-4);
        assert!((at(6).scale - 0.78).abs() < 1e-4);
        assert!((at(7).scale - 0.70).abs() < 1e-4);
        assert!(settled.cards.iter().all(|c| c.index != 0 && c.index != 8));

        let mid = layout_for(9, 2.4, 1440.0);
        let left = mid.cards.iter().find(|c| c.index == 2).unwrap();
        let right = mid.cards.iter().find(|c| c.index == 3).unwrap();
        assert!(left.scale > right.scale && right.scale > 0.88);
    }

    #[test]
    fn deck_virtualizes_400_tabs_within_strict_compact_bound() {
        let layout = layout_for(400, 200.0, 1440.0);
        assert!(layout.cards.len() <= 9, "rendered {}", layout.cards.len());
        assert!(layout.panel_width <= STAGE_WIDTH_FULL + 2.0 * PAD + 0.5);
        assert!(layout.cards.iter().any(|c| c.index == 200));
    }

    #[test]
    fn capsule_pill_matches_active_card_width_across_tab_counts() {
        for count in [1usize, 2, 5, 8, 16] {
            let layout = layout_for(count, 0.0, 1440.0);
            assert!((pill_width(layout.viewport_width) - CARD_WIDTH).abs() < 1e-4);
        }
    }
}
