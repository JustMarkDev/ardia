use std::time::Duration;

use gpui::ParentElement;
use gpui::Styled;
use gpui::{
    Bounds, Context, IntoElement, Modifiers, Pixels, Render, TestAppContext, Window, div, point, px,
};

use super::support::{Browser, InWindow, send_msg as send};
use crate::msg::Msg;

const STEP_MS: u64 = 8;

fn layered(scene: &gpui::Scene) -> usize {
    scene.quads.len()
        + scene.shadows.len()
        + scene.paths.len()
        + scene.underlines.len()
        + scene.monochrome_sprites.len()
        + scene.polychrome_sprites.len()
        + scene.groups.len()
}

fn faded_group_in(
    window: &mut Window,
    cx: &mut gpui::App,
    near: Option<Bounds<Pixels>>,
) -> Option<f32> {
    window.refresh();
    window.draw(cx).clear(cx);
    let scale = window.scale_factor();
    let near = near.map(|bounds| {
        Bounds::from_corners(
            point(
                gpui::ScaledPixels(f32::from(bounds.left()) * scale),
                gpui::ScaledPixels(f32::from(bounds.top()) * scale),
            ),
            point(
                gpui::ScaledPixels(f32::from(bounds.right()) * scale),
                gpui::ScaledPixels(f32::from(bounds.bottom()) * scale),
            ),
        )
    });
    window
        .rendered_scene()
        .groups
        .iter()
        .filter(|group| group.alpha > 0.02 && group.alpha < 0.98)
        .filter(|group| near.is_none_or(|near| group.bounds.intersects(&near)))
        .find(|group| layered(&group.content.borrow()) >= 2)
        .map(|group| group.alpha)
}

fn fades_as_one_layer(
    browser: &Browser,
    cx: &mut TestAppContext,
    selector: Option<&'static str>,
    budget_ms: u64,
) -> Option<f32> {
    let mut waited = 0;
    while waited <= budget_ms {
        let near = selector.and_then(|selector| browser.bounds(cx, selector));
        let found = cx.in_window(browser.handle.into(), |_, window, cx| {
            faded_group_in(window, cx, near)
        });
        if found.is_some() {
            return found;
        }
        step(cx);
        waited += STEP_MS;
    }
    None
}

fn step(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::advance(Duration::from_millis(STEP_MS));
    cx.executor().advance_clock(Duration::from_millis(STEP_MS));
    cx.run_until_parked();
}

fn bare_window_fades<V: Render>(cx: &mut TestAppContext, view: V) -> Option<f32> {
    let window = cx.add_window(|_, _| view);
    cx.run_until_parked();
    for _ in 0..60 {
        let found = cx.in_window(window.into(), |_, window, cx| {
            faded_group_in(window, cx, None)
        });
        if found.is_some() {
            return found;
        }
        step(cx);
    }
    None
}

fn overlapping_layers() -> gpui::Div {
    div().relative().size(px(80.)).bg(gpui::black()).child(
        div()
            .absolute()
            .left(px(10.))
            .size(px(40.))
            .bg(gpui::white()),
    )
}

#[gpui::test]
fn the_strip_hover_card_fades_as_one_layer(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    browser.new_tab(cx, "https://a.test/");
    let other = browser.new_tab(cx, "https://b.test/");
    browser.act(cx, ardia_state::Action::ActivateTab { tab: first });
    browser.keys(cx, "shift-cmd-s");
    let chip_selector: &'static str =
        Box::leak(format!("strip-tab:{}", other.as_str()).into_boxed_str());
    let chip = browser.drawn(cx, chip_selector);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(chip.center(), None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        chip.center() + point(px(1.), px(0.)),
        None,
        Modifiers::none(),
    );
    visual.run_until_parked();
    assert!(fades_as_one_layer(&browser, cx, Some("strip-hover-card"), 2000).is_some());
}

struct Rising;

impl Render for Rising {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(200.)).child(crate::primitives::appear::rise(
            "fade-rise",
            overlapping_layers(),
            crate::primitives::appear::Rise::popover(
                crate::primitives::appear::OriginX::Left,
                false,
            ),
        ))
    }
}

struct Falling;

impl Render for Falling {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(200.)).child(crate::primitives::appear::fall(
            overlapping_layers(),
            crate::primitives::appear::Rise::popover(
                crate::primitives::appear::OriginX::Left,
                false,
            ),
            0.5,
            None,
        ))
    }
}

#[gpui::test]
fn a_popover_rises_and_falls_as_one_layer(cx: &mut TestAppContext) {
    assert!(bare_window_fades(cx, Rising).is_some());
    assert_eq!(bare_window_fades(cx, Falling), Some(0.5));
}

#[gpui::test]
fn the_site_panel_closes_as_one_layer(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let toggle = || Msg::TogglePopover(ardia_state::windows::Popover::SiteControls);
    send(&browser, cx, toggle());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(1000));
    cx.run_until_parked();
    assert!(browser.bounds(cx, "site-controls").is_some());
    send(&browser, cx, toggle());
    assert!(fades_as_one_layer(&browser, cx, None, 600).is_some());
}

#[gpui::test]
fn the_command_bar_closes_as_one_layer(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://site.test/page");
    browser.redraw(cx);
    crate::sidebar::motion_clock::step_by_hand();
    browser.keys(cx, "cmd-l");
    for _ in 0..60 {
        step(cx);
    }
    browser.keys(cx, "escape");
    let faded = fades_as_one_layer(&browser, cx, None, 600);
    crate::sidebar::motion_clock::run_freely();
    assert!(faded.is_some());
}

#[gpui::test]
fn the_icon_picker_appears_as_one_layer(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser
        .state()
        .tab(browser.active().as_str())
        .expect("the tab")
        .profile_id
        .clone();
    send(
        &browser,
        cx,
        Msg::People(crate::profiles::layer::PeopleMsg::OpenIconPicker {
            profile,
            place: crate::profiles::layer::ProfilePlace::Sidebar,
        }),
    );
    cx.run_until_parked();
    assert!(fades_as_one_layer(&browser, cx, Some("icon-picker"), 600).is_some());
}

#[gpui::test]
fn the_report_sheet_appears_as_one_layer(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser
        .host
        .set_report(Some(crate::report::state::ReportView {
            window: Some(browser.window.clone()),
            ..Default::default()
        }));
    browser.redraw(cx);
    assert!(fades_as_one_layer(&browser, cx, Some("report-sheet"), 600).is_some());
}

struct Badge;

impl Render for Badge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let state = crate::mock::fresh_state();
        let p = crate::look::Look::new(&state, "w", gpui::WindowAppearance::Light).p;
        div()
            .relative()
            .size(px(120.))
            .child(crate::live::views::next_meeting_badge(&p, "5m", "fade"))
    }
}

#[gpui::test]
fn a_meeting_badge_appears_as_one_layer(cx: &mut TestAppContext) {
    assert!(bare_window_fades(cx, Badge).is_some());
}
