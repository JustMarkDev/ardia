use ardia_profile::expect::{self, Category, Kind};
use ardia_state::windows::WindowKind;
use ardia_ui::UtilityWindowKind;
use gpui::{AnyWindowHandle, App};
use std::time::{Duration, Instant};

use crate::coordinator::AppCoordinator;

const HEALTH_REFRESH_TICK: Duration = Duration::from_millis(250);

pub(crate) fn category(kind: WindowKind) -> Category {
    match kind {
        WindowKind::LittleArdia => Category::Little,
        WindowKind::Incognito => Category::Private,
        _ => Category::Main,
    }
}

pub(crate) fn opened(handle: AnyWindowHandle, category: Category, cx: &mut App) {
    expect::window_opened(handle.window_id().as_u64(), category);
    ardia_ui::window_health::refresh_before_deadline(handle, Kind::WindowFirstFrame, cx);
}

pub(crate) fn utility_category(kind: UtilityWindowKind) -> Category {
    match kind {
        UtilityWindowKind::Settings => Category::Settings,
        UtilityWindowKind::Onboarding => Category::Onboarding,
        UtilityWindowKind::Import => Category::Import,
        UtilityWindowKind::Intro => Category::Intro,
        UtilityWindowKind::PluginInspector => Category::Inspector,
    }
}

pub(crate) fn utility_opened(handle: AnyWindowHandle, kind: UtilityWindowKind, cx: &mut App) {
    match kind {
        UtilityWindowKind::Settings => opened(handle, Category::Settings, cx),
        _ => tracked(handle, utility_category(kind)),
    }
}

pub(crate) fn little_search_opened(handle: AnyWindowHandle, coordinator: &AppCoordinator) {
    let private = coordinator
        .store()
        .snapshot()
        .last_active_profile()
        .is_incognito();
    let category = if private {
        Category::Private
    } else {
        Category::Little
    };
    tracked(handle, category);
}

fn tracked(handle: AnyWindowHandle, category: Category) {
    expect::window_tracked(handle.window_id().as_u64(), category);
}

pub(crate) fn closed(window: gpui::WindowId) {
    expect::window_closed(window.as_u64());
}

pub(crate) fn pumped(coordinator: &AppCoordinator, refreshed: &mut Option<Instant>, cx: &mut App) {
    note_ardia_focus(coordinator);
    let now = Instant::now();
    if refreshed.is_none_or(|at| now.saturating_duration_since(at) >= HEALTH_REFRESH_TICK) {
        *refreshed = Some(now);
        ardia_ui::window_health::refresh_all(cx);
    }
}

fn note_ardia_focus(coordinator: &AppCoordinator) {
    let focused = coordinator
        .focused_window()
        .and_then(|window| coordinator.gpui_window(&window))
        .map(|handle| handle.window_id().as_u64());
    expect::ardia_focused(focused);
}

pub(crate) fn windows_json() -> serde_json::Value {
    serde_json::json!({ "windows": expect::windows_json() })
}
