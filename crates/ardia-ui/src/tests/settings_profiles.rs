use std::sync::Arc;
use std::time::Duration;

use ardia_state::actions::ProfilePatch;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, ProfileId};
use ardia_theme::{ProfileColor, ProfileTheme, ThemeTexture};
use gpui::{
    Bounds, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformInput, Point, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase, VisualTestContext,
    WindowAppearance, WindowHandle, point, px,
};

use super::support::settings_window;
use super::support::{InWindow, OpenWindow, bounds};
use crate::mock::MockUiHost;
use crate::settings::SettingsWindowView;
use crate::tests::support::Browser;
use crate::{UiHost, bind_global_keybindings};

fn click_at(v: &mut VisualTestContext, pos: Point<Pixels>) {
    v.simulate_click(pos, Modifiers::none());
    v.run_until_parked();
}

fn click(v: &mut VisualTestContext, sel: &str) {
    let pos = bounds(v, sel).center();
    click_at(v, pos);
}

pub(super) fn open_color_controls(v: &mut VisualTestContext) {
    let pad = bounds(v, "theme-pad").center();
    v.simulate_mouse_down(pad, MouseButton::Right, Modifiers::none());
    v.simulate_mouse_up(pad, MouseButton::Right, Modifiers::none());
    v.run_until_parked();
}

fn scroll_card(v: &mut VisualTestContext, dy: f32) {
    let position = bounds(v, "settings-card").center();
    v.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        ..Default::default()
    });
    v.run_until_parked();
}

fn open_settings(
    host: &Arc<MockUiHost>,
    cx: &mut TestAppContext,
    profiles: bool,
    scroll_y: Option<f32>,
) -> (WindowHandle<SettingsWindowView>, VisualTestContext) {
    let shared: Arc<dyn UiHost> = host.clone();
    let h = settings_window(cx, shared);
    cx.run_until_parked();
    let mut v = VisualTestContext::from_window(h.into(), cx);
    if profiles {
        click(&mut v, "settings-pane:Profiles");
    }
    if let Some(dy) = scroll_y {
        scroll_card(&mut v, dy);
    }
    (h, v)
}

fn settings(
    cx: &mut TestAppContext,
    prepare: impl FnOnce(&MockUiHost),
) -> (
    Arc<MockUiHost>,
    WindowHandle<SettingsWindowView>,
    VisualTestContext,
) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("main");
    prepare(&host);
    let (h, v) = open_settings(&host, cx, true, None);
    (host, h, v)
}

fn first_profile(host: &MockUiHost) -> ProfileId {
    host.store().snapshot().profile_order[0].clone()
}

fn set_appearance(host: &MockUiHost, appearance: &str, follow: bool) {
    let patch = SettingsPatch::new()
        .set("appearance", appearance)
        .set("spacesFollowAppearance", follow);
    host.dispatch(Action::UpdateSettings {
        patch,
        from_sync: false,
    });
}

fn set_theme(host: &MockUiHost, profile: &ProfileId, theme: Option<Arc<ProfileTheme>>) {
    let patch = ProfilePatch {
        theme: Some(theme),
        ..Default::default()
    };
    host.dispatch(Action::UpdateProfile {
        profile: profile.clone(),
        patch,
    });
}

fn theme_of(host: &MockUiHost, profile: &ProfileId) -> Option<ProfileTheme> {
    host.store()
        .snapshot()
        .profile(profile.as_str())
        .and_then(|p| p.theme.as_deref())
        .cloned()
}

fn plum_theme(grain: f64, texture: ThemeTexture) -> Arc<ProfileTheme> {
    let mut t = crate::theme_editor::preset_starting_theme(ProfileColor::Plum.spec().swatch);
    t.look.grain = grain;
    t.look.texture = texture;
    Arc::new(t)
}

fn dual_theme(mode: &str, grain: f32, l: [f32; 3], d: [f32; 3], di: f32) -> Arc<ProfileTheme> {
    let stop = |c: [f32; 3]| serde_json::json!([{"color": {"r": c[0], "g": c[1], "b": c[2], "a": 1}, "x": 0.5, "y": 0.5}]);
    Arc::new(
        serde_json::from_value(serde_json::json!({
            "mode": mode, "intensity": 0.7, "grain": grain, "texture": "grain", "translucency": 0.0,
            "stops": stop(l),
            "dark": {"intensity": di, "grain": grain, "texture": "grain", "translucency": 0.0, "stops": stop(d)}
        }))
        .expect("dual theme"),
    )
}

fn open_personalize(b: &Browser, cx: &mut TestAppContext) -> VisualTestContext {
    b.keys(cx, "cmd-t");
    b.redraw(cx);
    let mut v = b.visual(cx);
    click(&mut v, "ntp-customize");
    v
}

fn personalize_bounds(v: &mut VisualTestContext, b: &Browser, suffix: &str) -> Bounds<Pixels> {
    bounds(
        v,
        &format!("personalize-theme:{}-{suffix}", b.window.as_str()),
    )
}

fn add_profiles(host: &MockUiHost, names: &[&str]) {
    for &name in names {
        host.dispatch(Action::CreateProfile {
            name: name.to_owned(),
            color: None,
            icon: None,
        });
    }
}

fn order_names(host: &MockUiHost) -> Vec<String> {
    let s = host.store().snapshot();
    s.profile_order
        .iter()
        .filter_map(|id| s.profile(id.as_str()).map(|p| p.name.clone()))
        .collect()
}

fn mouse_event(kind: u8, position: Point<Pixels>) -> PlatformInput {
    let (modifiers, button) = (Modifiers::none(), MouseButton::Left);
    match kind {
        0 => PlatformInput::MouseDown(MouseDownEvent {
            position,
            modifiers,
            button,
            click_count: 1,
            first_mouse: false,
        }),
        1 => PlatformInput::MouseMove(MouseMoveEvent {
            position,
            modifiers,
            pressed_button: Some(button),
        }),
        _ => PlatformInput::MouseUp(MouseUpEvent {
            position,
            modifiers,
            button,
            click_count: 1,
        }),
    }
}

