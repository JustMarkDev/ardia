use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GhostFace {
    pub shift_x: f32,
    pub shift_y: f32,
    pub w: f32,
    pub h: f32,
    pub corner: f32,
    pub tile: f32,
}

impl GhostFace {
    pub fn landing(from: Option<GhostFace>, ghost: &Ghost, p: f32) -> GhostFace {
        let row = GhostFace {
            shift_x: 0.0,
            shift_y: 0.0,
            w: ghost.row_width,
            h: sidebar::row_height(),
            corner: row_look::chrome_radius(),
            tile: 0.0,
        };
        let Some(from) = from else {
            return row;
        };
        let lerp = |a: f32, b: f32| a + (b - a) * p;
        GhostFace {
            w: lerp(from.w, row.w),
            h: lerp(from.h, row.h),
            corner: lerp(from.corner, row.corner),
            tile: lerp(from.tile, row.tile),
            ..row
        }
    }
}

pub fn ghost_fill(c: &Chrome) -> Hsla {
    let theme = &c.look.theme;
    let [top, bottom] = theme.window_tint;
    let sidebar_color = if theme.custom.is_some() {
        top
    } else {
        RgbaColor {
            r: (top.r + bottom.r) / 2.0,
            g: (top.g + bottom.g) / 2.0,
            b: (top.b + bottom.b) / 2.0,
            a: 1.0,
        }
    };
    let selected = theme.roles.tab_selected.over(sidebar_color.opaque());
    let accent = if theme.custom.is_some() {
        sidebar_color
    } else {
        theme.backdrop.tint.color
    };
    let ink = theme.row_selected_text;
    let light_ink = ink.contrast_ratio(RgbaColor::BLACK) > ink.contrast_ratio(RgbaColor::WHITE);
    let step = if light_ink {
        -GHOST_STEP_DEEPER
    } else {
        GHOST_STEP_LIGHTER
    };
    hsla(tone_step(selected, accent, step))
}

#[derive(Clone)]
pub enum GhostArt {
    Folder {
        id: gpui::SharedString,
        side: f32,
        palette: crate::sidebar::group_list::FolderPalette,
    },
    Mosaic {
        rows: Vec<Vec<Favicon>>,
        scale: DeviceScale,
    },
    Panes(crate::sidebar::split_rules::GhostPanes),
}

pub(super) fn ghost_icon(ghost: &Ghost, tile: bool, height: f32) -> AnyElement {
    match &ghost.art {
        Some(GhostArt::Folder { id, side, palette }) => {
            crate::sidebar::group_list::folder_art(id.clone(), false, *side, *palette)
                .into_any_element()
        }
        Some(GhostArt::Mosaic { rows, scale }) if tile => {
            let cell = crate::sidebar::folders::mosaic_cell(height, *scale);
            div()
                .size_full()
                .flex()
                .flex_col()
                .justify_around()
                .children(rows.iter().map(|row| {
                    div()
                        .flex()
                        .items_center()
                        .justify_around()
                        .children(row.iter().map(|favicon| {
                            div()
                                .flex_none()
                                .size(px(cell))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(render_favicon(favicon, cell, &ghost.p))
                        }))
                }))
                .into_any_element()
        }
        _ => render_favicon(&ghost.favicon, 16., &ghost.p),
    }
}

#[derive(Clone)]
pub struct GhostRest {
    pub fill: Option<Hsla>,
    pub hairline: Option<row_look::Hairline>,
    pub glow: Vec<gpui::BoxShadow>,
    pub ink: Hsla,
}

impl GhostRest {
    pub(super) fn of(c: &Chrome, tab: &Tab, kind: DragKind) -> Self {
        let active = kind == DragKind::Row && c.is_active(&tab.id);
        let selected = kind == DragKind::Row && !active && c.is_selected(&tab.id);
        let fill = row_look::row_fill(c, active, selected);
        GhostRest {
            fill: fill.rest,
            hairline: fill.border,
            glow: if fill.glow {
                row_look::selected_glow(c)
            } else {
                Vec::new()
            },
            ink: if active {
                c.p.text_selected
            } else {
                c.p.text_tab
            },
        }
    }
}

