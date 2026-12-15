use ardia_state::ids::ContainerId;
use ardia_state::live::{CalendarPatch, CalendarSettings, LiveCommand};
use ardia_state::profiles::Profile;
use ardia_state::settings::{Settings, SettingsPatch};
use ardia_state::tabs::Tab;
use ardia_state::{Action, BrowserState, ProfileId};
use gpui::{Hsla, Rgba};

use crate::live::{CalendarCommand, CalendarView, DismissedNow, SystemCalendar, now_badge_event};
use crate::msg::Msg;
use crate::popovers::context_menu::{MenuEntry, MenuItem};
use crate::primitives::theme_bridge::hsla;
use crate::settings::automations::calendar::ALERT_LEADS;
use crate::settings::rows::Pane;

pub const TAB_CONTAINERS: bool = !cfg!(target_os = "windows");
pub const ALL_UNREAD_TITLE: &str = "Show Unread Counts";
pub const DISMISS_NOW: &str = "cal:dismissNow:";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabExtras {
    pub pip_open: bool,
    pub playback_rate: Option<f64>,
    pub page_unread: bool,
    pub calendar: Vec<MenuEntry>,
}

pub fn pip_entries(tab: &Tab, open: bool) -> Vec<MenuEntry> {
    if !open {
        return Vec::new();
    }
    vec![
        MenuItem::new("exitPip", "Exit Picture in Picture")
            .symbol("pip.exit")
            .msg(Msg::ExitPip(tab.id.clone()))
            .entry(),
    ]
}

fn container_items(
    profile: &Profile,
    current: Option<Option<&ContainerId>>,
    supported: bool,
    choose: impl Fn(Option<ContainerId>) -> Msg,
) -> Vec<MenuEntry> {
    let checked = |id: Option<&ContainerId>| current.is_some_and(|picked| picked == id);
    std::iter::once(
        MenuItem::new("container:default", "Default")
            .checked(checked(None))
            .msg(choose(None))
            .entry(),
    )
    .chain(
        profile
            .containers
            .iter()
            .filter(|_| supported)
            .map(|container| {
                MenuItem::new(
                    format!("container:{}", container.id.as_str()),
                    container.name.clone(),
                )
                .verbatim()
                .swatch(Some(hsla(container.color.preset().spec().swatch)))
                .checked(checked(Some(&container.id)))
                .msg(choose(Some(container.id.clone())))
                .entry()
            }),
    )
    .collect()
}

pub fn container_entries(state: &BrowserState, tab: &Tab) -> Vec<MenuEntry> {
    container_entries_where(state, tab, TAB_CONTAINERS)
}

pub(crate) fn container_entries_where(
    state: &BrowserState,
    tab: &Tab,
    supported: bool,
) -> Vec<MenuEntry> {
    if tab.profile_id.is_incognito() || (!supported && tab.container_id.is_none()) {
        return Vec::new();
    }
    let Some(profile) = state.profile(tab.profile_id.as_str()) else {
        return Vec::new();
    };
    if profile.containers.is_empty() {
        return Vec::new();
    }
    let tab_id = tab.id.clone();
    let items = container_items(
        profile,
        Some(tab.container_id.as_ref()),
        supported,
        |container| {
            Msg::Store(Action::MoveTabToContainer {
                tab: tab_id.clone(),
                container,
            })
        },
    );
    vec![MenuEntry::submenu(
        "moveToContainer",
        "Move to Container",
        None,
        items,
    )]
}

pub fn new_tab_container_entries(
    state: &BrowserState,
    window: &ardia_state::WindowId,
    profile_id: &ProfileId,
) -> Vec<MenuEntry> {
    if !TAB_CONTAINERS || profile_id.is_incognito() {
        return Vec::new();
    }
    let Some(profile) = state.profile(profile_id.as_str()) else {
        return Vec::new();
    };
    if profile.containers.is_empty() {
        return Vec::new();
    }
    let profile_id = profile_id.clone();
    let window = window.clone();
    let items = container_items(profile, None, true, |container| {
        Msg::Store(Action::OpenInContainer {
            profile: profile_id.clone(),
            container,
            window: Some(window.clone()),
            url: None,
            new_window: false,
        })
    });
    vec![MenuEntry::submenu(
        "newTabInContainer",
        "New Tab in Container",
        None,
        items,
    )]
}