#[gpui::test]
fn keeping_the_readable_theme_does_not_widen_the_profile_editor(cx: &mut TestAppContext) {
    let (host, _h, mut v) = settings(cx, |h| set_appearance(h, "dark", false));
    let profile = first_profile(&host);
    let apply = |mode| {
        let t: ProfileTheme = serde_json::from_value(serde_json::json!({
            "intensity": 1, "grain": 0, "translucency": 0, "mode": mode,
            "stops": [{"color": {"r": 0.357, "g": 0.851, "b": 0.510, "a": 1}, "x": 0.28, "y": 0.6}]
        }))
        .expect("bright green");
        set_theme(&host, &profile, Some(Arc::new(t)));
    };
    apply("light");
    v.run_until_parked();
    scroll_card(&mut v, -415.);
    open_color_controls(&mut v);
    click(&mut v, "theme-profile");
    let light = bounds(&mut v, "theme-preview");
    assert!(v.debug_bounds("theme-mode-note").is_none());

    apply("dark");
    v.run_until_parked();
    let (fb, ed, note, page) = (
        bounds(&mut v, "theme-preview"),
        bounds(&mut v, "theme-editor"),
        bounds(&mut v, "theme-mode-note"),
        bounds(&mut v, "theme-preview-page"),
    );
    assert!(
        light.size.width == fb.size.width && fb.right() <= ed.right() && note.right() <= ed.right()
    );
    assert!(page.left() > fb.left() && page.right() < fb.right() && note.top() > fb.bottom());
}

#[gpui::test]
fn profile_pills_align_pick_jump_from_menu_and_reorder(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, |h| add_profiles(h, &["Work", "Side"]));
    for _ in 0..3 {
        v.run_until_parked();
        handle.update(&mut v, |_, w, _| w.refresh()).expect("open");
    }
    v.run_until_parked();
    let selected = handle
        .read_with(&v, |view, _| crate::settings::panes::selected_profile(view))
        .expect("open")
        .expect("selected");
    let pill = |id: &ProfileId| format!("profile-pill:{id}");
    let (thumb, sp) = (
        bounds(&mut v, "profile-thumb"),
        bounds(&mut v, &pill(&selected)),
    );
    assert_eq!((thumb.origin, thumb.size.width), (sp.origin, sp.size.width));

    let ids = host.store().snapshot().profile_order.clone();
    let before = order_names(&host);
    click(&mut v, &pill(&ids[1]));
    let picked = handle.read_view(cx, |view, _| view.profile.clone());
    assert_eq!(
        (picked, order_names(&host)),
        (Some(ids[1].clone()), before.clone())
    );

    let state = host.store().snapshot();
    let menu = crate::profiles::menu::profile_item_menu(&state, &ids[2], None);
    let Some(crate::popovers::context_menu::MenuEntry::Item(item)) =
        crate::popovers::context_menu::find(&menu, &["Profile Settings…"])
    else {
        panic!("no Profile Settings… item");
    };
    let shared: Arc<dyn UiHost> = host.clone();
    cx.update(|cx| {
        for m in item.msgs.clone() {
            m.deliver(shared.as_ref(), None, cx);
        }
    });
    cx.run_until_parked();
    let shown = handle.read_view(cx, |view, _| crate::settings::panes::selected_profile(view));
    assert_eq!(shown, Some(ids[2].clone()));
    v.run_until_parked();

    let (start, stop_x) = (
        bounds(&mut v, &pill(&ids[2])).center(),
        bounds(&mut v, &pill(&ids[0])).left(),
    );
    v.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    v.run_until_parked();
    let mut x = start.x;
    while x > stop_x {
        x -= px(20.);
        v.simulate_mouse_move(point(x, start.y), MouseButton::Left, Modifiers::none());
        v.run_until_parked();
    }
    v.simulate_mouse_up(point(x, start.y), MouseButton::Left, Modifiers::none());
    v.run_until_parked();
    let after = order_names(&host);
    assert_eq!(
        (after.len(), &after[0], &after[1..]),
        (before.len(), &before[2], &before[..2])
    );
}

const MORE_THAN_THE_TRAY_FITS: [&str; 7] = [
    "Work",
    "Course A",
    "Course B",
    "Research lab",
    "Writing",
    "Side project",
    "Travel",
];

fn draw_requested_frames(handle: WindowHandle<SettingsWindowView>, v: &mut VisualTestContext) {
    for _ in 0..12 {
        v.run_until_parked();
        let ran = handle
            .update(v, |_, window, cx| window.simulate_next_frame(cx))
            .expect("open");
        if ran == 0 {
            break;
        }
    }
    v.run_until_parked();
}

fn sits_inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left() && inner.right() <= outer.right()
}

fn pill_bounds(v: &mut VisualTestContext, id: &ProfileId) -> Bounds<Pixels> {
    bounds(v, &format!("profile-pill:{id}"))
}

fn swipe_tray(
    handle: WindowHandle<SettingsWindowView>,
    v: &mut VisualTestContext,
    position: Point<Pixels>,
    across: f32,
    down: f32,
) {
    v.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(across), px(down))),
        ..Default::default()
    });
    draw_requested_frames(handle, v);
}

#[gpui::test]
fn settings_opened_on_a_profile_past_the_tray_edge_shows_its_pill(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, show_last_profile);
    let ids = host.store().snapshot().profile_order.clone();
    draw_requested_frames(handle, &mut v);
    let tray = bounds(&mut v, "profile-tray");
    let first = pill_bounds(&mut v, &ids[0]);
    let shown = pill_bounds(&mut v, &ids[ids.len() - 1]);
    assert!(
        sits_inside(shown, tray),
        "the shown profile's pill sits at {shown:?}, outside the tray at {tray:?}"
    );
    assert!(
        first.left() < tray.left(),
        "the pills have to be wider than the tray"
    );
    let thumb = bounds(&mut v, "profile-thumb");
    assert_eq!(
        (thumb.origin, thumb.size.width),
        (shown.origin, shown.size.width)
    );
}

