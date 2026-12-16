use std::sync::Arc;

use ardia_state::air_traffic::{AirTrafficConfig, LinkCondition, OpenAs, Rule, Target};
use ardia_state::live::{LiveFolder, LiveState};
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, RuleId};
use gpui::TestAppContext;

use super::a11y_scenes::{Node, pane, settings_command, settings_window, tree};
use super::support::OpenWindow;
use crate::UiHost;
use crate::host::{
    AppIconChoice, LoginItemState, OfficialPlugin, OfficialPluginState, PluginDetail,
    UpdateChannel, UpdaterState,
};
use crate::host_data::{SyncStatus, SyncedProfile};
use crate::live::{CalendarAccess, CalendarView, SystemCalendar};
use crate::mock::MockUiHost;
use crate::settings::rows::Pane;

pub const VALUE_PLUGIN: &str = "demo";
pub const VALUE_PLUGIN_TITLE: &str = "Demo";
pub const SECOND_PROFILE: &str = "Work";
pub const ICON_NAMES: [&str; 2] = ["Classic", "Midnight"];

fn configured_updater() -> UpdaterState {
    UpdaterState {
        configured: true,
        automatic_checks: true,
        automatic_downloads: true,
        can_check: true,
        session_in_progress: false,
        last_check_ms: None,
        version: "1.0.0".into(),
        display_version: "1.0.0".into(),
        channel: UpdateChannel::Stable,
        switch_check: None,
    }
}

pub fn general_full(cx: &mut TestAppContext) -> Vec<Node> {
    pane(cx, Pane::General, |host| {
        host.set_updater(Some(configured_updater()));
        host.stage(|staged| {
            staged.open_at_login = Some(LoginItemState {
                on: true,
                needs_approval: false,
            })
        });
    })
}

pub fn toolbar(cx: &mut TestAppContext) -> Vec<Node> {
    let (_, handle) = settings_window(cx, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("commandBarPlacement", "centredOnClick"),
            from_sync: false,
        });
    });
    settings_command(cx, handle, "settings:reveal:appearance.showFullUrl");
    tree(cx, handle.into())
}

pub fn appearance_full(cx: &mut TestAppContext) -> Vec<Node> {
    pane(cx, Pane::Appearance, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("commandBarPlacement", "centredOnClick"),
            from_sync: false,
        });
        host.stage(|staged| {
            staged.app_icons = vec![
                AppIconChoice {
                    id: "classic".into(),
                    name: ICON_NAMES[0].into(),
                    flat: false,
                    preview: None,
                },
                AppIconChoice {
                    id: "midnight-flat".into(),
                    name: ICON_NAMES[1].into(),
                    flat: true,
                    preview: None,
                },
            ]
        });
    })
}

fn two_synced_profiles(host: &MockUiHost) {
    host.dispatch(Action::CreateProfile {
        name: SECOND_PROFILE.into(),
        color: None,
        icon: None,
    });
    let order = host.store().snapshot().profile_order.clone();
    let first = order[0].clone();
    let second = order
        .iter()
        .find(|id| **id != first)
        .cloned()
        .expect("a second profile");
    host.dispatch(Action::ShareProfileData {
        profile: second.clone(),
        with: first.clone(),
    });
    host.set_sync_status(SyncStatus {
        loaded: true,
        enabled: true,
        data_types: [("tabs".to_owned(), true)].into_iter().collect(),
        profiles: vec![
            SyncedProfile {
                profile_id: first,
                enabled: true,
            },
            SyncedProfile {
                profile_id: second,
                enabled: true,
            },
        ],
        ..SyncStatus::default()
    });
}

pub fn profiles_full(cx: &mut TestAppContext) -> Vec<Node> {
    pane(cx, Pane::Profiles, two_synced_profiles)
}

fn pull_request_folder() -> LiveState {
    let folder: LiveFolder = serde_json::from_value(serde_json::json!({
        "id": "lf-reviews",
        "profileId": ardia_state::ids::DEFAULT_PROFILE_ID,
        "kind": "pullRequests",
        "name": "Reviews",
        "sources": ["github"],
    }))
    .expect("a live folder");
    let mut live = LiveState::default();
    live.folder_order.push(folder.id.clone());
    live.folders.insert(folder.id.clone(), folder);
    live
}

fn automations_staged(host: &MockUiHost) {
    host.stage(|staged| {
        staged.calendar = Some(Arc::new(CalendarView {
            access: CalendarAccess::FullAccess,
            calendars: vec![SystemCalendar {
                id: "cal-work".into(),
                title: "Team Calendar".into(),
                color: "#30B0C7".into(),
                account: "me@example.com".into(),
                owned: true,
                ..SystemCalendar::default()
            }],
            ..CalendarView::default()
        }));
        staged.live = Some(Arc::new(pull_request_folder()));
    });
    let profile = host.store().snapshot().profile_order[0].clone();
    let target = Target {
        profile_id: Some(profile),
        open: OpenAs::Tab,
        group_key: None,
    };
    host.dispatch(Action::SetAirTraffic {
        config: AirTrafficConfig {
            rules: vec![Rule {
                id: RuleId::new("rule-github"),
                enabled: true,
                from: None,
                when: LinkCondition::Site("github.com".into()),
                target: target.clone(),
            }],
            fallback: Some(target),
            fallback_chosen: true,
        },
    });
}

pub fn automations_full(cx: &mut TestAppContext) -> Vec<Node> {
    pane(cx, Pane::Automations, automations_staged)
}

fn plugins_staged(host: &MockUiHost) {
    host.set_official_plugins(
        Some(vec![OfficialPlugin {
            name: "cli".into(),
            title: "Command Line".into(),
            blurb: "Drive Ardia from your terminal or an agent.".into(),
            icon: "terminal.fill".into(),
            state: OfficialPluginState::Available,
            version: None,
            update: None,
            example: None,
        }]),
        None,
    );
    host.set_plugin_details(vec![PluginDetail {
        name: VALUE_PLUGIN.into(),
        title: VALUE_PLUGIN_TITLE.into(),
        version: Some("1.0".into()),
        description: "Reads pages to you.".into(),
        loads: true,
        active: true,
        ..PluginDetail::default()
    }]);
}

pub fn plugins_full(cx: &mut TestAppContext) -> Vec<Node> {
    pane(cx, Pane::Plugins, plugins_staged)
}

pub fn plugin_detail(cx: &mut TestAppContext) -> Vec<Node> {
    let (_, handle) = settings_window(cx, plugins_staged);
    handle.with_view(cx, |view, _, cx| view.select(Pane::Plugins, cx));
    cx.run_until_parked();
    settings_command(cx, handle, &format!("settings:extras:open:{VALUE_PLUGIN}"));
    tree(cx, handle.into())
}

pub fn shortcuts_hovered(cx: &mut TestAppContext) -> Vec<Node> {
    let (_, handle) = settings_window(cx, |_| {});
    handle.with_view(cx, |view, _, cx| view.select(Pane::Shortcuts, cx));
    cx.run_until_parked();
    settings_command(cx, handle, "settings:hoverShortcut:in:newTab");
    tree(cx, handle.into())
}
