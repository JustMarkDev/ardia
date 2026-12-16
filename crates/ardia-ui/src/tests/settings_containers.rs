use std::sync::Arc;

use ardia_state::ProfileId;
use ardia_state::windows::WindowKind;
use gpui::{
    Modifiers, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, WindowHandle, point, px,
};

use super::support::settings_window;
use super::support::{OpenWindow, bounds};
use crate::mock::MockUiHost;
use crate::settings::SettingsWindowView;
use crate::{UiHost, bind_global_keybindings};

fn click(v: &mut VisualTestContext, sel: &str) {
    let pos = bounds(v, sel).center();
    v.simulate_click(pos, Modifiers::none());
    v.run_until_parked();
}

fn scroll_to(v: &mut VisualTestContext, sel: &str) {
    for _ in 0..12 {
        let target = v.update(|w, _| w.debug_bounds(sel));
        let viewport = bounds(v, "settings-card");
        if target.is_some_and(|target| {
            target.origin.y >= viewport.origin.y
                && target.origin.y + target.size.height <= viewport.origin.y + viewport.size.height
        }) {
            return;
        }
        let position = viewport.center();
        let delta = target
            .map(|target| {
                if target.origin.y < viewport.origin.y {
                    px(400.)
                } else {
                    px(-400.)
                }
            })
            .unwrap_or(px(-400.));
        v.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), delta)),
            ..Default::default()
        });
        v.run_until_parked();
    }
}

fn settings(
    cx: &mut TestAppContext,
) -> (
    Arc<MockUiHost>,
    WindowHandle<SettingsWindowView>,
    VisualTestContext,
) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("main");
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = settings_window(cx, shared);
    cx.run_until_parked();
    let mut v = VisualTestContext::from_window(handle.into(), cx);
    click(&mut v, "settings-pane:Profiles");
    (host, handle, v)
}

fn profile(host: &MockUiHost) -> ProfileId {
    host.store().snapshot().profile_order[0].clone()
}

fn names(host: &MockUiHost) -> Vec<String> {
    let snapshot = host.store().snapshot();
    let id = snapshot.profile_order[0].clone();
    snapshot
        .profile(id.as_str())
        .expect("profile")
        .containers
        .iter()
        .map(|c| c.name.clone())
        .collect()
}

fn command(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>, name: &'static str) {
    handle.with_view(cx, |view, window, cx| {
        view.run_container_command(name, window, cx)
    });
    cx.run_until_parked();
}

#[gpui::test]
fn the_four_default_containers_are_listed(cx: &mut TestAppContext) {
    let (host, _, mut v) = settings(cx);
    assert_eq!(names(&host), ["Personal", "Work", "Banking", "Shopping"]);
    let snapshot = host.store().snapshot();
    let found = snapshot.profile(profile(&host).as_str()).expect("profile");
    for container in &found.containers {
        let sel = format!("container:{}", container.id.as_str());
        scroll_to(&mut v, &sel);
        assert!(v.update(|w, _| w.debug_bounds(&sel)).is_some(), "{sel}");
    }
}

#[gpui::test]
fn adding_a_container_dispatches_create_with_a_trimmed_name(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx);
    scroll_to(&mut v, "container-name-field");
    command(cx, handle, "settings:containerAdd");
    command(cx, handle, "settings:containerSave");
    assert!(v.update(|w, _| w.debug_bounds("container-error")).is_some());
    assert_eq!(names(&host).len(), 4);
    cx.simulate_input(handle.into(), "  Gym  ");
    cx.run_until_parked();
    command(cx, handle, "settings:containerSave");
    let all = names(&host);
    assert_eq!(all.len(), 5);
    assert_eq!(all.last().map(String::as_str), Some("Gym"));
}

#[gpui::test]
fn removing_a_container_dispatches_delete(cx: &mut TestAppContext) {
    let (host, _, mut v) = settings(cx);
    let snapshot = host.store().snapshot();
    let found = snapshot.profile(profile(&host).as_str()).expect("profile");
    let victim = found.containers[1].id.as_str().to_owned();
    let sel = format!("container-remove:{victim}");
    scroll_to(&mut v, &sel);
    host.set_confirm_answer(false);
    click(&mut v, &sel);
    assert_eq!(names(&host).len(), 4, "declining keeps the container");
    host.set_confirm_answer(true);
    click(&mut v, &sel);
    let after = host.store().snapshot();
    let left = &after
        .profile(profile(&host).as_str())
        .expect("profile")
        .containers;
    assert_eq!(left.len(), 3);
    assert!(left.iter().all(|c| c.id.as_str() != victim));
}

#[gpui::test]
fn the_tab_indicator_radio_patches_the_setting(cx: &mut TestAppContext) {
    let (host, _, mut v) = settings(cx);
    scroll_to(&mut v, "card:profiles.containerIndicator:lines");
    click(&mut v, "card:profiles.containerIndicator:lines");
    let value = host.store().snapshot().settings.container_indicator;
    assert_eq!(value, ardia_state::settings::ContainerIndicator::Lines);
}

#[gpui::test]
fn searching_for_container_finds_the_rows(cx: &mut TestAppContext) {
    let (_, handle, mut v) = settings(cx);
    click(&mut v, "settings-search");
    cx.simulate_input(handle.into(), "container");
    cx.run_until_parked();
    let hits: Vec<&'static str> = handle.read_view(cx, |view, _| {
        crate::settings::panes::result_rows(view)
            .iter()
            .map(|row| row.id)
            .collect()
    });
    assert!(hits.contains(&"profiles.containers"), "{hits:?}");
    assert!(hits.contains(&"profiles.containerIndicator"), "{hits:?}");
}

#[cfg(not(target_os = "windows"))]
#[gpui::test]
fn clearing_a_container_asks_first_then_clears_only_that_container(cx: &mut TestAppContext) {
    let (host, _, mut v) = settings(cx);
    let snapshot = host.store().snapshot();
    let found = snapshot.profile(profile(&host).as_str()).expect("profile");
    let work = found.containers[1].id.clone();
    let sel = format!("container-clear:{}", work.as_str());
    let cleared = |host: &MockUiHost| {
        host.calls()
            .into_iter()
            .filter_map(|call| match call {
                crate::mock::HostCall::ClearContainerData { container, .. } => Some(container),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    scroll_to(&mut v, &sel);
    host.set_confirm_answer(false);
    click(&mut v, &sel);
    assert!(cleared(&host).is_empty(), "declining keeps the data");
    host.set_confirm_answer(true);
    click(&mut v, &sel);
    assert_eq!(cleared(&host), [work]);
    assert_eq!(names(&host).len(), 4, "the container itself stays");
}

#[gpui::test]
fn typing_the_name_goes_on_after_the_icon_picker_closes(cx: &mut TestAppContext) {
    let (host, handle, mut v) = settings(cx);
    scroll_to(&mut v, "container-name-field");
    command(cx, handle, "settings:containerAdd");
    command(cx, handle, "settings:containerIcon");
    command(cx, handle, "settings:containerIconClose");
    cx.simulate_input(handle.into(), "Gym");
    cx.run_until_parked();
    command(cx, handle, "settings:containerSave");
    assert_eq!(names(&host).last().map(String::as_str), Some("Gym"));
}