#[gpui::test]
fn swiping_sideways_on_the_tray_reaches_and_picks_the_profiles_past_its_edge(
    cx: &mut TestAppContext,
) {
    let (host, handle, mut v) = settings(cx, |host| add_profiles(host, &MORE_THAN_THE_TRAY_FITS));
    let ids = host.store().snapshot().profile_order.clone();
    let last = &ids[ids.len() - 1];
    draw_requested_frames(handle, &mut v);
    let tray = bounds(&mut v, "profile-tray");
    let hidden = pill_bounds(&mut v, last);
    assert!(
        hidden.left() > tray.right(),
        "the last pill has to start past the tray's edge"
    );
    swipe_tray(handle, &mut v, tray.center(), -2000., -1.);
    let reached = pill_bounds(&mut v, last);
    assert!(
        sits_inside(reached, tray),
        "after the swipe the last pill sits at {reached:?}, outside the tray at {tray:?}"
    );
    click_at(&mut v, reached.center());
    let picked = handle
        .read_with(&v, |view, _| view.profile.clone())
        .expect("open");
    assert_eq!(picked.as_ref(), Some(last));
}

#[gpui::test]
fn swiping_sideways_on_the_tray_keeps_the_page_in_place(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, |host| add_profiles(host, &MORE_THAN_THE_TRAY_FITS));
    let ids = host.store().snapshot().profile_order.clone();
    draw_requested_frames(handle, &mut v);
    let tray = bounds(&mut v, "profile-tray");
    let first = pill_bounds(&mut v, &ids[0]);
    for (across, down) in [(-40., 0.), (-40., -6.), (-2000., 0.), (-40., 0.)] {
        swipe_tray(handle, &mut v, tray.center(), across, down);
        let after = bounds(&mut v, "profile-tray");
        assert_eq!(
            after.top(),
            tray.top(),
            "a swipe of {across} across and {down} down moved the page"
        );
    }
    let scrolled = pill_bounds(&mut v, &ids[0]);
    assert!(scrolled.left() < first.left(), "the row has to scroll");
}

#[gpui::test]
fn a_sideways_swipe_over_a_tray_whose_pills_fit_still_scrolls_the_page(cx: &mut TestAppContext) {
    let (_host, handle, mut v) = settings(cx, |_| {});
    draw_requested_frames(handle, &mut v);
    let tray = bounds(&mut v, "profile-tray");
    swipe_tray(handle, &mut v, tray.center(), -40., 0.);
    let after = bounds(&mut v, "profile-tray");
    assert_eq!(
        after.top(),
        tray.top() - px(40.),
        "the page has to scroll as it does without the fix"
    );
}

#[gpui::test]
fn scrolling_the_page_over_the_tray_keeps_its_pills_in_place(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, |host| add_profiles(host, &MORE_THAN_THE_TRAY_FITS));
    let ids = host.store().snapshot().profile_order.clone();
    draw_requested_frames(handle, &mut v);
    let tray = bounds(&mut v, "profile-tray");
    let first = pill_bounds(&mut v, &ids[0]);
    swipe_tray(handle, &mut v, tray.center(), 0., -20.);
    let scrolled = bounds(&mut v, "profile-tray");
    let kept = pill_bounds(&mut v, &ids[0]);
    assert_eq!(
        scrolled.top(),
        tray.top() - px(20.),
        "the page has to scroll"
    );
    assert_eq!(kept.left(), first.left(), "the pills slid sideways");
}

#[gpui::test]
fn each_shown_profile_scrolls_into_the_tray_at_a_larger_interface_size(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, |host| {
        set_interface_scale(host, 1.25);
        add_profiles(host, &MORE_THAN_THE_TRAY_FITS);
    });
    let ids = host.store().snapshot().profile_order.clone();
    draw_requested_frames(handle, &mut v);
    assert_eq!(crate::scale::current(), 1.25);
    let mut clipped = Vec::new();
    for id in ids.iter() {
        handle
            .update(&mut v, |view, _, cx| {
                view.profile = Some(id.clone());
                cx.notify();
            })
            .expect("open");
        draw_requested_frames(handle, &mut v);
        let tray = bounds(&mut v, "profile-tray");
        let shown = pill_bounds(&mut v, id);
        if !sits_inside(shown, tray) {
            clipped.push(format!("{id}: {shown:?} outside {tray:?}"));
        }
    }
    set_interface_scale(&host, 1.0);
    v.run_until_parked();
    assert!(clipped.is_empty(), "{clipped:#?}");
}

fn one_gesture(
    handle: WindowHandle<SettingsWindowView>,
    v: &mut VisualTestContext,
    position: Point<Pixels>,
    steps: &[(f32, f32)],
) {
    one_paced_gesture(handle, v, position, steps, |_| {});
}

fn one_paced_gesture(
    handle: WindowHandle<SettingsWindowView>,
    v: &mut VisualTestContext,
    position: Point<Pixels>,
    steps: &[(f32, f32)],
    mut between_steps: impl FnMut(&mut VisualTestContext),
) {
    let last = steps.len();
    for (step, &(across, down)) in steps.iter().chain([(0., 0.)].iter()).enumerate() {
        let touch_phase = match step {
            0 => TouchPhase::Started,
            step if step == last => TouchPhase::Ended,
            _ => TouchPhase::Moved,
        };
        if step > 0 && step < last {
            between_steps(v);
        }
        v.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(across), px(down))),
            touch_phase,
            ..Default::default()
        });
    }
    draw_requested_frames(handle, v);
}

#[gpui::test]
fn a_mostly_downward_swipe_over_the_tray_scrolls_only_the_page(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, |host| add_profiles(host, &MORE_THAN_THE_TRAY_FITS));
    let ids = host.store().snapshot().profile_order.clone();
    draw_requested_frames(handle, &mut v);
    let tray = bounds(&mut v, "profile-tray");
    let first = pill_bounds(&mut v, &ids[0]);
    one_gesture(
        handle,
        &mut v,
        tray.center(),
        &[(-1., -8.), (-4., -3.), (-1., -8.)],
    );
    let after = bounds(&mut v, "profile-tray");
    assert_eq!(
        after.top(),
        tray.top() - px(19.),
        "every step of a downward swipe has to reach the page, sideways wobbles included"
    );
    assert_eq!(
        pill_bounds(&mut v, &ids[0]).left(),
        first.left(),
        "a downward swipe slid the pills sideways"
    );
}

