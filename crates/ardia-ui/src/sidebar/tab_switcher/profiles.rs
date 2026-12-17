use ardia_state::profiles::Profile;
use ardia_state::settings::{TabSwitcherOrder, TabSwitcherProfiles};
use ardia_state::tabs::Tab;
use ardia_state::windows::BrowserWindow;
use ardia_state::{BrowserState, TabId};
use gpui::{
    AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, rgba,
};

use crate::primitives::theme_bridge::hsla;
use crate::primitives::tokens::{line_height, type_size};
use crate::scale::px;
use crate::sidebar::tab_switcher::deck::{SHOULDER_BADGE_INSET, SHOULDER_BADGE_SIDE};
use crate::sidebar::tab_switcher::{LIST_ICON, SwitcherColors};
use crate::window::chrome::Chrome;

pub const LIST_PROFILE_GAP: f32 = ardia_theme::tokens::space::S;
pub const LIST_PROFILE_NAME_WIDTH: f32 = 96.0;
pub const PROFILE_BADGE_RING: f32 = 1.5;
pub const PILL_PROFILE_DOT: f32 = 6.0;
pub const PILL_PROFILE_GAP: f32 = ardia_theme::tokens::space::XS;

fn across_profiles(state: &BrowserState) -> bool {
    state.settings.tab_switcher_order == TabSwitcherOrder::Recent
        && state.settings.tab_switcher_profiles == TabSwitcherProfiles::All
}

pub(super) fn in_scope(state: &BrowserState, window: &BrowserWindow, tab: &Tab) -> bool {
    tab.window_id == window.id && (tab.profile_id == window.profile_id || across_profiles(state))
}

pub(super) fn tabs_in_scope<'a>(
    state: &'a BrowserState,
    window: &'a BrowserWindow,
) -> impl Iterator<Item = &'a Tab> {
    window
        .tab_ids
        .iter()
        .filter_map(|id| state.tab(id.as_str()))
        .map(|tab| tab.as_ref())
        .filter(move |tab| in_scope(state, window, tab))
}

pub(super) fn names_profiles(state: &BrowserState, window: &BrowserWindow, ids: &[TabId]) -> bool {
    across_profiles(state)
        && ids
            .iter()
            .filter_map(|id| state.tab(id.as_str()))
            .any(|tab| tab.profile_id != window.profile_id)
}

pub(super) fn profile_to_name<'a>(
    c: &'a Chrome,
    tab: &Tab,
    names_profiles: bool,
) -> Option<&'a Profile> {
    names_profiles
        .then(|| c.state.profiles.get(&tab.profile_id))
        .flatten()
        .map(|profile| profile.as_ref())
}

pub(super) fn list_profile(
    c: &Chrome,
    entry: &TabId,
    profile: &Profile,
    colors: &SwitcherColors,
) -> AnyElement {
    let debug_id = entry.clone();
    div()
        .debug_selector(move || format!("switcher-row-profile:{debug_id}"))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(LIST_PROFILE_GAP))
        .child(
            div()
                .max_w(px(LIST_PROFILE_NAME_WIDTH))
                .truncate()
                .text_size(px(type_size::caption()))
                .text_color(rgba(colors.on_panel))
                .child(SharedString::from(profile.name.clone())),
        )
        .child(crate::profiles::profile_badge(
            c.host.as_ref(),
            profile,
            LIST_ICON,
        ))
        .into_any_element()
}

pub(super) fn card_badge(
    c: &Chrome,
    entry: &TabId,
    profile: &Profile,
    dark: bool,
    leading: bool,
) -> impl IntoElement {
    let badge_id = entry.clone();
    let ring = if dark { 0x1A1B20FF } else { 0xFFFFFFFF };
    div()
        .debug_selector(move || format!("switcher-profile-badge:{badge_id}"))
        .absolute()
        .bottom(px(SHOULDER_BADGE_INSET))
        .when(leading, |this| this.left(px(SHOULDER_BADGE_INSET)))
        .when(!leading, |this| this.right(px(SHOULDER_BADGE_INSET)))
        .size(px(SHOULDER_BADGE_SIDE))
        .rounded_full()
        .bg(rgba(ring))
        .flex()
        .items_center()
        .justify_center()
        .child(crate::profiles::profile_badge(
            c.host.as_ref(),
            profile,
            SHOULDER_BADGE_SIDE - 2.0 * PROFILE_BADGE_RING,
        ))
}

pub(super) fn pill_profile(profile: &Profile, colors: &SwitcherColors) -> impl IntoElement {
    div()
        .debug_selector(|| "switcher-pill-profile".into())
        .flex()
        .items_center()
        .gap(px(PILL_PROFILE_GAP))
        .child(
            div()
                .flex_none()
                .size(px(PILL_PROFILE_DOT))
                .rounded_full()
                .bg(hsla(ardia_theme::profile_accent(profile.look()))),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(type_size::tiny()))
                .line_height(px(line_height::tiny()))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgba(colors.on_panel))
                .child(SharedString::from(profile.name.clone())),
        )
}