pub fn ghost_face(
    ghost: &Ghost,
    w: f32,
    h: f32,
    radius: f32,
    tile: bool,
    lifted: f32,
    settled: f32,
) -> gpui::Div {
    use crate::sidebar::tile_transition::mix;
    let (dark_alpha, light_alpha, blur, y) = DRAG_GHOST_SHADOW;
    let alpha = if ghost.p.dark {
        dark_alpha
    } else {
        light_alpha
    };
    let settled = settled.clamp(0.0, 1.0);
    let raised = 1.0 - settled;
    let lift_shadow = vec![shadow(
        Hsla::black().opacity(alpha * lifted * raised),
        y,
        blur,
    )];
    let rest = &ghost.rest;
    let fill = mix(
        rest.fill.unwrap_or(ghost.fill.opacity(0.0)),
        ghost.fill,
        raised,
    );
    let border = mix(
        ghost.tokens.drag_border.opacity(0.0),
        ghost.tokens.drag_border,
        raised,
    );
    let ink = mix(rest.ink, ghost.ink, raised);
    let glow: Vec<gpui::BoxShadow> = rest
        .glow
        .iter()
        .cloned()
        .map(|mut g| {
            g.color = g.color.opacity(settled);
            g
        })
        .collect();
    let look_opacity = GHOST_OPACITY + (1.0 - GHOST_OPACITY) * settled;
    if let Some(art) = ghost.tile_art.as_ref().filter(|_| tile) {
        return div()
            .debug_selector(|| "drag-ghost-tile-face".into())
            .w(px(w))
            .h(px(h))
            .rounded(px(radius))
            .shadow(lift_shadow)
            .child(
                div()
                    .debug_selector(|| "drag-ghost-tile-look".into())
                    .size_full()
                    .rounded(px(radius))
                    .continuous_corners()
                    .overflow_hidden()
                    .opacity(look_opacity)
                    .child(art(w)),
            );
    }
    let panes = match &ghost.art {
        Some(GhostArt::Panes(panes)) if !tile => Some(panes.clone()),
        _ => None,
    };
    let labelled = !tile && panes.is_none();
    div()
        .debug_selector(move || {
            if tile {
                "drag-ghost-tile-face".into()
            } else {
                "drag-ghost-row-face".into()
            }
        })
        .w(px(w))
        .h(px(h))
        .rounded(px(radius))
        .shadow(lift_shadow)
        .when(settled > 0.0 && !glow.is_empty(), |d| {
            d.child(crate::primitives::outer_glow::outer_glow(px(radius), glow))
        })
        .child(
            div()
                .size_full()
                .rounded(px(radius))
                .when(tile, |d| d.continuous_corners())
                .opacity(look_opacity)
                .bg(fill)
                .when(border.a > 0.0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(radius))
                            .when(tile, |d| d.continuous_corners())
                            .border(px(DRAG_GHOST_BORDER))
                            .border_color(border),
                    )
                })
                .when_some(rest.hairline.filter(|_| settled > 0.0), |d, hairline| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .opacity(settled)
                            .child(crate::sidebar::tab_row::row_hairline(hairline)),
                    )
                })
                .flex()
                .items_center()
                .overflow_hidden()
                .when(tile, |d| d.justify_center())
                .when(labelled, |d| {
                    d.pl(px(sidebar::ROW_CONTENT_LEFT))
                        .pr(px(row_look::close_inset()))
                        .gap(px(row_look::SPACE_M))
                })
                .when_some(panes, |d, panes| {
                    d.child(crate::sidebar::split_rules::ghost_pane_chips(
                        &panes, ink, &ghost.p,
                    ))
                })
                .when_some(ghost.container.filter(|_| labelled), |d, mark| {
                    d.child(row_look::container_wash_inside_border(
                        mark,
                        radius,
                        DRAG_GHOST_BORDER,
                    ))
                })
                .when(tile || labelled, |d| d.child(ghost_icon(ghost, tile, h)))
                .when(labelled, |d| {
                    d.child(
                        fade_label(ghost.title.clone(), ink, ghost.title_size)
                            .weight(if ghost.kind == DragKind::Group {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .line_height(crate::primitives::tokens::line_height::PROSE_BODY),
                    )
                }),
        )
        .when(ghost.count > 1 && ghost.art.is_none(), |d| {
            d.relative().child(ghost_count(ghost))
        })
}

pub fn ghost_faces(
    ghost: &Ghost,
    w: f32,
    h: f32,
    radius: f32,
    tile: f32,
    lifted: f32,
    settled: f32,
) -> AnyElement {
    if tile >= 1.0 || tile <= 0.0 {
        return ghost_face(ghost, w, h, radius, tile >= 1.0, lifted, settled).into_any_element();
    }
    let layer = |shown: bool, opacity: f32| {
        div()
            .absolute()
            .top_0()
            .left_0()
            .opacity(opacity)
            .child(ghost_face(
                ghost,
                w,
                h,
                radius,
                shown,
                lifted * opacity,
                settled,
            ))
    };
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .child(layer(false, 1.0 - tile))
        .child(layer(true, tile))
        .into_any_element()
}

fn ghost_count(ghost: &Ghost) -> AnyElement {
    let (top, right) = GHOST_BADGE_OFFSET;
    div()
        .absolute()
        .top(px(top))
        .right(px(right))
        .debug_selector(|| "drag-ghost-count".into())
        .child(
            crate::primitives::controls::badge(ghost.count.to_string(), &ghost.p)
                .tone(crate::primitives::controls::BadgeTone::Accent),
        )
        .into_any_element()
}