#[gpui::test]
fn a_mostly_sideways_swipe_over_the_tray_scrolls_only_the_pills(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, |host| add_profiles(host, &MORE_THAN_THE_TRAY_FITS));
    let ids = host.store().snapshot().profile_order.clone();
    draw_requested_frames(handle, &mut v);
    let tray = bounds(&mut v, "profile-tray");
    let first = pill_bounds(&mut v, &ids[0]);
    one_gesture(handle, &mut v, tray.center(), &MOSTLY_SIDEWAYS);
    let after = bounds(&mut v, "profile-tray");
    assert_eq!(
        after.top(),
        tray.top(),
        "a sideways swipe let its vertical wobble move the page"
    );
    assert_eq!(
        pill_bounds(&mut v, &ids[0]).left(),
        first.left() - px(19.),
        "the pills have to follow the whole sideways swipe"
    );
}

const SCROLL_EVENT_SEPARATION: Duration = Duration::from_millis(28);

const MOSTLY_SIDEWAYS: [(f32, f32); 4] = [(-8., -1.), (-3., -4.), (0., -2.), (-8., -1.)];

#[gpui::test]
fn a_sideways_swipe_keeps_its_axis_while_the_wall_clock_stalls(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, |host| add_profiles(host, &MORE_THAN_THE_TRAY_FITS));
    let ids = host.store().snapshot().profile_order.clone();
    draw_requested_frames(handle, &mut v);
    let tray = bounds(&mut v, "profile-tray");
    let first = pill_bounds(&mut v, &ids[0]);
    one_paced_gesture(handle, &mut v, tray.center(), &MOSTLY_SIDEWAYS, |_| {
        std::thread::sleep(SCROLL_EVENT_SEPARATION * 2)
    });
    assert_eq!(
        bounds(&mut v, "profile-tray").top(),
        tray.top(),
        "a loaded machine stalling between steps split one sideways swipe into new gestures"
    );
    assert_eq!(
        pill_bounds(&mut v, &ids[0]).left(),
        first.left() - px(19.),
        "the pills have to follow the whole sideways swipe however long the test thread stalls"
    );
}

#[gpui::test]
fn a_pause_as_long_as_the_scroll_separation_starts_a_new_gesture(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, |host| add_profiles(host, &MORE_THAN_THE_TRAY_FITS));
    let ids = host.store().snapshot().profile_order.clone();
    draw_requested_frames(handle, &mut v);
    let tray = bounds(&mut v, "profile-tray");
    let first = pill_bounds(&mut v, &ids[0]);
    one_paced_gesture(handle, &mut v, tray.center(), &MOSTLY_SIDEWAYS, |v| {
        v.executor().advance_clock(SCROLL_EVENT_SEPARATION)
    });
    assert_eq!(
        bounds(&mut v, "profile-tray").top(),
        tray.top() - px(6.),
        "each step after a full separation is a new gesture, so its downward lean scrolls the page"
    );
    assert_eq!(
        pill_bounds(&mut v, &ids[0]).left(),
        first.left() - px(16.),
        "only the sideways-leaning steps reach the pills once the pauses split the swipe"
    );
}

fn show_last_profile(host: &MockUiHost) {
    add_profiles(host, &MORE_THAN_THE_TRAY_FITS);
    let state = host.store().snapshot();
    let window = state.main_window_for(None).cloned().expect("a main window");
    let profile = state.profile_order.last().cloned().expect("a last profile");
    host.dispatch(Action::SwitchProfile { window, profile });
}

fn rename(host: &MockUiHost, profile: &ProfileId, name: &str) {
    host.dispatch(Action::UpdateProfile {
        profile: profile.clone(),
        patch: ProfilePatch {
            name: Some(name.to_owned()),
            ..Default::default()
        },
    });
}

fn set_interface_scale(host: &MockUiHost, scale: f64) {
    host.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new().set("interfaceScale", serde_json::json!(scale)),
        from_sync: false,
    });
}

const A_LONG_NAME: &str = "A much longer course name that fills its pill";

#[gpui::test]
fn the_shown_profile_stays_in_the_tray_when_a_profile_before_it_grows(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, show_last_profile);
    let ids = host.store().snapshot().profile_order.clone();
    let last = &ids[ids.len() - 1];
    draw_requested_frames(handle, &mut v);
    let narrow = pill_bounds(&mut v, &ids[1]);
    assert!(sits_inside(
        pill_bounds(&mut v, last),
        bounds(&mut v, "profile-tray")
    ));
    rename(&host, &ids[1], A_LONG_NAME);
    draw_requested_frames(handle, &mut v);
    assert!(
        pill_bounds(&mut v, &ids[1]).size.width > narrow.size.width + px(40.),
        "the renamed pill has to push the shown one along"
    );
    let tray = bounds(&mut v, "profile-tray");
    let shown = pill_bounds(&mut v, last);
    assert!(
        sits_inside(shown, tray),
        "after the rename the shown profile's pill sits at {shown:?}, outside the tray at {tray:?}"
    );
}

#[gpui::test]
fn renaming_a_profile_leaves_the_row_where_the_user_scrolled_it(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, show_last_profile);
    let ids = host.store().snapshot().profile_order.clone();
    draw_requested_frames(handle, &mut v);
    let tray = bounds(&mut v, "profile-tray");
    swipe_tray(handle, &mut v, tray.center(), 2000., 0.);
    assert!(sits_inside(pill_bounds(&mut v, &ids[0]), tray));
    rename(&host, &ids[1], A_LONG_NAME);
    draw_requested_frames(handle, &mut v);
    let first = pill_bounds(&mut v, &ids[0]);
    assert!(
        sits_inside(first, bounds(&mut v, "profile-tray")),
        "a rename pulled the row back to the shown profile, away from where the user scrolled"
    );
}

