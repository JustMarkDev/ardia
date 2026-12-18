use std::sync::Arc;

use ardia_theme::tokens::{radius, space};
use gpui::{
    Bounds, ElementId, LiquidGlassStyle, PaintLiquidGlass, PaintVisualEffect, ParentElement,
    PathBuilder, Pixels, Styled, VisualEffectBlending, VisualEffectState, canvas, point, size,
};

use super::{POPOVER_BORDER, PagePanel, popover};
use crate::look::Palette;
use crate::primitives::{glass_glow, hairline};
use crate::scale::px;
use crate::sidebar::peek_backdrop::reframe_gradients;
use crate::window::layout::Rect;

pub const ARROW_WIDTH: f32 = 20.0;
pub const ARROW_HEIGHT: f32 = 9.0;

pub fn popover_arrow_x(target: f32, width: f32, arrow_width: f32) -> f32 {
    let inset = radius::card() + arrow_width / 2.0;
    if width <= 2.0 * inset {
        return width / 2.0;
    }
    target.clamp(inset, (width - inset).max(inset))
}

pub fn pointed_popover(
    id: impl Into<ElementId>,
    p: &Palette,
    width: f32,
    pointer: Option<(f32, bool)>,
) -> PagePanel {
    let shell = popover(id, p.glass, width, p);
    let Some((x, up)) = pointer else { return shell };
    let p = *p;
    shell.border_color(gpui::transparent_black()).child(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                paint_pointer(bounds, x, up, &p, window);
            },
        )
        .absolute()
        .inset_0(),
    )
}

fn paint_pointer(bounds: Bounds<Pixels>, x: f32, up: bool, p: &Palette, window: &mut gpui::Window) {
    let id = window.with_global_id("popover-pointer".into(), |global, _| {
        crate::primitives::glass_states::glass_id(Some(global))
    });
    let stroke = px(POPOVER_BORDER);
    let panel = if p.glass {
        bounds
    } else {
        bounds.dilate(stroke)
    };
    let rim = panel.inset(stroke / 2.);
    let width = crate::scale::points(panel.size.width);
    let x = panel.left() + px(popover_arrow_x(x, width, ARROW_WIDTH));
    let half = px(ARROW_WIDTH / 2.);
    let edge = if p.glass { panel } else { rim };
    let y = if up { edge.top() } else { edge.bottom() };
    let tip = y + px(if up { -ARROW_HEIGHT } else { ARROW_HEIGHT });
    let points = [point(x - half, y), point(x, tip), point(x + half, y)];
    let triangle = Bounds::new(
        point(x - half, y.min(tip)),
        size(half * 2., px(ARROW_HEIGHT)),
    );
    let material = if p.glass {
        triangle.dilate(px(space::S))
    } else {
        triangle
    };
    let corners = points.map(|pt| {
        [
            (pt.x - material.left()) / material.size.width,
            (pt.y - material.top()) / material.size.height,
        ]
    });
    if p.glass {
        window.paint_liquid_glass(PaintLiquidGlass {
            id,
            bounds: material,
            corner_radius: Pixels::ZERO,
            tint: Some(p.glass_panel_tint.into()),
            style: LiquidGlassStyle::Regular,
            group_id: None,
            alpha: 1.,
            triangle: Some(corners),
        });
    } else {
        let mut fill = PathBuilder::fill();
        fill.move_to(points[0]);
        fill.line_to(points[1]);
        fill.line_to(points[2]);
        fill.close();
        if let Ok(path) = fill.build() {
            window.paint_path(path, p.theme_panel);
        }
        if window.composites_visual_effects() {
            let mut backdrop = p.theme_backdrop;
            let area = Rect::new(
                (material.left() - bounds.left()).into(),
                (material.top() - bounds.top()).into(),
                material.size.width.into(),
                material.size.height.into(),
            );
            let frame = [bounds.size.width.into(), bounds.size.height.into()];
            backdrop.layers.gradients = reframe_gradients(backdrop.layers.gradients, frame, area);
            window.paint_visual_effect(PaintVisualEffect {
                id,
                bounds: material,
                material: backdrop.material,
                blending: VisualEffectBlending::WithinWindow,
                state: VisualEffectState::Active,
                emphasized: true,
                appearance: backdrop.appearance,
                layers: Some(Arc::new(backdrop.layers)),
                triangle: Some(corners),
                ..Default::default()
            });
        }
    }
    let rim_y = if up { rim.top() } else { rim.bottom() };
    let mut edge = PathBuilder::stroke(stroke);
    hairline::rounded_rect(
        &mut edge,
        rim,
        px(radius::card()) - stroke / 2.,
        Some([point(x - half, rim_y), points[1], point(x + half, rim_y)]),
    );
    if let Ok(path) = edge.build() {
        let color = if p.glass {
            glass_glow::rim_gradient(p.dark)
        } else {
            p.popover_border.into()
        };
        window.paint_path(path, color);
    }
}