fn site_host(url: &str) -> String {
    ardia_state::omnibox::url::host_of(url)
}

pub fn can_choose_site_unread(tab: &Tab) -> bool {
    !tab.url.is_empty() && !site_host(&tab.url).is_empty() && !tab.profile_id.is_incognito()
}

pub fn unread_site_hidden(settings: &Settings, url: &str) -> bool {
    let host = site_host(url);
    !url.is_empty() && !host.is_empty() && settings.unread_hidden_sites.contains(&host)
}

pub fn unread_site_title(hidden: bool) -> &'static str {
    if hidden {
        "Show Unread Count"
    } else {
        "Hide Unread Count"
    }
}

pub fn unread_entries(state: &BrowserState, tab: &Tab, page_unread: bool) -> Vec<MenuEntry> {
    let settings = &state.settings;
    if !can_choose_site_unread(tab) {
        return Vec::new();
    }
    if tab.pin.as_ref().is_some_and(|pin| pin.is_tile()) && !settings.show_top_app_badges {
        return Vec::new();
    }
    if !settings.show_unread_counts {
        if !page_unread {
            return Vec::new();
        }
        return vec![
            MenuItem::new("allUnread", ALL_UNREAD_TITLE)
                .symbol("app.badge")
                .msg(Msg::Store(Action::UpdateSettings {
                    patch: SettingsPatch::new().set("showUnreadCounts", true),
                    from_sync: false,
                }))
                .entry(),
        ];
    }
    let hidden = unread_site_hidden(settings, &tab.url);
    if !hidden && !page_unread {
        return Vec::new();
    }
    let host = site_host(&tab.url);
    let sites: Vec<String> = if hidden {
        settings
            .unread_hidden_sites
            .iter()
            .filter(|site| **site != host)
            .cloned()
            .collect()
    } else {
        settings
            .unread_hidden_sites
            .iter()
            .cloned()
            .chain(std::iter::once(host))
            .collect()
    };
    vec![
        MenuItem::new("siteUnread", unread_site_title(hidden))
            .symbol("app.badge")
            .msg(Msg::Store(Action::UpdateSettings {
                patch: SettingsPatch::new().set("unreadHiddenSites", sites),
                from_sync: false,
            }))
            .entry(),
    ]
}

fn hex(color: &str) -> Option<Hsla> {
    let digits = color.trim_start_matches('#');
    let value = u32::from_str_radix(digits.get(..6)?, 16).ok()?;
    Some(
        Rgba {
            r: ((value >> 16) & 0xff) as f32 / 255.0,
            g: ((value >> 8) & 0xff) as f32 / 255.0,
            b: (value & 0xff) as f32 / 255.0,
            a: 1.0,
        }
        .into(),
    )
}

fn patch(update: CalendarPatch) -> Msg {
    Msg::Live(LiveCommand::UpdateCalendar { patch: update })
}

pub fn is_calendar_tab(tab: &Tab) -> bool {
    tab.pin.is_some() && crate::live::is_calendar_url(tab.pinned_url.as_deref().unwrap_or(&tab.url))
}

pub fn dismiss_now_entries(
    settings: &CalendarSettings,
    calendar: &CalendarView,
    dismissed: &DismissedNow,
    now: i64,
) -> Vec<MenuEntry> {
    if !settings.show_time_to_next {
        return Vec::new();
    }
    let Some(event) = now_badge_event(&calendar.events, now, dismissed) else {
        return Vec::new();
    };
    let title = if event.title.is_empty() {
        "This Meeting"
    } else {
        event.title.as_str()
    };
    vec![
        MenuItem::new(
            format!("{DISMISS_NOW}{}", event.occurrence),
            format!("Hide \u{201C}Now\u{201D} for {title}"),
        )
        .symbol("eye.slash")
        .msg(Msg::Live(LiveCommand::DismissNowBadge {
            occurrence: event.occurrence.clone(),
            end: event.end,
        }))
        .entry(),
    ]
}