#[gpui::test]
fn the_shown_profile_stays_in_the_tray_when_the_interface_grows(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, show_last_profile);
    let ids = host.store().snapshot().profile_order.clone();
    let last = &ids[ids.len() - 1];
    draw_requested_frames(handle, &mut v);
    assert!(sits_inside(
        pill_bounds(&mut v, last),
        bounds(&mut v, "profile-tray")
    ));
    set_interface_scale(&host, 1.25);
    draw_requested_frames(handle, &mut v);
    let scale = crate::scale::current();
    let tray = bounds(&mut v, "profile-tray");
    let shown = pill_bounds(&mut v, last);
    set_interface_scale(&host, 1.0);
    v.run_until_parked();
    assert_eq!(scale, 1.25);
    assert!(
        sits_inside(shown, tray),
        "at the larger size the shown profile's pill sits at {shown:?}, outside the tray at {tray:?}"
    );
}

#[gpui::test]
fn the_shown_profile_stays_in_the_tray_when_the_window_narrows(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, show_last_profile);
    let ids = host.store().snapshot().profile_order.clone();
    let last = &ids[ids.len() - 1];
    let height = v.update(|w, _| w.viewport_size().height);
    v.simulate_resize(gpui::size(px(820.), height));
    draw_requested_frames(handle, &mut v);
    let wide = bounds(&mut v, "profile-tray");
    assert!(sits_inside(pill_bounds(&mut v, last), wide));
    v.simulate_resize(gpui::size(px(700.), height));
    draw_requested_frames(handle, &mut v);
    let tray = bounds(&mut v, "profile-tray");
    assert!(
        tray.size.width < wide.size.width,
        "the tray has to narrow with the window"
    );
    let shown = pill_bounds(&mut v, last);
    assert!(
        sits_inside(shown, tray),
        "after narrowing the shown profile's pill sits at {shown:?}, outside the tray at {tray:?}"
    );
}

fn ring(v: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    v.update(|w, _| w.debug_bounds("profile-pill-ring"))
}

fn tab_into_the_tray(handle: WindowHandle<SettingsWindowView>, v: &mut VisualTestContext) {
    for _ in 0..200 {
        press(handle, v, "tab");
        if ring(v).is_some() {
            return;
        }
    }
    panic!("pressing Tab never reached a profile pill");
}

fn press(handle: WindowHandle<SettingsWindowView>, v: &mut VisualTestContext, keys: &str) {
    v.simulate_keystrokes(keys);
    draw_requested_frames(handle, v);
}

fn ringed_and_shown(v: &mut VisualTestContext, id: &ProfileId) {
    let pill = pill_bounds(v, id);
    let tray = bounds(v, "profile-tray");
    assert_eq!(ring(v), Some(pill), "the focus ring is not on {id}");
    assert!(
        sits_inside(pill, tray),
        "the focused pill {id} sits at {pill:?}, outside the tray at {tray:?}"
    );
}

#[gpui::test]
fn the_keyboard_reaches_scrolls_to_and_picks_every_profile(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, |host| add_profiles(host, &MORE_THAN_THE_TRAY_FITS));
    let ids = host.store().snapshot().profile_order.clone();
    let last = &ids[ids.len() - 1];
    draw_requested_frames(handle, &mut v);
    assert!(pill_bounds(&mut v, last).left() > bounds(&mut v, "profile-tray").right());
    tab_into_the_tray(handle, &mut v);
    ringed_and_shown(&mut v, &ids[0]);
    press(handle, &mut v, "shift-tab");
    assert_eq!(
        ring(&mut v),
        None,
        "Shift-Tab on the first pill leaves the tray"
    );
    press(handle, &mut v, "tab");
    ringed_and_shown(&mut v, &ids[0]);
    for id in ids.iter().skip(1) {
        press(handle, &mut v, "tab");
        ringed_and_shown(&mut v, id);
    }
    press(handle, &mut v, "tab");
    assert_eq!(ring(&mut v), None, "Tab on the last pill leaves the tray");
    press(handle, &mut v, "shift-tab");
    ringed_and_shown(&mut v, last);
    press(handle, &mut v, "shift-tab");
    ringed_and_shown(&mut v, &ids[ids.len() - 2]);
    press(handle, &mut v, "home");
    ringed_and_shown(&mut v, &ids[0]);
    press(handle, &mut v, "right");
    ringed_and_shown(&mut v, &ids[1]);
    press(handle, &mut v, "end");
    ringed_and_shown(&mut v, last);
    press(handle, &mut v, "space");
    let picked = handle
        .read_with(&v, |view, _| view.profile.clone())
        .expect("open");
    assert_eq!(
        picked.as_ref(),
        Some(last),
        "Space picks the focused profile"
    );
    press(handle, &mut v, "left");
    press(handle, &mut v, "enter");
    let picked = handle
        .read_with(&v, |view, _| view.profile.clone())
        .expect("open");
    assert_eq!(
        picked.as_ref(),
        Some(&ids[ids.len() - 2]),
        "Return picks the focused profile"
    );
    let shown = pill_bounds(&mut v, &ids[ids.len() - 2]);
    click_at(&mut v, shown.center());
    draw_requested_frames(handle, &mut v);
    assert_eq!(
        ring(&mut v),
        None,
        "a click must not draw the keyboard focus ring"
    );
}

#[gpui::test]
fn profile_icon_picker_shared_top_apps_and_new_tab_url(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, |h| {
        add_profiles(h, &["Side"]);
        let s = h.store().snapshot();
        h.dispatch(Action::ShareProfileData {
            profile: s.profile_order[1].clone(),
            with: s.profile_order[0].clone(),
        });
    });
    let id = first_profile(&host);
    let snap = || host.store().snapshot();
    click(&mut v, "profile-icon-change");
    let picking = handle.read_view(cx, |view, cx| view.people.read(cx).picking_for().cloned());
    assert_eq!(picking, Some(id.clone()));
    handle.with_view(cx, |view, _, cx| {
        view.people.update(cx, |l, cx| l.close(cx))
    });
    let patch = ProfilePatch {
        icon: Some(Some("🐱".to_owned())),
        ..Default::default()
    };
    host.dispatch(Action::UpdateProfile {
        profile: id.clone(),
        patch,
    });
    v.run_until_parked();
    click(&mut v, "profile-icon-remove");
    assert_eq!(
        snap().profile(id.as_str()).and_then(|p| p.icon.clone()),
        None
    );

    assert!(v.debug_bounds("profile-shared-data").is_some());
    scroll_card(&mut v, -4000.);
    click(&mut v, &format!("toggle:shareTopApps:{id}"));
    assert!(
        snap()
            .profile(id.as_str())
            .is_some_and(|p| p.share_top_apps)
    );

    let browser = Browser::open(cx);
    let patch = SettingsPatch::new().set("newTabUrl", "start.example.org");
    browser.act(
        cx,
        Action::UpdateSettings {
            patch,
            from_sync: false,
        },
    );
    let before = browser.tab_count();
    browser.keys(cx, "cmd-t");
    let active_url = browser
        .state()
        .active_tab(browser.window.as_str())
        .expect("active")
        .url
        .clone();
    assert_eq!(
        (browser.tab_count(), active_url.as_str()),
        (before + 1, "https://start.example.org")
    );
}

