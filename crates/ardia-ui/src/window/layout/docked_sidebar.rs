use super::{ChromeLayout, HeldPageSpans, LayoutInput, PEEK_OVERRUN, Rect, ease, resting_peek};
use ardia_theme::layout::PageFrame;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FloatMorph {
    pub float: f32,
    pub peek: f32,
}

pub(super) struct Placed {
    pub sidebar: Option<Rect>,
    pub clip: Option<Rect>,
    pub peek: Option<Rect>,
    pub float: f32,
    pub float_peek: f32,
    pub light_spot: Option<[f32; 2]>,
}

pub(super) fn place(
    input: &LayoutInput,
    morph: FloatMorph,
    frame: PageFrame,
    lights_center: [f32; 2],
) -> Placed {
    let width = input.width.max(1.0);
    let height = input.height.max(1.0);
    let sidebar_width = input.sidebar_width.max(0.0);
    let (dock, peek) = (ease(input.dock), ease(input.peek));
    let (float, float_peek) = (ease(morph.float), ease(morph.peek));
    let docked = if input.trailing {
        Rect::new(width - sidebar_width, 0.0, sidebar_width, height)
    } else {
        Rect::new(0.0, 0.0, sidebar_width, height)
    };
    let sidebar = (dock > 0.0 && float <= 0.0).then_some(docked);
    let clip = sidebar.map(|rect| {
        let shown = (sidebar_width * dock).clamp(0.0, rect.w);
        if input.trailing {
            Rect::new(rect.right() - shown, 0.0, shown, height)
        } else {
            Rect::new(rect.x, 0.0, shown, height)
        }
    });
    let light_spot = clip.map(|clip| {
        let x = if input.trailing {
            let lead = crate::sidebar::header::mac_lights_lead();
            (docked.x + lights_center[0]).max(clip.x + lead)
        } else {
            let room = crate::sidebar::header::mac_lights_end() - lights_center[0];
            lights_center[0].min(clip.right() - room)
        };
        [x, lights_center[1]]
    });
    let peek_at = |shown: f32| {
        let rest = resting_peek(frame, width, height, sidebar_width, input.trailing);
        let shift = (1.0 - shown) * (sidebar_width + PEEK_OVERRUN);
        let x = if input.trailing {
            rest.x + shift
        } else {
            rest.x - shift
        };
        Rect { x, ..rest }
    };
    let floating = if float > 0.0 {
        let from = peek_at(float_peek);
        let toward = |docked: f32, floating: f32| docked + (floating - docked) * float;
        Some(Rect::new(
            toward(docked.x, from.x),
            toward(docked.y, from.y),
            sidebar_width,
            toward(docked.h, from.h),
        ))
    } else {
        (dock < 1.0 && peek > 0.0).then(|| peek_at(peek))
    };
    Placed {
        sidebar,
        clip,
        peek: floating,
        float,
        float_peek: if float > 0.0 { float_peek } else { 0.0 },
        light_spot,
    }
}

impl ChromeLayout {
    pub fn sidebar_uncovered(&self) -> bool {
        self.sidebar
            .zip(self.sidebar_clip)
            .is_some_and(|(sidebar, clip)| clip.w >= sidebar.w - 0.5)
    }

    pub fn same_beside_a_moving_card(&self, other: &Self) -> bool {
        let without_card = |layout: &Self| Self {
            card: Rect {
                x: 0.0,
                w: 0.0,
                ..layout.card
            },
            held: HeldPageSpans::new(Rect::default(), 0.0),
            lights: None,
            controls: None,
            caption_corner: None,
            resize: None,
            sidebar_clip: layout.sidebar_clip.filter(|_| layout.sidebar_uncovered()),
            ..*layout
        };
        without_card(self) == without_card(other)
    }
}