fn calendar_items(list: &[&SystemCalendar], hidden: &[String]) -> Vec<MenuEntry> {
    list.iter()
        .map(|c| {
            let shown = !hidden.contains(&c.id);
            MenuItem::new(format!("cal:toggle:{}", c.id), c.title.clone())
                .swatch(hex(&c.color))
                .checked(shown)
                .msg(Msg::Calendar(CalendarCommand::SetHidden {
                    calendar: c.id.clone(),
                    hidden: shown,
                }))
                .entry()
        })
        .collect()
}

pub fn calendar_menu(settings: &CalendarSettings, calendar: &CalendarView) -> MenuEntry {
    let owned: Vec<&SystemCalendar> = calendar.calendars.iter().filter(|c| c.owned).collect();
    let others: Vec<&SystemCalendar> = calendar.calendars.iter().filter(|c| !c.owned).collect();
    let hidden = &settings.hidden_calendar_ids;
    let mut children = Vec::new();
    if !calendar.access.connected() {
        children.push(
            MenuItem::new("cal:connect", "Connect Calendar…")
                .symbol("calendar.badge.plus")
                .msg(Msg::Calendar(CalendarCommand::Connect))
                .entry(),
        );
        children.push(MenuEntry::Separator);
    }
    children.push(MenuEntry::submenu(
        "cal:alerts",
        "Show Next Meeting Alert",
        None,
        ALERT_LEADS
            .iter()
            .map(|(value, title)| {
                MenuItem::new(format!("cal:lead:{value}"), *title)
                    .checked(settings.alert_lead == *value)
                    .msg(patch(CalendarPatch {
                        alert_lead: Some((*value).to_owned()),
                        ..CalendarPatch::default()
                    }))
                    .entry()
            })
            .collect(),
    ));
    children.push(
        MenuItem::new("cal:preview", "Show Calendar Preview")
            .checked(settings.show_preview)
            .msg(patch(CalendarPatch {
                show_preview: Some(!settings.show_preview),
                ..CalendarPatch::default()
            }))
            .entry(),
    );
    children.push(
        MenuItem::new("cal:badge", "Show Time to Next Meeting")
            .checked(settings.show_time_to_next)
            .msg(patch(CalendarPatch {
                show_time_to_next: Some(!settings.show_time_to_next),
                ..CalendarPatch::default()
            }))
            .entry(),
    );
    let mut active = Vec::new();
    if !owned.is_empty() {
        active.push(
            MenuItem::new("cal:h1", "My Calendars")
                .enabled(false)
                .entry(),
        );
        active.extend(calendar_items(&owned, hidden));
    }
    if !others.is_empty() {
        active.push(MenuEntry::Separator);
        active.push(
            MenuItem::new("cal:h2", "Other Calendars")
                .enabled(false)
                .entry(),
        );
        active.extend(calendar_items(&others, hidden));
    }
    children.push(
        MenuEntry::submenu("cal:active", "Active Calendars", None, active)
            .enabled(!calendar.calendars.is_empty()),
    );
    children.push(MenuEntry::Separator);
    children.push(
        MenuItem::new("cal:settings", "Calendar Settings…")
            .symbol("gearshape")
            .msg(Msg::SettingsAt(Pane::Automations))
            .entry(),
    );
    MenuEntry::submenu("cal", "Calendar", None, children).symbol("calendar")
}

pub fn calendar_entries(
    tab: &Tab,
    settings: &CalendarSettings,
    calendar: &CalendarView,
    dismissed: &DismissedNow,
    now: i64,
) -> Vec<MenuEntry> {
    if !is_calendar_tab(tab) {
        return Vec::new();
    }
    let mut out = if tab.pin.as_ref().is_some_and(|pin| pin.is_tile()) {
        dismiss_now_entries(settings, calendar, dismissed, now)
    } else {
        Vec::new()
    };
    out.push(calendar_menu(settings, calendar));
    out
}