#[gpui::test]
fn dragging_the_settings_noise_slider_keeps_full_grain_on_the_inactive_browser_sidebar(
    cx: &mut TestAppContext,
) {
    use crate::window::browser_window::BrowserWindowView;
    let browser = Browser::open(cx);
    let second_id = browser
        .host
        .open_window(WindowKind::Main, Some("https://example.com/second"))
        .expect("second");
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let target = crate::OpenWindowTarget {
        window_id: second_id,
        ..Default::default()
    };
    let second = cx
        .update(|cx| crate::open_browser_window(shared, target, cx))
        .expect("open")
        .downcast::<BrowserWindowView>()
        .expect("view");
    let profile = first_profile(&browser.host);
    let (_h, mut v) = open_settings(&browser.host, cx, false, None);
    for w in [browser.handle.into(), second.into()] {
        VisualTestContext::from_window(w, cx).deactivate_window();
    }
    cx.run_until_parked();
    v.update(|w, _| w.activate_window());
    click(&mut v, "settings-pane:Profiles");
    scroll_card(&mut v, -450.);

    let s = bounds(&mut v, "settings-theme-noise");
    let (a, b) = (
        point(s.left() + px(8.), s.center().y),
        point(s.right() - px(2.), s.center().y),
    );
    v.simulate_mouse_down(a, MouseButton::Left, Modifiers::none());
    v.simulate_mouse_move(b, MouseButton::Left, Modifiers::none());
    v.simulate_mouse_up(b, MouseButton::Left, Modifiers::none());
    v.run_until_parked();

    let grain = |view: &BrowserWindowView| view.backdrop.shown().map_or(0.0, |s| s.grain_intensity);
    let intensities = |cx: &mut TestAppContext| {
        browser.redraw(cx);
        second.with_view(cx, |_, w, _| w.refresh());
        cx.run_until_parked();
        (
            browser.view(cx, grain),
            second.read_view(cx, |v, _| grain(v)),
        )
    };
    assert!(theme_of(&browser.host, &profile).map_or(0.0, |t| t.look.grain) > 0.9);
    let full = intensities(cx);
    assert!(full.0 > 0.7 && full.1 > 0.7, "{full:?}");

    for step in 0..5 {
        match step {
            0 => click(&mut v, "settings-pane:General"),
            1 => click(&mut v, "settings-pane:Profiles"),
            2 => v.deactivate_window(),
            3 => v.update(|w, _| w.activate_window()),
            _ => v.update(|w, _| w.remove_window()),
        }
        cx.run_until_parked();
        let (x, y) = intensities(cx);
        if step == 1 || step == 3 {
            assert!(x > 0.7 && y > 0.7, "step {step}: ({x}, {y})");
        } else if !crate::window::keeps_key_look() {
            assert!(
                x < full.0 * 0.5 && y < full.1 * 0.5,
                "step {step}: ({x}, {y}) vs {full:?}"
            );
        }
    }
}

#[gpui::test]
fn personalize_layout_cards_keep_their_bounds(cx: &mut TestAppContext) {
    use ardia_state::model::TabLayout;

    let browser = Browser::open(cx);
    let mut v = open_personalize(&browser, cx);
    let sidebar = "personalize-layout-sidebar";
    let top = "personalize-layout-top";
    let cards = |v: &mut VisualTestContext| [sidebar, top].map(|id| bounds(v, id));
    let initial = cards(&mut v);
    for (id, layout) in [(top, TabLayout::Top), (sidebar, TabLayout::Sidebar)] {
        click(&mut v, id);
        browser.redraw(cx);
        assert_eq!(
            browser
                .host
                .store()
                .snapshot()
                .tab_layout(browser.window.as_str()),
            layout
        );
        assert_eq!(cards(&mut v), initial);
    }
}

#[gpui::test]
fn personalize_noise_slider_updates_active_dark_look_on_dual_look_themes(cx: &mut TestAppContext) {
    let cases = [
        (false, "dark", [0.7, 0.8, 0.9], [0.15, 0.18, 0.28], 0.7),
        (true, "auto", [0.25, 0.35, 0.55], [0.96, 0.96, 0.96], 1.0),
    ];
    for (bright, mode, l, d, di) in cases {
        let browser = Browser::open_with(cx, |h| {
            set_appearance(h, "dark", bright);
            let p = first_profile(h);
            set_theme(h, &p, Some(dual_theme(mode, 0.0, l, d, di)));
        });
        let mut v = open_personalize(&browser, cx);
        if bright {
            assert!(!browser.view(cx, |v| v.look().dark));
        }
        let s = personalize_bounds(&mut v, &browser, "noise");
        click_at(&mut v, point(s.right() - px(2.), s.center().y));
        browser.redraw(cx);

        let stored = theme_of(&browser.host, &first_profile(&browser.host)).expect("dual");
        assert!(stored.dark.as_ref().map_or(0.0, |k| k.grain) > 0.9);
        if bright {
            assert_eq!(stored.look.grain, 0.0);
        } else {
            let shown = browser.view(cx, |v| {
                v.backdrop.shown().map_or(0.0, |s| s.grain_intensity)
            });
            assert!(shown > 0.7);
        }
    }
}

