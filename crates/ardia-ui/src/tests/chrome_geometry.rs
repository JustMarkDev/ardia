use ardia_state::model::EffectiveLayout;
use ardia_theme::layout::{concentric_radius, lights, tab_strip};

use crate::window::layout::{
    ChromeLayout, LayoutInput, PEEK_OVERRUN, Rect, STRIP_PEEK_HEIGHT, WINDOW_CORNER_RADIUS,
    chrome_layout, strip_peek_rect,
};
use crate::window::motion::{Curve, PEEK_MOVE, dock_move};

const LAYOUTS: [EffectiveLayout; 3] = [
    EffectiveLayout::ArcSidebar,
    EffectiveLayout::Sidebar,
    EffectiveLayout::TopStrip,
];
const SIZES: [(f32, f32); 4] = [
    (640.0, 480.0),
    (1200.0, 800.0),
    (1512.0, 949.0),
    (2560.0, 1440.0),
];
const INSETS: [f32; 7] = [0.0, 1.0, 2.0, 4.0, 9.0, 10.0, 12.0];
const WINDOW_RADII: [f32; 3] = [10.0, WINDOW_CORNER_RADIUS, 26.0];
const STEPS: [f32; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
const EXACT: f32 = 0.01;

fn base(layout: EffectiveLayout, (width, height): (f32, f32), inset: f32) -> LayoutInput {
    LayoutInput {
        width,
        height,
        layout,
        inset,
        sidebar_width: 190.0,
        trailing: false,
        dock: 0.0,
        peek: 0.0,
        compact: false,
        full_screen: false,
        titled_by_desktop: false,
        page_full_screen: false,
        has_sidebar: true,
        address: crate::window::layout::AddressChrome::Field,
        window_radius: WINDOW_CORNER_RADIUS,
        window_edge_radius: WINDOW_CORNER_RADIUS,
    }
}

fn every_input() -> impl Iterator<Item = LayoutInput> {
    LAYOUTS.into_iter().flat_map(|layout| {
        SIZES.into_iter().flat_map(move |size| {
            INSETS.into_iter().flat_map(move |inset| {
                WINDOW_RADII.into_iter().flat_map(move |radius| {
                    [false, true].into_iter().flat_map(move |compact| {
                        [false, true].into_iter().map(move |trailing| LayoutInput {
                            compact,
                            trailing,
                            window_radius: radius,
                            window_edge_radius: radius,
                            ..base(layout, size, inset)
                        })
                    })
                })
            })
        })
    })
}

fn bezels(laid: &ChromeLayout) -> [f32; 4] {
    [
        laid.card.x,
        laid.card.y,
        laid.width - laid.card.right(),
        laid.height - laid.card.bottom(),
    ]
}

fn window_edge_gaps(rect: Rect, laid: &ChromeLayout) -> [f32; 4] {
    [
        rect.x,
        rect.y,
        laid.width - rect.right(),
        laid.height - rect.bottom(),
    ]
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= EXACT
}

#[test]
fn hidden_chrome_leaves_one_even_concentric_bezel_on_all_four_sides() {
    let mut checked = 0;
    for input in every_input() {
        let laid = chrome_layout(input);
        let case = format!("{input:?}");
        let inset = laid.frame.inset;
        assert!(near(inset, input.inset.max(0.0)), "{case}");
        for (side, gap) in ["left", "top", "right", "bottom"]
            .into_iter()
            .zip(bezels(&laid))
        {
            assert!(
                near(gap, inset),
                "{case}: the {side} bezel is {gap}, not the frame's {inset}"
            );
        }
        assert!(
            near(
                laid.frame.radius,
                concentric_radius(input.window_radius, inset)
            ),
            "{case}: the page corner {} is not concentric with the window corner",
            laid.frame.radius
        );
        assert!(laid.sidebar.is_none() && laid.strip.is_none(), "{case}");
        checked += 1;
    }
    assert_eq!(
        checked,
        LAYOUTS.len() * SIZES.len() * INSETS.len() * WINDOW_RADII.len() * 4
    );
}

#[test]
fn every_floating_card_rests_one_even_inset_from_the_window_with_a_concentric_corner() {
    for input in every_input() {
        let laid = chrome_layout(LayoutInput { peek: 1.0, ..input });
        let case = format!("{input:?}");
        let gap = laid.frame.peek;
        assert!(
            near(gap.left, gap.top) && near(gap.top, gap.bottom),
            "{case}: {gap:?}"
        );
        let want_radius = (input.window_radius.max(laid.frame.inset) - gap.left).max(0.0);
        assert!(
            near(gap.radius, want_radius),
            "{case}: the floating corner {} is not concentric (want {want_radius})",
            gap.radius
        );
        let strip = laid.resting_strip_peek();
        assert_eq!(
            strip,
            strip_peek_rect(laid.frame, laid.width, 1.0),
            "{case}"
        );
        let [left, top, right, _] = window_edge_gaps(strip, &laid);
        for (side, edge) in [("left", left), ("top", top), ("right", right)] {
            assert!(
                near(edge, gap.left),
                "{case}: the strip peek's {side} gap is {edge}, not {}",
                gap.left
            );
        }
        assert!(near(strip.h, STRIP_PEEK_HEIGHT), "{case}");
        if input.layout == EffectiveLayout::TopStrip {
            continue;
        }
        let peek = laid.peek.expect("a sidebar peeks");
        assert_eq!(peek, laid.resting_peek(), "{case}");
        let [left, top, right, bottom] = window_edge_gaps(peek, &laid);
        let side = if input.trailing { right } else { left };
        if near(side, laid.frame.inset) {
            assert_eq!(laid.sidebar_peek_radius(), laid.frame.radius, "{case}");
        } else {
            assert_eq!(laid.sidebar_peek_radius(), want_radius.max(8.0), "{case}");
        }
        for (name, edge) in [("side", side), ("top", top), ("bottom", bottom)] {
            assert!(
                near(edge, gap.left),
                "{case}: the sidebar peek's {name} gap is {edge}, not {}",
                gap.left
            );
        }
    }
}

#[test]
fn floating_cards_tuck_fully_off_their_edge_when_hidden() {
    for input in every_input() {
        let laid = chrome_layout(input);
        let hidden = laid.strip_peek_at(0.0);
        assert!(
            hidden.bottom() <= EXACT,
            "{input:?}: the strip peek still shows {hidden:?}"
        );
        assert!(
            near(
                laid.resting_strip_peek().y - hidden.y,
                STRIP_PEEK_HEIGHT + PEEK_OVERRUN
            ),
            "{input:?}: the strip peek travels its height plus the sidebar's overrun"
        );
        if input.layout == EffectiveLayout::TopStrip {
            continue;
        }
        let barely = chrome_layout(LayoutInput {
            peek: 0.001,
            ..input
        });
        let rect = barely.peek.expect("a sidebar starts peeking");
        let tucked = if input.trailing {
            rect.x >= laid.width - 1.0
        } else {
            rect.right() <= 1.0
        };
        assert!(tucked, "{input:?}: {rect:?}");
    }
}

fn strictly_rising(values: &[f32]) -> bool {
    values.windows(2).all(|pair| pair[1] > pair[0])
}

fn strictly_falling(values: &[f32]) -> bool {
    values.windows(2).all(|pair| pair[1] < pair[0])
}

#[test]
fn every_layout_docks_through_strictly_monotonic_rects_never_a_jump() {
    for input in every_input() {
        let steps: Vec<ChromeLayout> = STEPS
            .iter()
            .map(|&dock| chrome_layout(LayoutInput { dock, ..input }))
            .collect();
        let case = format!("{input:?}");
        let cards: Vec<Rect> = steps.iter().map(|laid| laid.card).collect();
        if input.layout == EffectiveLayout::TopStrip {
            let tops: Vec<f32> = cards.iter().map(|card| card.y).collect();
            let heights: Vec<f32> = cards.iter().map(|card| card.h).collect();
            assert!(strictly_rising(&tops), "{case}: card tops {tops:?}");
            assert!(
                strictly_falling(&heights),
                "{case}: card heights {heights:?}"
            );
            assert!(cards.iter().all(|card| near(card.x, cards[0].x)), "{case}");
            for laid in &steps[1..] {
                assert_eq!(
                    laid.strip,
                    Some(Rect::new(0.0, 0.0, laid.width, tab_strip::CARD_TOP)),
                    "{case}: the strip holds still while the card uncovers it"
                );
                assert_eq!(
                    laid.controls,
                    Some(lights::TOP_STRIP_CENTER),
                    "{case}: the window controls hold still"
                );
            }
            let alphas: Vec<f32> = steps
                .iter()
                .map(|step| step.lights_alpha(step.strip_cover(0.0)))
                .collect();
            assert!(
                alphas.windows(2).all(|pair| pair[1] >= pair[0]),
                "{case}: the lights only grow clearer as the card uncovers them: {alphas:?}"
            );
            assert_eq!(
                alphas[0],
                if input.full_screen || input.page_full_screen {
                    1.0
                } else {
                    0.0
                },
                "{case}"
            );
            assert_eq!(*alphas.last().expect("a docked step"), 1.0, "{case}");
            let shown = steps.last().expect("a docked step");
            assert!(near(shown.card.y, tab_strip::CARD_TOP), "{case}");
            assert_eq!(
                shown.strip,
                Some(Rect::new(0.0, 0.0, shown.width, tab_strip::CARD_TOP))
            );
            assert_eq!(shown.controls, Some(lights::TOP_STRIP_CENTER), "{case}");
            continue;
        }
        let widths: Vec<f32> = cards.iter().map(|card| card.w).collect();
        assert!(strictly_falling(&widths), "{case}: card widths {widths:?}");
        let shown_sidebar = steps.last().and_then(|laid| laid.sidebar);
        let edges: Vec<f32> = steps[1..]
            .iter()
            .map(|laid| {
                let sidebar = laid.sidebar.expect("a sliding sidebar");
                assert_eq!(Some(sidebar), shown_sidebar, "{case}: the sidebar moved");
                let clip = laid.sidebar_clip.expect("a sliding sidebar is clipped");
                if input.trailing {
                    -clip.x
                } else {
                    clip.right()
                }
            })
            .collect();
        assert!(strictly_rising(&edges), "{case}: sidebar edges {edges:?}");
    }
}

#[test]
fn every_floating_card_reveals_through_strictly_monotonic_rects_never_a_jump() {
    for input in every_input() {
        let case = format!("{input:?}");
        let laid = chrome_layout(input);
        let strip: Vec<f32> = STEPS
            .iter()
            .map(|&slide| laid.strip_peek_at(slide).y)
            .collect();
        assert!(strictly_rising(&strip), "{case}: strip peek tops {strip:?}");
        if input.layout == EffectiveLayout::TopStrip {
            continue;
        }
        let edges: Vec<f32> = STEPS[1..]
            .iter()
            .map(|&peek| {
                let rect = chrome_layout(LayoutInput { peek, ..input })
                    .peek
                    .expect("a peeking sidebar");
                if input.trailing { -rect.x } else { rect.x }
            })
            .collect();
        assert!(
            strictly_rising(&edges),
            "{case}: sidebar peek edges {edges:?}"
        );
    }
}

#[test]
fn the_strip_and_sidebar_share_one_reveal_and_dock_motion() {
    assert_eq!(
        crate::sidebar::tab_strip::PEEK_IN,
        PEEK_MOVE.0,
        "the strip reveals on the sidebar's clock"
    );
    assert_eq!(
        crate::sidebar::tab_strip::PEEK_OUT,
        PEEK_MOVE.0,
        "the strip dismisses on the sidebar's clock"
    );
    let samples: Vec<f32> = STEPS.iter().map(|&t| PEEK_MOVE.1.apply(t)).collect();
    assert!(strictly_rising(&samples), "{:?}: {samples:?}", PEEK_MOVE.1);
    assert_eq!((samples[0], samples[4]), (0.0, 1.0));
    let dock: Vec<f32> = STEPS.iter().map(|&t| Curve::DockSlide.apply(t)).collect();
    assert!(strictly_rising(&dock), "{dock:?}");
    for open in [true, false] {
        assert_eq!(
            dock_move(open, true, true, false),
            crate::window::motion::DockMove::Slide,
            "the classic strip docks on its own critically damped spring"
        );
    }
}

#[test]
fn a_window_that_cannot_show_tabs_never_grows_a_strip() {
    for input in every_input() {
        for dock in STEPS {
            let laid = chrome_layout(LayoutInput {
                dock,
                has_sidebar: false,
                ..input
            });
            assert!(laid.strip.is_none() && laid.sidebar.is_none(), "{input:?}");
            for gap in bezels(&laid) {
                assert!(near(gap, laid.frame.inset), "{input:?} dock {dock}");
            }
        }
    }
}
