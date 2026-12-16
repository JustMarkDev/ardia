use ardia_state::ProfileId;
use gpui::TestAppContext;

use super::support::{Browser, InWindow, send_and_park as send};
use crate::msg::Msg;
use crate::profiles::layer::{PeopleMsg, ProfilePlace};

fn people<R>(
    browser: &Browser,
    cx: &mut TestAppContext,
    read: impl FnOnce(&crate::profiles::layer::PeopleLayer) -> R,
) -> R {
    let layer = browser.view(cx, |view| view.people.clone());
    layer.read_with(cx, |layer, _| read(layer))
}

#[gpui::test]
fn new_profile_opens_the_sheet_and_creates_and_switches(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    send(&browser, cx, Msg::command("newProfile"));
    assert!(people(&browser, cx, |layer| layer.creating()));
    assert!(browser.bounds(cx, "create-profile").is_some());
    browser.typed(cx, "Work");
    browser.keys(cx, "enter");
    let state = browser.state();
    assert_eq!(state.profile_order.len(), 2);
    let created = state.profile_order.last().cloned().expect("a new profile");
    assert_eq!(
        state.profile(created.as_str()).map(|p| p.name.as_str()),
        Some("Work")
    );
    assert_eq!(
        state
            .window(browser.window.as_str())
            .map(|w| w.profile_id.clone()),
        Some(created)
    );
    assert!(!people(&browser, cx, |layer| layer.is_open()));
}

#[gpui::test]
fn escape_cancels_the_create_sheet(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    send(&browser, cx, Msg::command("newProfile"));
    browser.keys(cx, "escape");
    assert!(!people(&browser, cx, |layer| layer.is_open()));
    assert_eq!(browser.state().profile_order.len(), 1);
}

#[gpui::test]
fn rename_sheet_commits_a_trimmed_name(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let id = ProfileId::default_profile();
    send(&browser, cx, Msg::People(PeopleMsg::Rename(id.clone())));
    assert_eq!(
        people(&browser, cx, |layer| layer.renaming().cloned()),
        Some(id.clone())
    );
    browser.typed(cx, "  Home  ");
    browser.keys(cx, "enter");
    assert_eq!(
        browser.state().profile(id.as_str()).map(|p| p.name.clone()),
        Some("Home".to_owned())
    );
}

#[gpui::test]
fn icon_picker_searches_and_sets_the_profile_icon(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let id = ProfileId::default_profile();
    send(
        &browser,
        cx,
        Msg::People(PeopleMsg::OpenIconPicker {
            profile: id.clone(),
            place: ProfilePlace::Sidebar,
        }),
    );
    assert_eq!(
        people(&browser, cx, |layer| layer.picking_for().cloned()),
        Some(id.clone())
    );
    assert!(browser.bounds(cx, "icon-picker").is_some());
    assert!(browser.bounds(cx, "icon-grid").is_some());
    browser.typed(cx, "rocket");
    browser.keys(cx, "enter");
    assert_eq!(
        browser
            .state()
            .profile(id.as_str())
            .and_then(|p| p.icon.clone()),
        Some("🚀".to_owned())
    );
    assert!(!people(&browser, cx, |layer| layer.is_open()));
}

#[gpui::test]
fn app_menu_commands_reach_the_window(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        ardia_state::Action::SetPopover {
            window: browser.window.clone(),
            popover: Some(ardia_state::windows::Popover::Custom(
                "command:newProfile".into(),
            )),
        },
    );
    browser.redraw(cx);
    assert!(people(&browser, cx, |layer| layer.creating()));
    assert_eq!(
        browser
            .state()
            .window(browser.window.as_str())
            .and_then(|w| w.chrome.popover.clone()),
        None
    );
}

#[gpui::test]
fn sharing_links_the_new_profile_to_the_chosen_data(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    send(&browser, cx, Msg::command("newProfile"));
    let layer = browser.view(cx, |view| view.people.clone());
    layer.update(cx, |layer, cx| layer.set_share(true, cx));
    browser.typed(cx, "Shared");
    browser.keys(cx, "enter");
    let state = browser.state();
    let created = state.profile_order.last().cloned().expect("a profile");
    let profile = state.profile(created.as_str()).expect("created");
    assert_eq!(
        profile.data_id.as_deref(),
        Some(ProfileId::default_profile().as_str())
    );
}

fn widest_quad_in(
    browser: &Browser,
    cx: &mut TestAppContext,
    area: gpui::Bounds<gpui::Pixels>,
) -> f32 {
    let visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.run_until_parked();
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .filter(|quad| quad.background.as_solid().is_some_and(|fill| fill.a > 0.0))
            .map(|quad| {
                let b = quad.bounds;
                (
                    b.origin.x.0 / scale,
                    b.origin.y.0 / scale,
                    b.size.width.0 / scale,
                    b.size.height.0 / scale,
                )
            })
            .filter(|(x, y, w, h)| {
                *x >= f32::from(area.left()) - 1.0
                    && *y >= f32::from(area.top()) - 1.0
                    && x + w <= f32::from(area.right()) + 1.0
                    && y + h <= f32::from(area.bottom()) + 1.0
            })
            .map(|(_, _, w, _)| w)
            .fold(0.0, f32::max)
    })
}

fn switcher_cell_width(browser: &Browser, cx: &mut TestAppContext, id: &ProfileId) -> f32 {
    let selector: &'static str = Box::leak(format!("profile-dot:{id}").into_boxed_str());
    let cell = browser.drawn(cx, selector);
    f32::from(cell.size.width)
}

#[gpui::test]
fn the_active_profile_keeps_its_icon_when_the_others_fall_back_to_dots(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    for name in ["Work", "Home", "Gym", "Music", "Travel", "Games", "Study"] {
        browser.act(
            cx,
            ardia_state::Action::CreateProfile {
                name: name.into(),
                color: None,
                icon: Some("🏠".into()),
            },
        );
    }
    let order = browser.state().profile_order.clone();
    assert!(
        order.len() >= 8,
        "eight profiles overflow the default footer"
    );
    let active = order[3].clone();
    browser.act(
        cx,
        ardia_state::Action::SwitchProfile {
            window: browser.window.clone(),
            profile: active.clone(),
        },
    );
    browser.redraw(cx);
    let icon_cell = crate::sidebar::footer::switcher_cell(true);
    let dot_cell = crate::sidebar::footer::switcher_cell(false);
    assert_eq!(
        switcher_cell_width(&browser, cx, &active),
        icon_cell,
        "the profile you are in keeps its icon"
    );
    for id in order.iter().filter(|id| **id != active) {
        assert_eq!(
            switcher_cell_width(&browser, cx, id),
            dot_cell,
            "{id} falls back to a dot"
        );
    }
}

#[gpui::test]
fn a_pressed_profile_dot_shrinks_on_the_press_like_the_old_switcher(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        ardia_state::Action::CreateProfile {
            name: "Work".into(),
            color: Some(ardia_theme::ProfileColor::Green),
            icon: None,
        },
    );
    browser.redraw(cx);
    let mark = browser.drawn(cx, "profile-dot-mark");
    let rest = widest_quad_in(&browser, cx, mark);
    assert!(rest > 0.0, "the dot paints");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(
        mark.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    let pressed = widest_quad_in(&browser, cx, mark);
    let wanted = rest * crate::primitives::tokens::press_scale::ICON;
    assert!(
        (pressed - wanted).abs() < 0.05,
        "the held dot shrinks to {wanted}, got {pressed} (rest {rest})"
    );
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_up(
        mark.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    assert!((widest_quad_in(&browser, cx, mark) - rest).abs() < 0.05);
}