#[gpui::test]
fn texture_menus_merge_live_store_and_follow_appearance_switch(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |h| {
        h.hold_menus();
        let p = first_profile(h);
        set_theme(h, &p, Some(plum_theme(0.25, ThemeTexture::Grain)));
    });
    let mut v = open_personalize(&browser, cx);
    open_color_controls(&mut v);
    click(&mut v, "theme-finish");
    let btn = personalize_bounds(&mut v, &browser, "texture");
    click_at(&mut v, btn.center());
    let profile = first_profile(&browser.host);
    let mut synced = theme_of(&browser.host, &profile).expect("theme");
    synced.look.grain = 0.85;
    set_theme(&browser.host, &profile, Some(Arc::new(synced)));
    v.run_until_parked();
    assert!(browser.host.resolve_menu(Some("tweed".to_owned())));
    v.run_until_parked();
    let updated = theme_of(&browser.host, &profile).expect("updated");
    assert!(
        updated.look.texture == ThemeTexture::Tweed && (updated.look.grain - 0.85).abs() < 1e-5
    );

    let browser = Browser::open_with(cx, |h| {
        h.hold_menus();
        set_appearance(h, "auto", true);
        let p = first_profile(h);
        let theme = dual_theme("auto", 0.4, [0.7, 0.8, 0.9], [0.15, 0.18, 0.28], 0.7);
        set_theme(h, &p, Some(theme));
    });
    let profile = first_profile(&browser.host);
    for (use_settings, pick, want) in [
        (false, "tweed", ThemeTexture::Tweed),
        (true, "denim", ThemeTexture::Denim),
    ] {
        let (_h, mut v, btn) = if use_settings {
            let (h, mut v) = open_settings(&browser.host, cx, false, None);
            v.simulate_appearance_change(WindowAppearance::Light);
            click(&mut v, "settings-pane:Profiles");
            scroll_card(&mut v, -450.);
            open_color_controls(&mut v);
            click(&mut v, "theme-finish");
            let b = bounds(&mut v, "settings-theme-texture");
            (Some(h), v, b)
        } else {
            browser.keys(cx, "cmd-t");
            browser.redraw(cx);
            let mut v = browser.visual(cx);
            v.simulate_appearance_change(WindowAppearance::Light);
            click(&mut v, "ntp-customize");
            open_color_controls(&mut v);
            click(&mut v, "theme-finish");
            let b = personalize_bounds(&mut v, &browser, "texture");
            (None, v, b)
        };
        click_at(&mut v, btn.center());
        v.simulate_appearance_change(WindowAppearance::Dark);
        assert!(browser.host.resolve_menu(Some(pick.to_owned())));
        v.run_until_parked();
        let after = theme_of(&browser.host, &profile).expect("dual");
        assert_eq!(
            (after.dark.as_ref().map(|d| d.texture), after.look.texture),
            (Some(want), ThemeTexture::Grain)
        );
    }
}

#[gpui::test]
fn floating_sidebar_holds_active_vibrancy_during_theme_key_look_hold(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |h| {
        let p = first_profile(h);
        set_theme(h, &p, Some(plum_theme(1.0, ThemeTexture::Grain)));
    });
    browser.visual(cx).set_composites_visual_effects(true);
    browser.keys(cx, "cmd-s");
    browser.update(cx, |v, _, _| v.snap_dock(0.0));
    browser.redraw(cx);
    let mut bv = browser.visual(cx);
    for x in [300., 1.] {
        bv.simulate_mouse_move(point(px(x), px(400.)), None, Modifiers::none());
    }
    bv.run_until_parked();
    browser.update(cx, |v, _, _| v.peek.snap(1.0));
    browser.redraw(cx);

    let (_h, mut sv) = open_settings(&browser.host, cx, false, None);
    browser.visual(cx).deactivate_window();
    cx.run_until_parked();
    sv.update(|w, _| w.activate_window());
    click(&mut sv, "settings-pane:Profiles");

    let peek_state = |cx: &mut TestAppContext| {
        browser.redraw(cx);
        let p = browser.drawn(cx, "peek-sidebar");
        cx.in_window(browser.handle.into(), |_, w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
            let s = w.scale_factor();
            let near = |a: gpui::ScaledPixels, c: Pixels| (a.0 / s - f32::from(c)).abs() <= 1.0;
            w.rendered_scene()
                .visual_effect_regions
                .iter()
                .find(|r| {
                    let b = r.bounds;
                    near(b.origin.x, p.origin.x)
                        && near(b.origin.y, p.origin.y)
                        && near(b.size.width, p.size.width)
                        && near(b.size.height, p.size.height)
                })
                .map(|r| r.state)
                .expect("region")
        })
    };
    assert_eq!(peek_state(cx), gpui::VisualEffectState::Active);
    click(&mut sv, "settings-pane:General");
    if !crate::window::keeps_key_look() {
        let want = gpui::VisualEffectState::FollowsWindowActiveState;
        assert_eq!(peek_state(cx), want);
    }
}

