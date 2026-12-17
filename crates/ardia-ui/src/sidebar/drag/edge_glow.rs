use super::*;

crate::window::forget::window_state! {
    static EDGE_GLOWS: HashMap<String, (Edge, crate::primitives::tokens::Tween)>;
}

pub const EDGE_GLOW_FILL: [(f32, f32); 4] = [(0.0, 0.0), (0.2, 1.0), (0.8, 1.0), (1.0, 0.0)];
pub const EDGE_GLOW_FADE: [(f32, f32); 5] = [
    (0.0, 1.0),
    (0.15, 0.75),
    (0.35, 0.42),
    (0.6, 0.15),
    (1.0, 0.0),
];

pub fn edge_fade(edge: Edge) -> Vec<(f32, f32)> {
    match edge {
        Edge::Left => EDGE_GLOW_FADE.to_vec(),
        Edge::Right => EDGE_GLOW_FADE
            .iter()
            .rev()
            .map(|(at, alpha)| (1.0 - at, *alpha))
            .collect(),
    }
}

fn edge_glow_shown(window: &str, held: Option<Edge>) -> Option<(Edge, f32, bool)> {
    use crate::primitives::tokens::{Curve, Tween};
    let now = crate::sidebar::motion_clock::now();
    let still = crate::sidebar::motion_clock::still();
    EDGE_GLOWS.with_borrow_mut(|glows| {
        let (edge, fade) = match (held, glows.get_mut(window)) {
            (Some(edge), Some(entry)) => {
                entry.0 = edge;
                entry
            }
            (Some(edge), None) => glows
                .entry(window.to_owned())
                .or_insert((edge, Tween::at(0.0))),
            (None, Some(entry)) => entry,
            (None, None) => return None,
        };
        let to = if held.is_some() { 1.0 } else { 0.0 };
        if still {
            fade.jump(to);
        } else {
            fade.retarget(
                to,
                crate::primitives::tokens::duration::fast(),
                Curve::Fade,
                now,
            );
        }
        let (edge, shown, moving) = (*edge, fade.value(now), fade.running(now));
        if held.is_none() && !moving {
            glows.remove(window);
            return None;
        }
        Some((edge, shown, moving))
    })
}

pub fn edge_glow(c: &Chrome) -> Option<AnyElement> {
    let held = with_drag(c.window.id.as_str(), |s| s.profiles.edge.edge());
    let (edge, shown, moving) = edge_glow_shown(c.window.id.as_str(), held)?;
    let rect = c.layout.shown_sidebar()?;
    let color = row_look::tokens_of(c).edge_glow;
    let fade = edge_fade(edge);
    let x = match edge {
        Edge::Left => rect.x,
        Edge::Right => rect.x + rect.w - EDGE_GLOW_WIDTH,
    };
    Some(
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Window)
                .position(point(px(x), px(rect.y)))
                .child(
                    div()
                        .w(px(EDGE_GLOW_WIDTH))
                        .h(px(rect.h))
                        .relative()
                        .opacity(shown)
                        .child(
                            crate::primitives::gradient_fill::gradient_fill(color, &EDGE_GLOW_FILL)
                                .fade(&fade),
                        )
                        .when(moving, |d| d.child(crate::sidebar::tab_row::frame_pump())),
                ),
        )
        .with_priority(1)
        .into_any_element(),
    )
}
