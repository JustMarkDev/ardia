use super::*;

#[derive(Clone, Copy)]
struct Badge {
    x: f32,
    lift: f32,
    opacity: f32,
    name: &'static str,
}

fn badges(time: f32, fade: f32) -> [Badge; GLYPHS.len()] {
    std::array::from_fn(|index| {
        let phase = index as f32 / GLYPHS.len() as f32;
        let (x, lift, opacity) = flow_point(time, phase);
        Badge {
            x,
            lift,
            opacity: opacity * fade,
            name: GLYPHS[index],
        }
    })
}

fn dot_opacity(x: f32, badges: &[Badge]) -> f32 {
    let radius = FLOW_GLYPH / 2.;
    badges.iter().fold(1., |alpha, badge| {
        let distance = (x - badge.x - radius).hypot(badge.lift);
        let cover = ((radius + FLOW_DOT - distance) / FLOW_DOT).clamp(0., 1.);
        alpha.min(1. - cover * (badge.opacity * 8.).min(1.))
    })
}

#[derive(Clone)]
pub(super) struct Flow {
    pub host: Arc<dyn crate::host::UiHost>,
    pub ink: Ink,
    pub opacity: f32,
    pub started: Option<Instant>,
    pub fade: f32,
}

impl PartialEq for Flow {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.host, &other.host)
            && self.ink == other.ink
            && self.opacity == other.opacity
            && self.started == other.started
            && self.fade == other.fade
    }
}

pub(super) fn path(flow: Flow, y: f32) -> impl IntoElement {
    let style = gpui::StyleRefinement::default()
        .absolute()
        .left(px(FLOW_ICON + space::L))
        .top(px(y + (FLOW_ICON - FLOW_GLYPH) / 2.))
        .w(px(FLOW_PATH))
        .h(px(FLOW_GLYPH));
    crate::primitives::ambient::isolated("onboarding-import-flow", style, flow, draw_path)
}

fn draw_path(flow: &Flow, window: &mut gpui::Window, cx: &mut gpui::App) -> AnyElement {
    let time = flow.started.map(|at| {
        crate::primitives::ambient::phase(
            crate::primitives::ambient::looping("onboarding-import-flow", Some(at), window, cx),
            Duration::from_millis(IMPORT_FLOW_PERIOD_MS as u64),
        )
    });
    let ink = &flow.ink;
    let moving = time.map(|t| badges(t, flow.fade));
    let badges = moving.as_ref().map_or(&[][..], |items| items.as_slice());
    let step = (FLOW_PATH - space::XS * 2. - FLOW_DOT) / (FLOW_DOTS - 1) as f32;
    div()
        .size_full()
        .opacity_group()
        .opacity(flow.opacity)
        .children((0..FLOW_DOTS).map(|index| {
            let x = space::XS + index as f32 * step;
            div()
                .absolute()
                .left(px(x))
                .top(px((FLOW_GLYPH - FLOW_DOT) / 2.))
                .size(px(FLOW_DOT))
                .rounded_full()
                .opacity(dot_opacity(x + FLOW_DOT / 2., badges))
                .bg(ink.progress_track)
        }))
        .children(badges.iter().map(|badge| {
            parts::round_badge(ink)
                .absolute()
                .left(px(badge.x))
                .top(px(badge.lift))
                .size(px(FLOW_GLYPH))
                .opacity(badge.opacity)
                .flex()
                .items_center()
                .justify_center()
                .child(symbol(
                    flow.host.as_ref(),
                    badge.name,
                    FLOW_GLYPH_SYMBOL,
                    FLOW_GLYPH / 2.,
                    SymbolWeight::Medium,
                    ink.flow_glyph,
                ))
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_badges_mask_the_track_even_as_they_fade_in_and_out() {
        for step in 0..120 {
            let frame = badges(step as f32 / 120., 1.);
            for badge in frame {
                if badge.opacity >= 0.125 {
                    let center = badge.x + FLOW_GLYPH * 0.5;
                    assert_eq!(dot_opacity(center, &frame), 0.);
                    assert_eq!(dot_opacity(center + FLOW_GLYPH * 0.75, &frame), 1.);
                }
            }
        }
        assert_eq!(dot_opacity(24., &badges(0., 0.)), 1.);
    }
}