#[gpui::test]
fn noise_slider_at_zero_preserves_untouched_clears_unsaved_and_keeps_synced_themes(
    cx: &mut TestAppContext,
) {
    let synced = plum_theme(0.65, ThemeTexture::Tweed);
    for use_settings in [false, true] {
        let browser = Browser::open(cx);
        let profile = first_profile(&browser.host);
        let untouched = || {
            browser
                .state()
                .profile(profile.as_str())
                .is_some_and(|p| p.theme.is_none() && !p.theme_cleared)
        };
        assert!(untouched());

        let (_h, mut v, slider) = if use_settings {
            let (h, mut v) = open_settings(&browser.host, cx, true, Some(-450.));
            let s = bounds(&mut v, "settings-theme-noise");
            (Some(h), v, s)
        } else {
            let mut v = open_personalize(&browser, cx);
            let s = personalize_bounds(&mut v, &browser, "noise");
            (None, v, s)
        };
        let zero = point(slider.left() + px(1.), slider.center().y);
        let high = point(slider.right() - px(2.), slider.center().y);

        click_at(&mut v, zero);
        assert!(untouched());

        v.update(|w, cx| {
            w.dispatch_event(mouse_event(0, high), cx);
            assert!(untouched());
            w.dispatch_event(mouse_event(1, zero), cx);
            w.dispatch_event(mouse_event(2, zero), cx);
        });
        v.run_until_parked();
        assert!(theme_of(&browser.host, &profile).is_none());

        click_at(&mut v, high);
        assert!(
            theme_of(&browser.host, &profile).is_some_and(|theme| theme.look.grain > 0.9),
            "releasing on the grain track saves the grain"
        );
        set_theme(&browser.host, &profile, None);
        v.run_until_parked();

        let sync_zero =
            |v: &mut VisualTestContext, rect: Bounds<Pixels>, want: &Arc<ProfileTheme>| {
                let z = point(rect.left() + px(1.), rect.center().y);
                v.update(|w, cx| {
                    set_theme(&browser.host, &profile, Some(Arc::clone(want)));
                    w.dispatch_event(mouse_event(0, z), cx);
                    w.dispatch_event(mouse_event(2, z), cx);
                });
                v.run_until_parked();
                let after = browser.state().profile(profile.as_str()).cloned().unwrap();
                assert!(after.theme.as_deref() == Some(want.as_ref()) && !after.theme_cleared);
            };
        sync_zero(&mut v, slider, &synced);
        if use_settings {
            set_theme(
                &browser.host,
                &profile,
                Some(plum_theme(0.0, ThemeTexture::Tweed)),
            );
            v.run_until_parked();
            let rect = bounds(&mut v, "settings-theme-noise");
            sync_zero(&mut v, rect, &plum_theme(0.55, ThemeTexture::Denim));
        }
    }
}

fn open_profile_menu(v: &mut VisualTestContext, profile: &ProfileId) {
    let at = pill_bounds(v, profile).center();
    v.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    v.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    v.run_until_parked();
}

#[gpui::test]
fn fitted_popup_profile_choices_keep_the_clicked_profile(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, |h| add_profiles(h, &["Work"]));
    assert!(!host.native_menus());
    draw_requested_frames(handle, &mut v);
    let profile = host.store().snapshot().profile_order[1].clone();
    open_profile_menu(&mut v, &profile);
    click(&mut v, "menu-item:color");
    let selected = host
        .store()
        .snapshot()
        .profile(profile.as_str())
        .unwrap()
        .color
        .preset()
        .key();
    let check = bounds(&mut v, &format!("menu-item:color:{selected}:check"));
    let swatch = bounds(&mut v, &format!("menu-item:color:{selected}:swatch"));
    assert!(check.right() <= swatch.left());
    click(&mut v, "menu-item:color:green");
    assert_eq!(
        host.store()
            .snapshot()
            .profile(profile.as_str())
            .unwrap()
            .color
            .preset(),
        ProfileColor::Green
    );
    assert!(
        v.update(|w, _| w.debug_bounds("menu-item:color:green"))
            .is_none()
    );
}

#[gpui::test]
fn fitted_popup_settings_texture(cx: &mut TestAppContext) {
    let (host, _, mut v) = settings(cx, |_| {});
    assert!(!host.native_menus());
    scroll_card(&mut v, -450.);
    open_color_controls(&mut v);
    click(&mut v, "theme-finish");
    click(&mut v, "settings-theme-texture");
    click(&mut v, "menu-item:denim");
    assert_eq!(
        theme_of(&host, &first_profile(&host)).unwrap().look.texture,
        ThemeTexture::Denim
    );
}

#[gpui::test]
fn fitted_popup_empty_arc_menu_ignores_enter_and_closes_on_escape(cx: &mut TestAppContext) {
    let (_, _, mut v) = settings(cx, |_| {});
    scroll_card(&mut v, -450.);
    open_color_controls(&mut v);
    click(&mut v, "theme-profile");
    click(&mut v, "theme-import-arc");
    v.simulate_keystrokes("enter");
    v.run_until_parked();
    bounds(&mut v, "menu-item:none");
    v.simulate_keystrokes("escape");
    v.run_until_parked();
    assert!(v.update(|w, _| w.debug_bounds("menu-item:none")).is_none());
}

#[gpui::test]
fn fitted_popup_personalize_texture(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |_| {});
    let mut v = open_personalize(&browser, cx);
    open_color_controls(&mut v);
    click(&mut v, "theme-finish");
    let btn = personalize_bounds(&mut v, &browser, "texture");
    click_at(&mut v, btn.center());
    click(&mut v, "menu-item:tweed");
    assert_eq!(
        theme_of(&browser.host, &first_profile(&browser.host))
            .unwrap()
            .look
            .texture,
        ThemeTexture::Tweed
    );
}

#[gpui::test]
fn native_popup_profile_and_texture_keep_host_choices(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, |h| h.hold_menus());
    assert!(host.native_menus());
    draw_requested_frames(handle, &mut v);
    let profile = first_profile(&host);
    open_profile_menu(&mut v, &profile);
    assert!(host.resolve_menu(Some("color:green".into())));
    v.run_until_parked();
    assert_eq!(
        host.store()
            .snapshot()
            .profile(profile.as_str())
            .unwrap()
            .color
            .preset(),
        ProfileColor::Green
    );
    scroll_card(&mut v, -450.);
    open_color_controls(&mut v);
    click(&mut v, "theme-finish");
    click(&mut v, "settings-theme-texture");
    assert!(host.resolve_menu(None));
    v.run_until_parked();
    assert!(v.update(|w, _| w.debug_bounds("fitted-popup")).is_none());
}

#[gpui::test]
fn fitted_popup_find_dismisses_the_menu_and_keeps_search_focused(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx, |_| {});
    v.update(|window, _| window.activate_window());
    draw_requested_frames(handle, &mut v);
    open_profile_menu(&mut v, &first_profile(&host));
    bounds(&mut v, "menu-item:rename");
    v.simulate_keystrokes(&super::support::chord("cmd-f"));
    v.run_until_parked();
    assert!(handle.with_view(cx, |view, window, cx| {
        view.search.read(cx).is_focused(window)
    }));
    assert!(v.update(|w, _| w.debug_bounds("fitted-popup")).is_none());
    v.simulate_keystrokes("escape");
    v.run_until_parked();
    assert!(!handle.with_view(cx, |view, window, cx| {
        view.search.read(cx).is_focused(window)
    }));
}
