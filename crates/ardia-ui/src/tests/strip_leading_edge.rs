use ardia_state::actions::NewTab;
use ardia_state::model::TabLayout;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, TabId};
use gpui::{Bounds, Pixels, ScaledPixels, Scene, TestAppContext, point};

use super::support::{Browser, FRAME, InWindow, SteppedClock, tab_selector as selector};
use crate::UiHost;

const DISSOLVED: f32 = 0.08;

fn strip_scrolled_to_the_end(cx: &mut TestAppContext, mode: &str) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    browser.set_tab_layout(cx, TabLayout::Top);
    browser.patch(cx, SettingsPatch::new().set("tabStripMode", mode));
    let mut tabs = vec![browser.active()];
    for i in 0..29 {
        let out = browser
            .host
            .store()
            .dispatch(Action::NewTab {
                window: browser.window.clone(),
                tab: NewTab {
                    url: Some(format!("https://site{i}.example/page")),
                    background: false,
                    ..NewTab::default()
                },
            })
            .expect("a tab");
        tabs.push(out.tab.expect("a tab id"));
    }
    cx.run_until_parked();
    browser.redraw(cx);
    browser.settle_strip(cx);
    for _ in 0..60 {
        crate::sidebar::motion_clock::advance(FRAME);
        browser.redraw(cx);
    }
    (browser, tabs)
}

fn scroll_a_favicon_onto_the_leading_edge(
    cx: &mut TestAppContext,
    browser: &Browser,
    tabs: &[TabId],
    edge: Pixels,
) {
    let hidden = tabs
        .iter()
        .filter_map(|tab| browser.bounds(cx, selector("strip-icon", tab)))
        .filter(|icon| icon.center().x < edge)
        .max_by(|a, b| f32::from(a.center().x).total_cmp(&f32::from(b.center().x)))
        .expect("a favicon scrolled past the leading edge");
    let strip = crate::sidebar::tab_strip::scroll_handle(&browser.window);
    let offset = strip.offset();
    strip.set_offset(point(offset.x + (edge - hidden.center().x), offset.y));
    browser.redraw(cx);
    browser.settle_strip(cx);
}

struct Piece {
    look: String,
    bounds: Bounds<ScaledPixels>,
    shown: Bounds<ScaledPixels>,
    alpha: f32,
}

fn painted_pieces(scene: &Scene, inherited: f32, out: &mut Vec<Piece>) {
    let mut push =
        |look: String, bounds: Bounds<ScaledPixels>, mask: Bounds<ScaledPixels>, alpha: f32| {
            out.push(Piece {
                look,
                bounds,
                shown: bounds.intersect(&mask),
                alpha: alpha * inherited,
            })
        };
    for quad in &scene.quads {
        let Some(fill) = quad.background.as_solid() else {
            continue;
        };
        let look = format!("quad {:?} {:?}", quad.bounds.size, fill.alpha(1.0));
        push(look, quad.bounds, quad.content_mask.bounds, fill.a);
    }
    for sprite in &scene.monochrome_sprites {
        push(
            format!("{:?}", sprite.tile),
            sprite.bounds,
            sprite.content_mask.bounds,
            sprite.color.a,
        );
    }
    for sprite in &scene.polychrome_sprites {
        push(
            format!("{:?}", sprite.tile),
            sprite.bounds,
            sprite.content_mask.bounds,
            sprite.opacity,
        );
    }
    for group in &scene.groups {
        painted_pieces(&group.content.borrow(), inherited * group.alpha, out);
    }
}

fn ink_at_the_leading_edge(
    browser: &Browser,
    cx: &mut TestAppContext,
    icon: Bounds<Pixels>,
    edge: Pixels,
) -> Vec<f32> {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let column = f32::from(edge) * scale + 0.5;
        let scaled = |at: Pixels, slack: f32| f32::from(at) * scale + slack;
        let inside_icon = |bounds: &Bounds<ScaledPixels>| {
            bounds.left().0 >= scaled(icon.left(), -2.0)
                && bounds.right().0 <= scaled(icon.right(), 2.0)
                && bounds.top().0 >= scaled(icon.top(), -2.0)
                && bounds.bottom().0 <= scaled(icon.bottom(), 2.0)
        };
        let mut pieces = Vec::new();
        painted_pieces(window.rendered_scene(), 1.0, &mut pieces);
        let unfaded = |look: &str| {
            pieces
                .iter()
                .filter(|piece| piece.look == look)
                .map(|piece| piece.alpha)
                .fold(0.0_f32, f32::max)
        };
        pieces
            .iter()
            .filter(|piece| {
                piece.alpha > 0.0
                    && inside_icon(&piece.bounds)
                    && piece.shown.left().0 <= column
                    && piece.shown.right().0 > column
            })
            .map(|piece| piece.alpha / unfaded(&piece.look))
            .collect()
    })
}

#[gpui::test]
fn a_tab_scrolled_partly_past_the_strips_leading_edge_dissolves_instead_of_being_cut(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    for mode in ["simple", "genius"] {
        let (browser, tabs) = strip_scrolled_to_the_end(cx, mode);
        let clip = browser.drawn(cx, "tab-strip-clip");
        scroll_a_favicon_onto_the_leading_edge(cx, &browser, &tabs, clip.left());
        let cut = tabs
            .iter()
            .filter_map(|tab| {
                let icon = browser.bounds(cx, selector("strip-icon", tab))?;
                (icon.left() < clip.left() && icon.right() > clip.left()).then_some((tab, icon))
            })
            .next();
        let Some((tab, icon)) = cut else {
            panic!("{mode}: a favicon straddles the strip's leading edge at {clip:?}");
        };
        let shown = ink_at_the_leading_edge(&browser, cx, icon, clip.left());
        assert!(
            !shown.is_empty(),
            "{mode}: {tab:?} paints its favicon across the leading edge"
        );
        let strongest = shown.iter().copied().fold(0.0_f32, f32::max);
        assert!(
            strongest <= DISSOLVED,
            "{mode}: the favicon of {tab:?} is cut at the leading edge at {strongest:.2} of its ink, so a hard sliver shows"
        );
        browser.update(cx, |_, window, _| window.remove_window());
        cx.run_until_parked();
    }
}
