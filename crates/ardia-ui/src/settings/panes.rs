use crate::primitives::tokens::typography::TextRole;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

use crate::primitives::a11y::Accessible;
use crate::scale::px;
use ardia_state::commands::Command;
use ardia_state::model::TabLayout;
use ardia_state::settings::{DEFAULT_PAGE_ZOOM_STOPS, OnLaunch, Settings, SettingsPatch};
use ardia_state::shortcuts::Platform;
use ardia_state::{Action, ProfileId};
use ardia_theme::SidebarTextSize;
use gpui::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*};
use serde_json::Value;

use crate::look::Palette;
use crate::msg::Msg;
use crate::primitives::controls::{
    ButtonKind, Checkbox, CloseButton, IconButton, PopUp, PushButton, Segmented, Select, Slider,
    Toggle,
};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::list::{Row as FormRow, row_description, row_metrics};
use crate::primitives::pop_up_menu::{self, PopUpChoice};
use crate::primitives::reveal_highlight::{RevealFit, reveal_highlight};
use crate::primitives::tokens::{radius, space};
use crate::primitives::virtual_list::{VirtualItem, virtual_list};
use crate::settings::SettingsWindowView;
use crate::settings::memo::{Listed, Memos, Same, SameArc, group_piece, wrapped};
use crate::settings::rows::{self, Act, Control, Custom, Pane, Row, rows_for};
use crate::settings::shortcut_rows::{command_rows, expanded_rows, menu_anchor};

mod shortcut_names;

use crate::settings::subpages::Preferences;
use shortcut_names::{PROFILE_ROW_KEYWORDS, fallback_path, menu_path_id, mouse_title};
pub(crate) use shortcut_names::{conflict_names, profile_shortcut_rows};

pub const ROW_MIN_HEIGHT: f32 = row_metrics::MIN_HEIGHT;
pub const ROW_PAD_X: f32 = space::L;
pub const ROW_PAD_Y: f32 = space::M;
pub const SECTION_TOP: f32 = space::XXXL;
pub const COLUMN_MAX_WIDTH: f32 = 696.;
pub const COLUMN_PAD_X: f32 = space::XXXL;
pub const PANE_BOTTOM: f32 = 40.;
pub const PICTURE_LARGE: f32 = 104.0;
pub const PICTURE_MEDIUM: f32 = 84.0;
pub const PICTURE_PRESS_SCALE: f32 = crate::primitives::tokens::press_scale::CONTROL;
pub const PILL_HEIGHT: f32 = crate::primitives::controls::PUSH_HEIGHT;

pub fn bool_value(settings: &Settings, key: &str) -> bool {
    settings.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}

pub fn text_value(settings: &Settings, key: &str) -> String {
    settings
        .get(key)
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub fn set(key: &'static str, value: impl Into<Value>) -> Msg {
    patch(SettingsPatch::new().set(key, value.into()))
}

pub fn note_settings_picks(patch: &SettingsPatch) {
    let text = |key: &str| patch.get(key).and_then(Value::as_str);
    let field = |key: &str| -> Option<&'static str> {
        Some(match key {
            "addressBar" => match text(key)? {
                "sidebar" => "address_bar_picks_sidebar",
                "toolbar" => "address_bar_picks_toolbar",
                _ => return None,
            },
            "hideToolbarWhileScrolling" => match patch.get(key)?.as_bool()? {
                true => "scroll_toolbar_picks_hide",
                false => "scroll_toolbar_picks_keep",
            },
            "commandBarPlacement" => match text(key)? {
                "field" => "command_bar_picks_field",
                _ => "command_bar_picks_centred",
            },
            "containerIndicator" => match text(key)? {
                "tint" => "container_indicator_picks_tint",
                "lines" => "container_indicator_picks_lines",
                "glossy" => "container_indicator_picks_glossy",
                _ => return None,
            },
            "tabStripMode" => match text(key)? {
                "simple" => "tab_strip_mode_picks_simple",
                "genius" => "tab_strip_mode_picks_genius",
                "classic" => "tab_strip_mode_picks_classic",
                _ => return None,
            },
            "afterClosingTab" => match text(key)? {
                "tabAbove" => "after_closing_tab_picks_above",
                "tabBelow" => "after_closing_tab_picks_below",
                "previouslyActive" => "after_closing_tab_picks_recent",
                _ => return None,
            },
            "tabSwitcherOrder" => match text(key)? {
                "recent" => "tab_switcher_order_picks_recent",
                _ => "tab_switcher_order_picks_in_order",
            },
            "tabSwitcherProfiles" => match text(key)? {
                "current" => "tab_switcher_profiles_picks_current",
                "all" => "tab_switcher_profiles_picks_all",
                _ => return None,
            },
            "tabSwitcherView" => match text(key)? {
                "thumbnails" => "tab_switcher_view_picks_thumbnails",
                "compactList" => "tab_switcher_view_picks_compact_list",
                "none" => "tab_switcher_view_picks_none",
                _ => return None,
            },
            _ => return None,
        })
    };
    for key in patch.keys() {
        if let Some(field) = field(key) {
            ardia_telemetry::counts::count(field);
        }
    }
}

pub fn patch(patch: SettingsPatch) -> Msg {
    Msg::Store(update_settings(patch))
}

pub fn update_settings(patch: SettingsPatch) -> Action {
    Action::UpdateSettings {
        patch,
        from_sync: false,
    }
}

pub fn body_text() -> gpui::Div {
    TextRole::Body.apply(div())
}

pub fn caption_text() -> gpui::Div {
    TextRole::Caption.apply(div())
}

pub fn small_text() -> gpui::Div {
    use crate::primitives::tokens::{line_height, type_size};
    div()
        .text_size(px(type_size::small()))
        .line_height(px(line_height::body()))
}

pub fn snap(value: f64, min: f64, max: f64, step: f64) -> f64 {
    let stepped = if step > 0.0 {
        ((value - min) / step).round() * step + min
    } else {
        value
    };
    (stepped.clamp(min, max) * 1000.0).round() / 1000.0
}

pub fn selected_profile(view: &SettingsWindowView) -> Option<ProfileId> {
    let state = &view.state;
    view.profile
        .clone()
        .filter(|p| state.profile(p.as_str()).is_some())
        .or_else(|| {
            state
                .main_window_for(None)
                .and_then(|w| state.window(w.as_str()))
                .map(|w| {
                    if w.profile_id.is_incognito() {
                        w.profile_id.incognito_original()
                    } else {
                        w.profile_id.clone()
                    }
                })
        })
        .or_else(|| Some(state.last_active_profile()))
        .filter(|p| state.profile(p.as_str()).is_some())
}

pub fn flag_key(flag: crate::host::ProfileFlagKind) -> &'static str {
    match flag {
        crate::host::ProfileFlagKind::PasswordsOffered => "passwordsOffered",
        crate::host::ProfileFlagKind::AddressesAutofilled => "addressesAutofilled",
        crate::host::ProfileFlagKind::CardsAutofilled => "cardsAutofilled",
        crate::host::ProfileFlagKind::PreloadPages => "preloadPages",
    }
}

pub fn default_profile(view: &SettingsWindowView) -> ProfileId {
    let id = &view.state.settings.default_profile_id;
    if view.state.profile(id).is_some() {
        ProfileId::from(id.clone())
    } else {
        view.state.last_active_profile()
    }
}

pub fn home_relative(path: &str, home: Option<&str>) -> String {
    match home.filter(|home| !home.is_empty()) {
        Some(home) if path == home => "~".to_owned(),
        Some(home) => match path.strip_prefix(home).filter(|rest| rest.starts_with('/')) {
            Some(rest) => format!("~{rest}"),
            None => path.to_owned(),
        },
        None => path.to_owned(),
    }
}

pub fn downloads_line(current: &crate::host::DownloadSettings) -> String {
    let home = std::env::var("HOME").ok();
    let folder = home_relative(&current.folder, home.as_deref());
    if current.managed {
        format!("{folder}, set by your organization.")
    } else {
        folder
    }
}

fn top_tabs(state: &ardia_state::BrowserState) -> bool {
    shown_tab_layout(state) == TabLayout::Top
}

pub fn sleeping_look(settings: &Settings) -> &'static str {
    match (settings.fade_unloaded_tabs, settings.strike_sleeping_tabs) {
        (true, _) => "fade",
        (false, true) => "strike",
        (false, false) => "normal",
    }
}

pub fn full_screen_frame(settings: &Settings) -> &'static str {
    if settings.page_frame_zero_in_full_screen {
        "remove"
    } else if settings.page_frame_zero_when_tabs_hidden {
        "tabsHidden"
    } else {
        "keep"
    }
}

pub fn full_screen_patch(choice: &str) -> SettingsPatch {
    let (in_full_screen, when_tabs_hidden) = match choice {
        "remove" => (true, true),
        "tabsHidden" => (false, true),
        _ => (false, false),
    };
    SettingsPatch::new()
        .set("pageFrameZeroInFullScreen", in_full_screen)
        .set("pageFrameZeroWhenTabsHidden", when_tabs_hidden)
}

pub fn memory_saver_level(settings: &Settings) -> &'static str {
    use ardia_state::settings::{MemorySaverMode, UnloadProfilesAfter};
    if !settings.memory_saver {
        return "off";
    }
    let unload = match settings.memory_saver_mode {
        MemorySaverMode::Moderate => UnloadProfilesAfter::OneHour,
        MemorySaverMode::Balanced => UnloadProfilesAfter::FifteenMinutes,
        MemorySaverMode::Maximum => UnloadProfilesAfter::FiveMinutes,
    };
    if !settings.load_profiles_when_opened || settings.unload_profiles_after != unload {
        return "custom";
    }
    match settings.memory_saver_mode {
        MemorySaverMode::Moderate => "moderate",
        MemorySaverMode::Balanced => "balanced",
        MemorySaverMode::Maximum => "maximum",
    }
}

pub fn memory_saver_patch(level: &str) -> Option<SettingsPatch> {
    let unload = match level {
        "off" => return Some(SettingsPatch::new().set("memorySaver", false)),
        "moderate" => "1h",
        "balanced" => "15m",
        "maximum" => "5m",
        _ => return None,
    };
    Some(
        SettingsPatch::new()
            .set("memorySaver", true)
            .set("memorySaverMode", level)
            .set("loadProfilesWhenOpened", true)
            .set("unloadProfilesAfter", unload),
    )
}

fn memory_saver_custom_description(settings: &Settings) -> String {
    use ardia_state::settings::{MemorySaverMode, UnloadProfilesAfter};
    let tabs = match settings.memory_saver_mode {
        MemorySaverMode::Moderate => "Sleeps tabs slowly",
        MemorySaverMode::Balanced => "Sleeps idle tabs automatically",
        MemorySaverMode::Maximum => "Sleeps tabs aggressively",
    };
    let load = if settings.load_profiles_when_opened {
        " Profiles load on open."
    } else {
        " Every profile loads at launch."
    };
    let unload = match settings.unload_profiles_after {
        UnloadProfilesAfter::Never => "",
        UnloadProfilesAfter::FiveMinutes => " Idle profiles unload after 5 minutes.",
        UnloadProfilesAfter::FifteenMinutes => " Idle profiles unload after 15 minutes.",
        UnloadProfilesAfter::OneHour => " Idle profiles unload after an hour.",
        UnloadProfilesAfter::TwoHours => " Idle profiles unload after 2 hours.",
    };
    format!("{tabs}.{load}{unload}")
}

pub fn clean_up_value(settings: &Settings) -> String {
    match settings.clean_up_inactive_tabs_after_minutes {
        None => "never".to_owned(),
        Some(minutes) => format!("{}", minutes.round() as i64),
    }
}

fn duration_title(minutes: i64) -> String {
    let (amount, unit) = if minutes % (24 * 60) == 0 {
        (minutes / (24 * 60), "days")
    } else if minutes % 60 == 0 {
        (minutes / 60, "hours")
    } else {
        (minutes, "minutes")
    };
    let unit = if amount == 1 {
        &unit[..unit.len() - 1]
    } else {
        unit
    };
    format!("{amount} {unit}")
}

pub const MAX_DURATION_MINUTES: i64 = 365 * 1440;
pub const DURATION_UNITS: [(&str, &str, i64); 3] = [
    ("minutes", "Minutes", 1),
    ("hours", "Hours", 60),
    ("days", "Days", 1440),
];

pub fn duration_parts(minutes: i64) -> (i64, &'static str) {
    if minutes % 1440 == 0 {
        (minutes / 1440, "days")
    } else if minutes % 60 == 0 {
        (minutes / 60, "hours")
    } else {
        (minutes, "minutes")
    }
}

pub fn duration_minutes(amount: &str, unit: &str) -> Option<i64> {
    let text = amount.trim();
    let mut parts = text.splitn(2, '.');
    let whole = parts.next()?;
    let fraction = parts.next();
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    if !digits(whole) || fraction.is_some_and(|f| !digits(f)) {
        return None;
    }
    let per = DURATION_UNITS.iter().find(|(key, _, _)| *key == unit)?.2;
    let value: f64 = text.parse().ok()?;
    let minutes = (value * per as f64).round();
    (minutes >= 1.0 && minutes <= MAX_DURATION_MINUTES as f64).then_some(minutes as i64)
}

pub fn clean_up_choices(settings: &Settings) -> Vec<(String, String)> {
    let mut choices: Vec<(String, String)> = rows::CLEAN_UP
        .iter()
        .map(|(value, title)| ((*value).to_owned(), (*title).to_owned()))
        .collect();
    let current = clean_up_value(settings);
    if !choices.iter().any(|(value, _)| *value == current) {
        let minutes = current.parse::<i64>().unwrap_or(0).max(1);
        let at = choices
            .iter()
            .skip(1)
            .position(|(value, _)| value.parse::<i64>().unwrap_or(0) > minutes)
            .map_or(choices.len(), |index| index + 1);
        choices.insert(at, (current, duration_title(minutes)));
    }
    let custom_at = choices
        .iter()
        .position(|(value, _)| value == "720")
        .map_or(choices.len(), |index| index + 1);
    choices.insert(
        custom_at,
        (CUSTOM_CLEAN_UP.to_owned(), "Custom…".to_owned()),
    );
    choices
}

pub const CUSTOM_CLEAN_UP: &str = "custom";

pub fn ctrl_tab_summary(settings: &Settings) -> String {
    use ardia_state::settings::{TabSwitcherOrder, TabSwitcherView};
    match (settings.tab_switcher_order, settings.tab_switcher_view) {
        (TabSwitcherOrder::Recent, TabSwitcherView::Thumbnails) => {
            "Goes to your recent tabs, with page previews."
        }
        (TabSwitcherOrder::Recent, TabSwitcherView::CompactList) => {
            "Goes to your recent tabs, with a compact list."
        }
        (TabSwitcherOrder::Recent, TabSwitcherView::None) => "Goes to your recent tabs.",
        (TabSwitcherOrder::InOrder, TabSwitcherView::Thumbnails) => {
            "Steps through your tabs in order, with page previews."
        }
        (TabSwitcherOrder::InOrder, TabSwitcherView::CompactList) => {
            "Steps through your tabs in order, with a compact list."
        }
        (TabSwitcherOrder::InOrder, TabSwitcherView::None) => "Steps through your tabs in order.",
    }
    .to_owned()
}

pub const SWITCH_TABS_KEY: &str = "\u{2303}Tab";

pub fn switch_tabs_key(platform: Platform) -> String {
    crate::settings::rows::keys_for(SWITCH_TABS_KEY, platform)
}

pub(super) fn shortcut_map(view: &SettingsWindowView) -> Rc<ardia_state::shortcuts::ShortcutMap> {
    view.sub.memo.shortcut_map.get(
        (
            SameArc(view.state.settings.clone()),
            SameArc(view.state.profile_order.clone()),
        ),
        |_| view.state.shortcut_map(Platform::current()),
    )
}

pub fn ctrl_tab_is_custom(view: &SettingsWindowView) -> bool {
    let map = shortcut_map(view);
    ardia_state::ctrl_tab_keys::ctrl_tab_keys(&map)
        == ardia_state::ctrl_tab_keys::CtrlTabKeys::Custom
}

fn command_variant_title(id: &str) -> String {
    let (command, arg) = id.split_once(':').unwrap_or((id, ""));
    ardia_state::commands::COMMANDS
        .iter()
        .find(|spec| spec.command.id() == command)
        .and_then(|spec| spec.variants.iter().find(|v| v.arg == arg))
        .map(|variant| variant.title.to_owned())
        .unwrap_or_default()
}

fn custom_switcher_query(map: &ardia_state::shortcuts::ShortcutMap, platform: Platform) -> String {
    use ardia_state::ctrl_tab_keys as keys;
    match keys::ctrl_tab_custom_target(map) {
        Some(keys::CtrlTabCustomTarget::Combo(combo)) => combo.format(platform),
        Some(keys::CtrlTabCustomTarget::Command(id)) => command_variant_title(id),
        None => String::new(),
    }
}

fn custom_ctrl_tab_note(view: &SettingsWindowView) -> Option<AnyElement> {
    use ardia_state::ctrl_tab_keys as keys;
    let platform = Platform::current();
    let map = shortcut_map(view);
    if keys::ctrl_tab_keys(&map) != keys::CtrlTabKeys::Custom {
        return None;
    }
    let p = view.look.p;
    let query = custom_switcher_query(&map, platform);
    let restored = keys::ctrl_tab_combos(&map)
        .map(|combos| keys::ctrl_tab_overrides(&view.state.settings.shortcuts, combos, &map));
    let switch_key = switch_tabs_key(platform);
    let mut use_ctrl_tab = PushButton::new("ctrl-tab-use", format!("Use {switch_key}"), &p);
    use_ctrl_tab = match restored {
        Some(shortcuts) => {
            let emit = view.emit.clone();
            let restore = patch(
                SettingsPatch::new().set("shortcuts", ardia_state::settings::to_json(&shortcuts)),
            );
            use_ctrl_tab.on_click(move |_, window, cx| {
                ardia_telemetry::counts::count("ctrl_tab_keys_restored");
                emit.send(restore.clone(), window, cx);
            })
        }
        None => use_ctrl_tab.disabled(true),
    };
    Some(
        div()
            .debug_selector(|| "ctrl-tab-custom-note".into())
            .mt(px(space::L))
            .flex()
            .items_center()
            .gap(px(space::S))
            .child(
                TextRole::Caption.apply(div())
                    .flex_1()
                    .min_w_0()
                    .text_color(p.text_secondary)
                    .child(format!(
                        "{switch_key} is set to something else in Shortcuts, so these apply to the Tab Switcher's own keys."
                    )),
            )
            .child(
                PushButton::new("ctrl-tab-show-keys", "Show in Shortcuts", &p).on_click({
                    let emit = view.emit.clone();
                    let reveal =
                        Msg::Command(SharedString::from(format!("{}{query}", super::KEYS_COMMAND)));
                    move |_, window, cx| {
                        ardia_telemetry::counts::count("ctrl_tab_keys_shown");
                        emit.send(reveal.clone(), window, cx);
                    }
                }),
            )
            .child(
                div()
                    .flex_none()
                    .debug_selector(|| "ctrl-tab-use".into())
                    .child(use_ctrl_tab),
            )
            .into_any_element(),
    )
}

pub fn description(view: &SettingsWindowView, row: &Row) -> Option<SharedString> {
    let settings = &view.state.settings;
    let dynamic: Option<String> = match row.id {
        "profiles.passwordManager" => {
            let profile = selected_profile(view).unwrap_or_else(|| default_profile(view));
            return crate::settings::extras::password_manager_description(view, &profile)
                .map(SharedString::from);
        }
        "profiles.offerToSavePasswords" => {
            let profile = selected_profile(view).unwrap_or_else(|| default_profile(view));
            crate::settings::extras::handed_over(view, &profile)
                .or_else(|| crate::settings::extras::passwords_kept_off_note(view, &profile))
        }
        "tabs.newTabPosition"
            if ardia_state::strip_mode::new_tabs_beside_by_genius(
                &view.state,
                top_tabs(&view.state),
            ) =>
        {
            Some("Genius opens new tabs next to the current one until you choose here.".to_owned())
        }
        "tabs.openLinksInLittleArdia" if view.state.air_traffic.fallback.is_some() => Some("Link routing in Automations overrides this setting.".to_owned()),
        "tabs.openLinksInLittleArdia" => Some(if settings.open_links_in_little_ardia {
            "A link from Discord, Slack or Mail opens in Little Ardia, a small window of its own. ⌘O moves it into Ardia; closing it throws it away.".to_owned()
        } else {
            "A link from Discord, Slack or Mail opens as a new tab in the Ardia window you used last.".to_owned()
        }),
        "tabs.autoHideTabs" => {
            if let Some(warning) = auto_hide_conflicts(view) {
                return Some(warning.into());
            }
            let platform = Platform::current();
            let keys = shortcut_map(view)
                .primary("toggleSidebar")
                .map(|shortcut| {
                    crate::i18n::tf(" {keys} toggles.", &[("keys", &shortcut.format(platform))])
                })
                .unwrap_or_default();
            Some(crate::i18n::tf(
                "Tabs slide away until you point at the {edge}.{keys}",
                &[
                    (
                        "edge",
                        crate::i18n::t(if top_tabs(&view.state) { "top edge" } else { "edge" }),
                    ),
                    ("keys", &keys),
                ],
            ))
        }
        "appearance.minimalismMode" => {
            let platform = Platform::current();
            let keys = view
                .state
                .shortcut_map(platform)
                .primary("toggleMinimalism")
                .map(|shortcut| {
                    crate::i18n::tf(" {keys} toggles it.", &[("keys", &shortcut.format(platform))])
                })
                .unwrap_or_default();
            Some(crate::i18n::tf(
                "Just tabs and the page, no toolbar.{keys}",
                &[("keys", &keys)],
            ))
        }
        "shortcuts.mouseGestures" if !settings.mouse_gestures => Some("Hold the right mouse button and draw on a page.".to_owned()),
        "advanced.sleepUnusedTabsAfter" if settings.sleep_unused_tabs_after.hours().is_none() => return None,
        "advanced.programControl" => view.host.program_control_note().map(|status| format!("{} {}", crate::i18n::t(row.description), crate::i18n::tr(&status))),
        "general.separateDownloadFolders" if settings.separate_download_folders => Some("Turning this off uses the default profile’s folder for all profiles.".to_owned()),
        "tabs.newTabUrl" if invalid_tab_address(&view.new_tab_typed) => Some("Enter a valid address, such as example.com. Your previous address is still in use.".to_owned()),
        "tabs.buttons" if top_tabs(&view.state) => Some("Hide Tabs in the toolbar.".to_owned()),
        "tabs.newTabOpens" | "appearance.newTabOpens" if settings.minimalism_mode => Some(
            "Minimalism mode opens the command bar. Your choice here comes back when you turn it off."
                .to_owned(),
        ),
        "advanced.memorySaver" if !settings.memory_saver => return None,
        "advanced.memorySaver" => {
            let level = memory_saver_level(settings);
            Some(match rows::MEMORY_SAVER.iter().find(|(value, _, _)| *value == level) {
                Some((_, _, text)) => (*text).to_owned(),
                None => memory_saver_custom_description(settings),
            })
        }
        "advanced.batterySaver" => {
            let current = text_value(settings, "batterySaverWhen");
            if current == "never" {
                return None;
            }
            rows::BATTERY_SAVER
                .iter()
                .find(|(value, _, _)| *value == current)
                .map(|(_, _, text)| (*text).to_owned())
        }
        "shortcuts.ctrlTab" => Some(if ctrl_tab_is_custom(view) {
            "Set to your own shortcuts below.".to_owned()
        } else {
            ctrl_tab_summary(settings)
        }),
        "shortcuts.peekModifier" if text_value(settings, "splitLinkModifier") == "alt" => Some(format!(
            "{} ⌥-click opens a split now: choosing it here moves split view back to ⌥⇧-click.",
            row.description
        )),
        "shortcuts.splitLinkModifier" if text_value(settings, "peekModifier") == "alt" => Some(format!(
            "{} ⌥-click peeks now: choosing it here moves Peek back to ⇧-click.",
            row.description
        )),
        "general.downloadsFolder" => view
            .host
            .download_settings(&default_profile(view))
            .map(|current| downloads_line(&current)),
        "profiles.profileDownloadsFolder" => selected_profile(view)
            .and_then(|profile| view.host.download_settings(&profile))
            .map(|current| downloads_line(&current)),
        "profiles.exportBookmarks" => view.sub.bookmarks_status.clone(),
        "general.shareDiagnostics" => Some(
            "Crashes and anonymous usage stats. Never sites, searches, or tabs.".to_owned(),
        ),
        "general.engineMode" if view.host.engine_mode_switching() => {
            Some(crate::settings::engines::mode_footer(view))
        }
        "general.openAtLogin" if view.login.is_some_and(|login| login.needs_approval) => Some(
            crate::platform_copy::PlatformCopy::current()
                .open_at_login_approval
                .to_owned(),
        ),
        "profiles.icon"
        | "profiles.syncThisProfile"
        | "profiles.clearBrowsingData"
        | "profiles.deleteProfile"
        | "profiles.shareTopApps" => crate::settings::profiles::description(view, row.id),
        _ => None,
    };
    match dynamic {
        Some(text) => Some(rows::shown_keys(&text)),
        None if row.explained => Some(rows::shown_keys(row.description)),
        None => None,
    }
}

pub fn title_of(view: &SettingsWindowView, row: &Row) -> SharedString {
    match row.id {
        "general.version" => crate::settings::updates::version_title(view),
        _ => rows::shown_keys(row.title),
    }
}

fn version_details(view: &SettingsWindowView) -> AnyElement {
    let p = view.look.p;
    let chromium = view
        .host
        .about()
        .and_then(|about| about.chromium_version)
        .unwrap_or_else(|| "…".to_owned());
    let version = view
        .host
        .about()
        .map(|about| about.app_version)
        .unwrap_or_default();
    let link = |id: &'static str, label: &'static str, msg: Msg| {
        crate::primitives::controls::PushButton::sized_link(
            id,
            crate::i18n::t(label),
            ardia_theme::tokens::TypeSize::Caption,
            crate::primitives::controls::LinkTone::Form,
            &p,
            view.emit.click(msg),
        )
        .debug_selector(move || id.into())
    };
    div()
        .flex()
        .flex_col()
        .children(crate::settings::updates::status_element(view))
        .child(
            div()
                .mt(px(space::XXS))
                .text_size(px(crate::primitives::tokens::type_size::caption()))
                .text_color(p.text_secondary)
                .child(format!("Chromium {chromium}")),
        )
        .child(
            div()
                .mt(px(space::XS))
                .flex()
                .gap(px(space::ML))
                .child(link(
                    "version-source",
                    "Source code",
                    open_page_owned(
                        view,
                        format!("https://github.com/ardia-browser/ardia/tree/v{version}"),
                    ),
                ))
                .child(link(
                    "version-licenses",
                    "Licenses",
                    open_page(view, "chrome://credits"),
                )),
        )
        .into_any_element()
}

fn row_shell(
    view: &SettingsWindowView,
    row: &'static Row,
    control: Option<AnyElement>,
    below: Option<AnyElement>,
    link: Option<Msg>,
) -> AnyElement {
    let p = view.look.p;
    let id = SharedString::from(format!("setting:{}", row.id));
    let description = description(view, row);
    let detail = description.is_some() || below.is_some();
    let body = FormRow::new(id, &p)
        .title(title_of(view, row))
        .reveal(view.flash_glow(row.id))
        .when_some(link, |this, msg| this.on_click(view.emit.click(msg)))
        .when(detail, |this| {
            this.description_element(
                div()
                    .when_some(description, |this, text| {
                        this.child(
                            row_description(text, &p).when(description_warns(view, row), |note| {
                                note.text_color(p.panel_text.warning)
                            }),
                        )
                    })
                    .children(below),
            )
        })
        .children(control.map(|control| div().flex_none().child(control)));
    div()
        .debug_selector(move || format!("setting:{}", row.id))
        .child(body)
        .into_any_element()
}

pub(super) fn invalid_tab_address(typed: &str) -> bool {
    !typed.trim().is_empty() && rows::custom_new_tab_url(typed).is_none()
}

fn description_warns(view: &SettingsWindowView, row: &Row) -> bool {
    (row.id == "tabs.autoHideTabs" && auto_hide_conflicts(view).is_some())
        || (row.id == "tabs.newTabUrl" && invalid_tab_address(&view.new_tab_typed))
}

fn group(p: &Palette, rows: Vec<AnyElement>) -> AnyElement {
    crate::primitives::list::group(p, rows).into_any_element()
}

fn section_header(
    p: &Palette,
    title: impl Into<SharedString>,
    detail: Option<&'static str>,
) -> AnyElement {
    crate::primitives::list::group_header(p, title, detail.map(Into::into)).into_any_element()
}

fn form_field(view: &SettingsWindowView, row: &'static Row, body: AnyElement) -> AnyElement {
    let p = view.look.p;
    revealed_block(
        view,
        row,
        div()
            .child(crate::primitives::sheets::sheet_label(&p).child(rows::shown_keys(row.title)))
            .child(body),
    )
}

pub(crate) fn revealed_block(
    view: &SettingsWindowView,
    row: &'static Row,
    block: gpui::Div,
) -> AnyElement {
    reveal_highlight(
        block
            .id(SharedString::from(format!("setting:{}", row.id)))
            .debug_selector(move || format!("setting:{}", row.id)),
        RevealFit::Around {
            corner: radius::card(),
        },
        view.flash_glow(row.id),
        &view.look.p,
    )
    .into_any_element()
}

pub struct PopupItem {
    pub value: Option<SharedString>,
    pub label: SharedString,
    pub checked: bool,
    pub verbatim: bool,
    pub msgs: Vec<Msg>,
}

pub fn pop_up_choices(items: &[PopupItem]) -> Vec<PopUpChoice> {
    items
        .iter()
        .map(|item| {
            let choice = if item.verbatim {
                PopUpChoice::raw(item.label.clone(), item.checked, item.msgs.clone())
            } else {
                PopUpChoice::new(item.label.clone(), item.checked, item.msgs.clone())
            };
            match &item.value {
                Some(value) => choice.value(value.clone()),
                None => choice,
            }
        })
        .collect()
}

pub fn popup(
    view: &SettingsWindowView,
    id: &str,
    label: impl Into<SharedString>,
    min_width: f32,
    disabled: bool,
    items: Vec<PopupItem>,
) -> AnyElement {
    popup_sized(view, (id, ""), label, min_width, disabled, items, false)
}

pub(super) fn popup_sized(
    view: &SettingsWindowView,
    (id, title): (&str, impl Into<SharedString>),
    label: impl Into<SharedString>,
    min_width: f32,
    disabled: bool,
    items: Vec<PopupItem>,
    fits_widest_choice: bool,
) -> AnyElement {
    let p = view.look.p;
    let verbatim = items
        .iter()
        .find(|item| item.checked)
        .is_some_and(|item| item.verbatim);
    let popup_id = SharedString::from(format!("popup:{id}"));
    let trigger = if verbatim {
        crate::primitives::controls::PopUp::raw(popup_id, label, &p)
    } else {
        crate::primitives::controls::PopUp::new(popup_id, label, &p)
    };
    let trigger = if fits_widest_choice {
        trigger.widest_of(
            items
                .iter()
                .map(|item| {
                    if item.verbatim {
                        item.label.clone()
                    } else {
                        crate::i18n::shared(item.label.clone())
                    }
                })
                .collect(),
        )
    } else {
        trigger
    };
    popup_control(
        view,
        id,
        trigger.label(title),
        min_width,
        disabled,
        move || pop_up_choices(&items),
    )
}

pub(super) fn profile_popup(
    view: &SettingsWindowView,
    id: &str,
    title: &'static str,
    current: &str,
    min_width: f32,
    pick: impl Fn(&str) -> Msg,
) -> AnyElement {
    let items: Vec<_> = pop_up_menu::profile_menu_rows(&view.state)
        .map(|row| row.choice(row.id.as_str() == current, vec![pick(row.id.as_str())]))
        .collect();
    let label = items
        .iter()
        .find(|item| item.checked)
        .map(|item| item.title.clone())
        .unwrap_or_default();
    let trigger = crate::primitives::controls::PopUp::raw(
        SharedString::from(format!("popup:{id}")),
        label,
        &view.look.p,
    )
    .label(title);
    popup_control(view, id, trigger, min_width, false, move || items)
}

fn popup_control(
    view: &SettingsWindowView,
    id: &str,
    trigger: crate::primitives::controls::PopUp,
    min_width: f32,
    disabled: bool,
    build: impl FnOnce() -> Vec<PopUpChoice> + 'static,
) -> AnyElement {
    let open = view.menu.as_deref() == Some(id) && !disabled;
    let items = std::cell::LazyCell::new(build);
    let host = view.host.clone();
    let emit = view.emit.clone();
    let selector = SharedString::from(format!("popup:{id}"));
    let menu_command = fitted_menu_command(id);
    let menu = open.then(|| {
        let items = items
            .iter()
            .enumerate()
            .map(|(index, item)| FittedItem {
                id: SharedString::from(format!("popup-item:{id}:{index}")),
                label: item.title.clone(),
                checked: item.checked,
                verbatim: true,
                swatch: item.swatch,
                msgs: item.msgs.clone(),
                ..FittedItem::default()
            })
            .collect();
        fitted_menu(view, popup_menu_id(id), min_width.max(160.), items)
    });
    div()
        .relative()
        .child(
            div().debug_selector(move || selector.to_string()).child(
                trigger
                    .min_width(min_width)
                    .native(true)
                    .disabled(disabled)
                    .on_popup(move |bounds, window, cx| {
                        if !pop_up_menu::show_choices_at(
                            Some(bounds),
                            &host,
                            &emit,
                            &items,
                            window,
                            cx,
                        ) {
                            emit.send(Msg::Command(menu_command.clone()), window, cx);
                        }
                    }),
            ),
        )
        .child(menu_trigger(view, popup_menu_id(id), open))
        .children(menu)
        .into_any_element()
}

fn popup_menu_id(id: &str) -> SharedString {
    SharedString::from(format!("popup-menu:{id}"))
}

pub use crate::settings::fitted_menu::{
    FittedItem, ItemState, MENU_ACTIVE_COMMAND, MENU_GAP, MENU_MARGIN, fitted_menu,
    fitted_menu_command, fitted_menu_of,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuPlace {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub max_height: f32,
    pub above: bool,
}

pub fn place_menu(
    trigger: gpui::Bounds<gpui::Pixels>,
    viewport: gpui::Size<gpui::Pixels>,
    width: f32,
    content: f32,
    gap: f32,
    margin: f32,
) -> MenuPlace {
    let (view_width, view_height) = (f32::from(viewport.width), f32::from(viewport.height));
    let width = width.min((view_width - 2.0 * margin).max(0.0));
    let right = f32::from(trigger.right())
        .min(view_width - margin)
        .max(margin + width);
    let below = view_height - margin - f32::from(trigger.bottom()) - gap;
    let over = f32::from(trigger.top()) - gap - margin;
    let above = content > below && over > below;
    let max_height = if above { over } else { below }
        .min(view_height - 2.0 * margin)
        .max(0.0);
    let height = content.min(max_height);
    let top = if above {
        f32::from(trigger.top()) - gap - height
    } else {
        f32::from(trigger.bottom()) + gap
    };
    MenuPlace {
        left: right - width,
        top: top.min(view_height - margin - height).max(margin),
        width,
        max_height,
        above,
    }
}

pub fn menu_trigger(view: &SettingsWindowView, menu: SharedString, open: bool) -> AnyElement {
    let anchors = Rc::clone(&view.menu_anchors);
    gpui::canvas(
        move |bounds, window, _| {
            let previous = anchors.borrow_mut().insert(menu, bounds);
            if open && previous != Some(bounds) {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

fn choice_popup(
    view: &SettingsWindowView,
    row: &'static Row,
    current: &str,
    options: Vec<(String, String)>,
    min_width: f32,
    disabled: bool,
    pick: impl Fn(&str) -> Vec<Msg>,
) -> AnyElement {
    choice_popup_with(
        view, row, current, options, min_width, disabled, false, pick,
    )
}

fn raw_choice_popup(
    view: &SettingsWindowView,
    row: &'static Row,
    current: &str,
    options: Vec<(String, String)>,
    min_width: f32,
    disabled: bool,
    pick: impl Fn(&str) -> Vec<Msg>,
) -> AnyElement {
    choice_popup_with(view, row, current, options, min_width, disabled, true, pick)
}

#[allow(clippy::too_many_arguments)]
fn choice_popup_with(
    view: &SettingsWindowView,
    row: &'static Row,
    current: &str,
    options: Vec<(String, String)>,
    min_width: f32,
    disabled: bool,
    verbatim: bool,
    pick: impl Fn(&str) -> Vec<Msg>,
) -> AnyElement {
    let label = options
        .iter()
        .find(|(value, _)| value == current)
        .map(|(_, label)| label.clone())
        .unwrap_or_default();
    let items = options
        .into_iter()
        .map(|(value, title)| PopupItem {
            checked: value == current,
            verbatim,
            msgs: pick(&value),
            value: Some(value.into()),
            label: title.into(),
        })
        .collect();
    popup_sized(
        view,
        (row.id, row.title),
        label,
        min_width,
        disabled,
        items,
        false,
    )
}

fn static_choice_popup(
    view: &SettingsWindowView,
    row: &'static Row,
    current: &str,
    options: rows::Options,
    min_width: f32,
    disabled: bool,
    pick: impl Fn(&str) -> Vec<Msg> + 'static,
) -> AnyElement {
    let selected = options.iter().find(|(value, _)| *value == current);
    let label = selected
        .map(|(_, title)| rows::shown_keys(title))
        .unwrap_or_default();
    let trigger = crate::primitives::controls::PopUp::new(
        SharedString::from(format!("popup:{}", row.id)),
        label,
        &view.look.p,
    )
    .label(row.title);
    popup_control(view, row.id, trigger, min_width, disabled, move || {
        options
            .iter()
            .map(|&(value, title)| {
                PopUpChoice::new(
                    rows::shown_keys(title),
                    selected.is_some_and(|(selected, _)| *selected == value),
                    pick(value),
                )
                .value(SharedString::new_static(value))
            })
            .collect()
    })
}

fn setting_popup(
    view: &SettingsWindowView,
    row: &'static Row,
    key: &'static str,
    options: rows::Options,
) -> AnyElement {
    let current = match key {
        "addressBarAction" => rows::address_bar_choice(&view.state.settings).0.to_owned(),
        _ => text_value(&view.state.settings, key),
    };
    static_choice_popup(view, row, &current, options, 120., false, move |value| {
        vec![set(key, value.to_owned())]
    })
}

fn toggle(
    view: &SettingsWindowView,
    key: &'static str,
    on: bool,
    msg: impl Fn(bool) -> Msg + 'static,
) -> AnyElement {
    toggle_in(view, key, on, false, None, msg)
}

pub fn toggle_label(key: &str) -> SharedString {
    toggle_label_on(ardia_state::shortcuts::Platform::current(), key).into()
}

pub fn toggle_label_on(platform: ardia_state::shortcuts::Platform, key: &str) -> String {
    let title = match key {
        "shareDiagnostics" => crate::settings::data::SHARING_TOGGLE,
        "sidebarTextContrast" => "Higher contrast sidebar text",
        _ => rows::toggle_title(key).unwrap_or_default(),
    };
    rows::keys_for(title, platform)
}

fn toggle_in(
    view: &SettingsWindowView,
    key: &'static str,
    on: bool,
    disabled: bool,
    observed_control: Option<u16>,
    msg: impl Fn(bool) -> Msg + 'static,
) -> AnyElement {
    let emit = view.emit.clone();
    div()
        .debug_selector(move || format!("toggle:{key}"))
        .child(
            Toggle::new(
                SharedString::from(format!("toggle:{key}")),
                on,
                &view.look.p,
            )
            .label(toggle_label(key))
            .observed_control(observed_control)
            .disabled(disabled)
            .on_toggle(move |value, window, cx| emit.send(msg(value), window, cx)),
        )
        .into_any_element()
}

pub(crate) fn setting_toggle(view: &SettingsWindowView, key: &'static str) -> AnyElement {
    let settings = &view.state.settings;
    let on = match key {
        "commandBarShowPinned" => settings.command_bar_shows_pinned(),
        _ => bool_value(settings, key),
    };
    toggle_in(
        view,
        key,
        on,
        false,
        Some(crate::press_telemetry::dead_click::SETTINGS_TOGGLE),
        move |value| set(key, value),
    )
}

fn checklist(view: &SettingsWindowView, row: &'static Row, items: rows::Options) -> AnyElement {
    let p = view.look.p;
    let checked: Vec<_> = items
        .iter()
        .map(|(key, _)| bool_value(&view.state.settings, key))
        .collect();
    let count = checked.iter().filter(|on| **on).count();
    let summary = match count {
        0 => crate::i18n::t("None").to_owned(),
        n if n == items.len() => crate::i18n::t("All").to_owned(),
        _ => crate::i18n::tf("{count} selected", &[("count", &count.to_string())]),
    };
    let values = checked.clone();
    let emit = view.emit.clone();
    let trigger = PopUp::raw(
        SharedString::from(format!("checklist:{}", row.id)),
        summary,
        &p,
    )
    .native(true)
    .label(row.title);
    div()
        .debug_selector(move || format!("checklist:{}", row.id))
        .child(
            Select::new(
                trigger,
                items
                    .iter()
                    .map(|(_, label)| (rows::shown_keys(label), None))
                    .collect(),
                checked.iter().position(|on| *on).unwrap_or(0),
                move |index, window, cx| {
                    if let Some((key, _)) = items.get(index) {
                        emit.send(set(key, !values[index]), window, cx);
                    }
                },
            )
            .multiple(checked)
            .native_menu(view.host.clone()),
        )
        .into_any_element()
}

struct Card {
    id: SharedString,
    title: &'static str,
    caption: SharedString,
    show_caption: bool,
    selected: bool,
    height: f32,
    picture: AnyElement,
    msg: Msg,
}

fn picture_card(view: &SettingsWindowView, card: Card) -> AnyElement {
    let Card {
        id,
        title,
        caption,
        show_caption,
        selected,
        height,
        picture,
        msg,
    } = card;
    let title = crate::i18n::t(title);
    let caption = crate::i18n::shared(caption);
    let p = view.look.p;
    let selector = id.clone();
    let picture_selector = id.clone();
    let group_name = SharedString::from(format!("picture:{id}"));
    crate::primitives::controls::PushButton::choice(id, title, selected)
        .when(!show_caption && !caption.is_empty(), |this| {
            this.aria_description(caption.clone())
        })
        .group(group_name.clone())
        .debug_selector(move || selector.to_string())
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(space::M))
        .on_click(view.emit.click(msg))
        .child(
            div()
                .id("picture")
                .debug_selector(move || format!("{picture_selector}:picture"))
                .w_full()
                .h(px(height))
                .flex()
                .child(picture)
                .map(|face| PushButton::picture_frame(face, group_name, selected, &p)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(space::XXS))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::XS))
                        .when(selected, |this| {
                            this.child(icon(Icon::CheckCircleFill, 12., p.form_accent))
                        })
                        .child(
                            TextRole::Supporting
                                .apply(div())
                                .text_color(if selected { p.text } else { p.text_secondary })
                                .child(title),
                        ),
                )
                .when(show_caption && !caption.is_empty(), |this| {
                    this.child(
                        crate::settings::panes::caption_text()
                            .text_color(p.text_tertiary)
                            .text_center()
                            .child(caption),
                    )
                }),
        )
        .into_any_element()
}

fn card_picture(
    view: &SettingsWindowView,
    id: &str,
    value: &str,
    top: bool,
    right: bool,
) -> AnyElement {
    use crate::settings::mini_window as mw;
    let p = &view.look.p;
    let settings = &view.state.settings;
    match id {
        "tabs.layout" => mw::tab_layout(p, value == "top", right),
        "appearance.theme" => match value {
            "auto" => div()
                .size_full()
                .flex()
                .child(div().flex_1().h_full().child(mw::mode(
                    &view.look.theme_in(false),
                    (mw::CARD_INNER_RADIUS, 0.),
                )))
                .child(div().flex_1().h_full().child(mw::mode(
                    &view.look.theme_in(true),
                    (0., mw::CARD_INNER_RADIUS),
                )))
                .into_any_element(),
            other => mw::mode(
                &view.look.theme_in(other == "dark"),
                (mw::CARD_INNER_RADIUS, mw::CARD_INNER_RADIUS),
            ),
        },
        "appearance.interfaceStyle" => mw::style(&view.look, value == "glass"),
        "tabs.ctrlTab" => mw::switcher_order(p, value),
        "tabs.tabSwitcherView" => mw::switcher_view(p, value),
        "tabs.afterClosingTab" => mw::after_closing(p, value, top, right),
        "appearance.addressBar" => mw::address_bar(p, value),
        "appearance.newTabCommandBar" => mw::new_tab_command_bar(p, value == "expanded"),
        "appearance.commandBarPlacement" => {
            let address = if top {
                "toolbar".to_owned()
            } else {
                text_value(settings, "addressBar")
            };
            mw::command_bar(p, value, &address)
        }
        _ => mw::tab_layout(p, top, right),
    }
}

fn cards(
    view: &SettingsWindowView,
    row: &'static Row,
    labelled: bool,
    current: &str,
    options: rows::Cards,
    pick: impl Fn(&str) -> Msg,
) -> AnyElement {
    let settings = &view.state.settings;
    let height = if matches!(row.id, "appearance.theme" | "appearance.interfaceStyle") {
        PICTURE_MEDIUM
    } else {
        PICTURE_LARGE
    };
    let top = top_tabs(&view.state);
    let right = text_value(settings, "sidebarSide") == "right";
    let body = div()
        .id(SharedString::from(format!("cards:{}", row.id)))
        .role(crate::primitives::a11y::Role::RadioGroup)
        .flex()
        .gap(px(space::XL))
        .children(options.iter().map(|(value, title, caption)| {
            let picture = card_picture(view, row.id, value, top, right);
            picture_card(
                view,
                Card {
                    id: SharedString::from(format!("card:{}:{value}", row.id)),
                    title,
                    caption: SharedString::new_static(caption),
                    show_caption: !matches!(
                        row.id,
                        "tabs.afterClosingTab"
                            | "tabs.ctrlTab"
                            | "tabs.tabSwitcherView"
                            | "appearance.addressBar"
                            | "appearance.commandBarPlacement"
                    ),
                    selected: *value == current,
                    height,
                    picture,
                    msg: pick(value),
                },
            )
        }))
        .into_any_element();
    let body = match row.id {
        "tabs.ctrlTab" => match custom_ctrl_tab_note(view) {
            Some(note) => div().child(body).child(note).into_any_element(),
            None => body,
        },
        _ => body,
    };
    if labelled {
        form_field(view, row, body)
    } else {
        revealed_block(view, row, div().child(body))
    }
}

fn profile_colour(view: &SettingsWindowView, row: &'static Row) -> AnyElement {
    use crate::settings::theme_section as te;
    let p = view.look.p;
    let Some(profile_id) = selected_profile(view) else {
        return div().into_any_element();
    };
    let Some(target) =
        te::ThemeTarget::from_state(&view.state, &profile_id, view.look.system_dark())
    else {
        return div().into_any_element();
    };
    let preset = target.preset;
    let detail = target.detail();
    let chosen = Some(preset);
    let edited = target
        .stored
        .as_deref()
        .map(|theme| crate::primitives::theme_bridge::hsla(theme.accent()));
    let swatch_row = div()
        .debug_selector(move || format!("setting:{}", row.id))
        .child(
            FormRow::new(SharedString::from(format!("setting:{}", row.id)), &p)
                .title(rows::shown_keys(row.title))
                .description(detail)
                .reveal(view.flash_glow(row.id))
                .child(te::swatches(&view.emit, &profile_id, chosen, edited)),
        )
        .into_any_element();
    let editor = div()
        .p(px(space::L))
        .child(te::editor(
            &view.emit,
            &view.host,
            target,
            view.theme_stop,
            &p,
        ))
        .into_any_element();
    div()
        .child(
            crate::primitives::list::group_header(&p, "Theme", None)
                .child(te::arc_button(view, profile_id)),
        )
        .child(group(&p, vec![swatch_row, editor]))
        .into_any_element()
}

pub fn reordered(order: &[ProfileId], moving: &str, before: &str) -> Option<Vec<ProfileId>> {
    let from = order.iter().position(|id| id.as_str() == moving)?;
    let to = order.iter().position(|id| id.as_str() == before)?;
    if from == to {
        return None;
    }
    let mut next = order.to_vec();
    let item = next.remove(from);
    next.insert(to, item);
    Some(next)
}

fn profile_bar(view: &SettingsWindowView) -> AnyElement {
    crate::settings::profiles::profile_bar(view)
}

fn plural(count: usize, word: &str) -> String {
    if count == 1 {
        format!("1 {word}")
    } else {
        format!("{count} {word}s")
    }
}

pub fn profile_stats(view: &SettingsWindowView, profile: &ProfileId) -> String {
    let store = view.host.store();
    view.sub
        .memo
        .profile_stats
        .get((store.revision(), profile.clone()), |_| {
            let state = store.snapshot();
            let history = match state.history_of(profile) {
                Some(history) => format!("{} in history", plural(history.len(), "page")),
                None => "History not loaded yet".to_owned(),
            };
            let bookmarks = state.bookmarks_of(profile).map(bookmark_count).unwrap_or(0);
            format!("{history} · {}", plural(bookmarks, "bookmark"))
        })
        .as_ref()
        .clone()
}

fn bookmark_count(tree: &std::sync::Arc<ardia_state::bookmarks::BookmarkTree>) -> usize {
    thread_local! {
        static COUNTED: std::cell::RefCell<Option<(std::sync::Weak<ardia_state::bookmarks::BookmarkTree>, usize)>> =
            const { std::cell::RefCell::new(None) };
    }
    COUNTED.with(|counted| {
        let mut counted = counted.borrow_mut();
        if let Some((seen, count)) = counted.as_ref()
            && std::ptr::eq(seen.as_ptr(), std::sync::Arc::as_ptr(tree))
        {
            return *count;
        }
        let count = tree.rows().count();
        *counted = Some((std::sync::Arc::downgrade(tree), count));
        count
    })
}

pub fn shown_tab_layout(state: &ardia_state::BrowserState) -> TabLayout {
    state
        .focus_order
        .iter()
        .chain(state.window_order.iter())
        .find(|id| {
            state
                .windows
                .get(*id)
                .is_some_and(|window| window.kind.shows_sidebar())
        })
        .map_or(state.settings.tab_layout, |window| {
            state.tab_layout(window.as_str())
        })
}

fn tab_layout(view: &SettingsWindowView, row: &'static Row) -> AnyElement {
    const LAYOUTS: rows::Cards = &[
        ("sidebar", "Vertical sidebar", ""),
        ("top", "Horizontal row", ""),
    ];
    let current = if shown_tab_layout(&view.state) == TabLayout::Top {
        "top"
    } else {
        "sidebar"
    };
    cards(view, row, false, current, LAYOUTS, |value| {
        set("tabLayout", value.to_owned())
    })
}

fn after_closing(view: &SettingsWindowView, row: &'static Row) -> AnyElement {
    let options = if shown_tab_layout(&view.state) == TabLayout::Top {
        rows::AFTER_CLOSING_ACROSS
    } else {
        rows::AFTER_CLOSING_DOWN
    };
    let current = text_value(&view.state.settings, "afterClosingTab");
    cards(view, row, true, &current, options, |value| {
        set("afterClosingTab", value.to_owned())
    })
}

pub fn tab_strip_modes(
    current: &str,
    list_keys: Option<&str>,
) -> Vec<(&'static str, &'static str, String)> {
    let keys = list_keys.map(|k| format!(" ({k})")).unwrap_or_default();
    let mut modes = vec![
        (
            "simple",
            "Simple",
            format!(
                "Every tab gets one width and keeps its title. A count beside + opens every tab{keys}."
            ),
        ),
        (
            "genius",
            "Genius",
            "Simple, plus: tabs open beside their source, and sleeping tabs fold to icons."
                .to_owned(),
        ),
    ];
    if current == "classic" {
        modes.push((
            "classic",
            "Classic",
            "The selected tab stays wider, and other tabs shrink to icons as the row fills."
                .to_owned(),
        ));
    }
    modes
}

fn tab_strip_mode(view: &SettingsWindowView, row: &'static Row) -> AnyElement {
    let current = text_value(&view.state.settings, "tabStripMode");
    let keys = crate::keybindings::hint(&view.state, "searchTabs");
    let body = div()
        .flex()
        .gap(px(space::XL))
        .children(tab_strip_modes(&current, keys.as_deref()).into_iter().map(
            |(value, title, caption)| {
                let msg = if value == current {
                    Msg::Noop
                } else {
                    set("tabStripMode", value)
                };
                picture_card(
                    view,
                    Card {
                        id: SharedString::from(format!("card:{}:{value}", row.id)),
                        title,
                        caption: caption.into(),
                        show_caption: true,
                        selected: value == current,
                        height: PICTURE_LARGE,
                        picture: crate::settings::strip_mode_previews::preview(&view.look.p, value),
                        msg,
                    },
                )
            },
        ))
        .into_any_element();
    form_field(view, row, body)
}

pub const CONTAINER_INDICATORS: [(&str, &str, &str); 3] = [
    ("tint", "Tint", "The tab takes on the container color."),
    ("lines", "Lines", "A colored line marks the tab."),
    ("glossy", "Glossy", "A color sheen fades down the tab."),
];

fn tab_indicator(view: &SettingsWindowView, row: &'static Row) -> AnyElement {
    let current = match text_value(&view.state.settings, "containerIndicator").as_str() {
        "lines" => "lines",
        "glossy" => "glossy",
        _ => "tint",
    };
    let body = div()
        .flex()
        .gap(px(space::XL))
        .children(
            CONTAINER_INDICATORS
                .into_iter()
                .map(|(value, title, caption)| {
                    let msg = if value == current {
                        Msg::Noop
                    } else {
                        set("containerIndicator", value)
                    };
                    picture_card(
                        view,
                        Card {
                            id: SharedString::from(format!("card:{}:{value}", row.id)),
                            title,
                            caption: caption.into(),
                            show_caption: false,
                            selected: value == current,
                            height: PICTURE_MEDIUM,
                            picture: crate::settings::indicator_previews::preview(
                                &view.look.p,
                                ardia_state::settings::ContainerIndicator::from_key(value)
                                    .unwrap_or_default(),
                            ),
                            msg,
                        },
                    )
                }),
        )
        .into_any_element();
    form_field(view, row, body)
}

fn command_bar_placement(view: &SettingsWindowView, row: &'static Row) -> AnyElement {
    let settings = &view.state.settings;
    let current = if text_value(settings, "commandBarPlacement") == "field" {
        "field"
    } else {
        "centred"
    };
    let body = cards(
        view,
        row,
        true,
        current,
        rows::COMMAND_BAR_PLACES,
        |value| set("commandBarPlacement", value.to_owned()),
    );
    let p = view.look.p;
    div()
        .child(body)
        .when(settings.minimalism_mode, |this| {
            this.child(
                div()
                    .mt(px(space::M))
                    .text_center()
                    .text_size(px(crate::primitives::tokens::type_size::caption()))
                    .text_color(p.text_tertiary)
                    .child(rows::shown_keys("Minimalism mode hides the address, so ⌘L opens in the center while it’s on.")),
            )
        })
        .into_any_element()
}

fn amount_slider(
    view: &SettingsWindowView,
    row: &Row,
    id: &'static str,
    fraction: f32,
    label: String,
    reset: Option<Msg>,
    change: impl Fn(f32) -> Msg + 'static,
) -> AnyElement {
    let p = view.look.p;
    let emit = view.emit.clone();
    div()
        .debug_selector(move || format!("slider:{id}"))
        .flex()
        .items_center()
        .gap(px(space::M))
        .children(reset.map(|msg| {
            IconButton::new(SharedString::from(format!("reset:{id}")), Icon::Undo, &p)
                .size(ardia_theme::tokens::icon_button::S)
                .tooltip("Follow the Theme", &p)
                .on_click(view.emit.click(msg))
        }))
        .child(
            crate::primitives::controls::slider_well(id).child(
                Slider::new(SharedString::from(format!("slider:{id}")), fraction, &p)
                    .contained()
                    .keyboard(title_of(view, row), label.clone())
                    .on_change(move |fraction, window, cx| emit.send(change(fraction), window, cx)),
            ),
        )
        .child(
            div()
                .w(px(36.))
                .text_right()
                .text_size(px(crate::primitives::tokens::type_size::small()))
                .text_color(p.text_secondary)
                .child(label),
        )
        .into_any_element()
}

fn caption_colors(opacity: u8) -> (gpui::Hsla, gpui::Hsla) {
    use crate::primitives::theme_bridge::hsla;
    use ardia_theme::tokens::media;

    (
        hsla(media::FOREGROUND),
        hsla(media::BACKDROP.with_alpha(f32::from(opacity) / 100.)),
    )
}

fn caption_scene(color: gpui::Hsla) -> gpui::Hsla {
    use crate::primitives::theme_bridge::{hsla, theme_color};
    use ardia_theme::tokens::{media, opacity};

    let scene = theme_color(color).opaque();
    if scene.contrast_ratio(media::FOREGROUND) >= 4.5 {
        hsla(scene)
    } else {
        hsla(scene.mix(media::BACKDROP, opacity::MUTED))
    }
}

fn caption_preview(settings: &Settings, p: &Palette) -> AnyElement {
    use crate::primitives::tokens::spacing;
    use ardia_state::settings::{CaptionWeight, Placement};
    use ardia_theme::tokens::opacity;
    use gpui::FontWeight;

    let (size, line_height, _) = TextRole::Title.metrics();
    let (text, backdrop) = caption_colors(settings.pip_caption_opacity);
    let scale = f32::from(settings.pip_caption_size) / 100.;
    let weight = match settings.pip_caption_weight {
        CaptionWeight::Regular => FontWeight::NORMAL,
        CaptionWeight::Medium => FontWeight::MEDIUM,
        CaptionWeight::Bold => FontWeight::BOLD,
    };
    let lines = [
        "The sun is rising",
        "over the mountains",
        "and the lake below.",
    ];
    div()
        .debug_selector(|| "pip-caption-preview".into())
        .mx(px(ROW_PAD_X))
        .mb(px(ROW_PAD_Y))
        .min_h(px(line_height * 6. + spacing(space::L)))
        .rounded(px(radius::control()))
        .bg(gpui::linear_gradient(
            150.,
            gpui::linear_color_stop(
                caption_scene(p.accent.blend(p.scrim.alpha(opacity::MUTED))),
                0.,
            ),
            gpui::linear_color_stop(
                caption_scene(p.accent.blend(p.on_accent.opacity(opacity::DIMMED))),
                1.,
            ),
        ))
        .flex()
        .flex_col()
        .items_center()
        .py(px(spacing(space::L)))
        .when(settings.pip_caption_position == Placement::Bottom, |this| {
            this.justify_end()
        })
        .child(
            div()
                .rounded(px(radius::badge()))
                .px(px(spacing(space::M)))
                .py(px(spacing(space::XS)))
                .bg(backdrop)
                .text_color(text)
                .text_size(px(size * scale))
                .line_height(px(line_height * scale))
                .font_weight(weight)
                .text_center()
                .children(
                    lines
                        .into_iter()
                        .take(usize::from(settings.pip_caption_lines))
                        .map(|line| div().child(crate::i18n::text(line))),
                ),
        )
        .into_any_element()
}

fn page_frame(view: &SettingsWindowView, row: &Row) -> AnyElement {
    use ardia_theme::layout::PAGE_FRAME_MAX;
    let settings = &view.state.settings;
    let max = f64::from(PAGE_FRAME_MAX);
    let shown = if settings.borderless_mode {
        0.0
    } else {
        settings.page_frame
    };
    let label = if shown <= 0.0 {
        "None".to_owned()
    } else {
        format!("{shown:.0} pt")
    };
    amount_slider(
        view,
        row,
        "pageFrame",
        (shown / max) as f32,
        label,
        None,
        move |fraction| {
            let next = (f64::from(fraction) * max).round();
            if next <= 0.0 {
                set("borderlessMode", true)
            } else {
                patch(
                    SettingsPatch::new()
                        .set("borderlessMode", false)
                        .set("pageFrame", next),
                )
            }
        },
    )
}

fn glass_tint(view: &SettingsWindowView, row: &Row) -> AnyElement {
    let settings = &view.state.settings;
    let shown = if settings.glass_tint_with_theme {
        settings.glass_tint_amount
    } else {
        0.0
    };
    let percent = (shown * 100.0).round();
    let label = if percent <= 0.0 {
        "Off".to_owned()
    } else {
        format!("{percent:.0} %")
    };
    amount_slider(
        view,
        row,
        "glassTint",
        shown as f32,
        label,
        None,
        |fraction| {
            let next = (f64::from(fraction) * 100.0).round() / 100.0;
            if next <= 0.0 {
                set("glassTintWithTheme", false)
            } else {
                patch(
                    SettingsPatch::new()
                        .set("glassTintWithTheme", true)
                        .set("glassTintAmount", next),
                )
            }
        },
    )
}

fn tab_corners(view: &SettingsWindowView, row: &Row) -> AnyElement {
    use ardia_state::settings::TAB_CORNERS_MAX;
    let in_force = f64::from(crate::sidebar::row_look::chrome_radius());
    let chosen = view.state.settings.tab_corner_radius;
    let value = chosen.unwrap_or(in_force);
    let reset = chosen.map(|_| set("tabCornerRadius", Value::Null));
    amount_slider(
        view,
        row,
        "tabCornerRadius",
        (value / TAB_CORNERS_MAX).clamp(0.0, 1.0) as f32,
        format!("{value:.0} pt"),
        reset,
        |fraction| {
            set(
                "tabCornerRadius",
                (f64::from(fraction) * TAB_CORNERS_MAX).round(),
            )
        },
    )
}

pub fn menu_paths() -> &'static HashMap<String, Vec<String>> {
    &menu_layout().0
}

pub fn menu_order() -> &'static [String] {
    &menu_layout().1
}

pub fn menu_position(id: &str) -> usize {
    menu_layout().2.get(id).copied().unwrap_or(usize::MAX)
}

type MenuLayout = (
    HashMap<String, Vec<String>>,
    Vec<String>,
    HashMap<String, usize>,
);

fn menu_layout() -> &'static MenuLayout {
    static LAYOUT: OnceLock<MenuLayout> = OnceLock::new();
    LAYOUT.get_or_init(build_menu_paths)
}

#[cfg(target_os = "macos")]
fn build_menu_paths() -> MenuLayout {
    use crate::settings::shortcut_rows::listed_per_variant;
    use ardia_engine::macos::menu::{Menu, MenuContext, MenuItem, dia_menu_bar};
    fn shortcut_id(id: &str, arg: Option<&str>) -> String {
        match (id, arg) {
            ("quit", _) => "std:quit:".to_owned(),
            (id, Some(arg)) if listed_per_variant(id) => format!("{id}:{arg}"),
            _ => id.to_owned(),
        }
    }

    fn walk(
        menu: &Menu,
        hidden: bool,
        path: &mut Vec<String>,
        out: &mut HashMap<String, Vec<String>>,
    ) {
        path.push(menu.title.clone());
        for item in &menu.items {
            match item {
                MenuItem::Command(command)
                    if (command.hidden == hidden && command.arg.is_none())
                        || (!hidden && listed_per_variant(&command.command)) =>
                {
                    let id = shortcut_id(&command.command, command.arg.as_deref());
                    out.entry(id).or_insert_with(|| path.clone());
                }
                MenuItem::Standard(standard)
                    if !hidden && !standard.hidden && !standard.alternate =>
                {
                    out.entry(format!("std:{}", standard.action))
                        .or_insert_with(|| path.clone());
                }
                MenuItem::Submenu(menu) => walk(menu, hidden, path, out),
                _ => {}
            }
        }
        path.pop();
    }
    let bar = dia_menu_bar(&MenuContext {
        app_name: "Ardia".to_owned(),
        ..MenuContext::default()
    });
    let mut out = HashMap::new();
    for hidden in [false, true] {
        for menu in &bar.menus {
            walk(menu, hidden, &mut Vec::new(), &mut out);
        }
    }
    let order = bar.menus.iter().map(|menu| menu.title.clone()).collect();
    let mut positions = HashMap::new();
    fn standards(items: &[MenuItem], positions: &mut HashMap<String, usize>, at: &mut usize) {
        for item in items {
            match item {
                MenuItem::Command(command) => {
                    let id = shortcut_id(&command.command, command.arg.as_deref());
                    positions.entry(id).or_insert(*at);
                    *at += 1;
                }
                MenuItem::Standard(standard) => {
                    positions
                        .entry(format!("std:{}", standard.action))
                        .or_insert(*at);
                    *at += 1;
                }
                MenuItem::Submenu(menu) => standards(&menu.items, positions, at),
                MenuItem::Separator => {}
            }
        }
    }
    let mut at = 0;
    for menu in &bar.menus {
        standards(&menu.items, &mut positions, &mut at);
    }
    (out, order, positions)
}

#[cfg(not(target_os = "macos"))]
fn build_menu_paths() -> MenuLayout {
    (HashMap::new(), Vec::new(), HashMap::new())
}

#[derive(Clone)]
pub struct ShortcutEntry {
    pub id: SharedString,
    pub title: SharedString,
    pub menu: String,
    pub submenu: String,
    pub shown: String,
    pub also: Vec<String>,
    pub changed: bool,
    pub conflicts: Vec<(SharedString, SharedString)>,
    pub mouse: Option<String>,
}

pub(crate) struct ResolvedShortcut {
    entry: ShortcutEntry,
    bindings: Vec<ardia_state::shortcuts::Shortcut>,
    named_lower: String,
    keywords_lower: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutHit {
    Named,
    Keyword,
}

pub fn shortcut_hit(words: &[&str], named: &str, keywords: &str) -> Option<ShortcutHit> {
    if words.iter().all(|word| named.contains(word)) {
        return Some(ShortcutHit::Named);
    }
    (!keywords.is_empty()
        && words
            .iter()
            .all(|word| named.contains(word) || keywords.contains(word)))
    .then_some(ShortcutHit::Keyword)
}

pub(crate) enum ShortcutPiece {
    Menu(String),
    Entry {
        index: usize,
        first: bool,
        last: bool,
    },
}

pub(crate) struct ShortcutSections {
    indices: Vec<usize>,
    pieces: Vec<ShortcutPiece>,
    items: Vec<VirtualItem>,
    revision: u64,
    found_by_keyword: bool,
}

const SHORTCUT_MENU_ESTIMATE: f32 = 42.0;
const SHORTCUT_ROW_ESTIMATE: f32 =
    row_metrics::COMFORTABLE_HEIGHT + crate::primitives::tokens::THICK_HAIRLINE;

pub fn shortcuts_found_by_keyword(view: &SettingsWindowView) -> bool {
    shortcut_state(view).1.found_by_keyword
}

pub fn shortcut_entries(view: &SettingsWindowView) -> Vec<ShortcutEntry> {
    let (resolved, shown) = shortcut_state(view);
    shown
        .indices
        .iter()
        .map(|&index| resolved[index].entry.clone())
        .collect()
}

fn shortcut_state(view: &SettingsWindowView) -> (Rc<Vec<ResolvedShortcut>>, Rc<ShortcutSections>) {
    let resolved = resolved_shortcuts(view);
    let shown = view.sub.memo.shortcuts_shown.get(
        (
            Same(resolved.clone()),
            view.shortcut_query.clone(),
            view.shortcut_filter,
            view.shift_layer.clone(),
        ),
        |(resolved, query, filter, layer)| shortcut_sections(&resolved.0, query, *filter, layer),
    );
    (resolved, shown)
}

fn shortcut_sections(
    resolved: &[ResolvedShortcut],
    query: &str,
    filter: ShortcutFilter,
    layer: &ardia_state::shortcuts::ShiftLayer,
) -> ShortcutSections {
    let platform = Platform::current();
    let filter_query = query.trim().to_lowercase();
    let words: Vec<&str> = filter_query.split_whitespace().collect();
    let combo = ardia_state::shortcuts::Shortcut::parse_search(query, platform);
    let combo_keys = combo.map(|combo| (combo, combo.format(platform)));
    let mut found_by_keyword = false;
    let indices: Vec<usize> = resolved
        .iter()
        .enumerate()
        .filter(|(_, found)| match filter {
            ShortcutFilter::All => true,
            ShortcutFilter::Customized => found.entry.changed,
            ShortcutFilter::Conflicts => !found.entry.conflicts.is_empty(),
        })
        .filter(|(_, found)| match &combo_keys {
            Some((combo, keys)) => {
                found.entry.shown == *keys
                    || found.entry.also.contains(keys)
                    || found
                        .bindings
                        .iter()
                        .any(|bound| layer.same_press(*bound, *combo))
            }
            None if words.is_empty() => true,
            None => match shortcut_hit(&words, &found.named_lower, &found.keywords_lower) {
                Some(ShortcutHit::Keyword) => {
                    found_by_keyword = true;
                    true
                }
                Some(ShortcutHit::Named) => true,
                None => false,
            },
        })
        .map(|(index, _)| index)
        .collect();
    let mut menus: Vec<&str> = Vec::new();
    for &index in &indices {
        let menu = resolved[index].entry.menu.as_str();
        if !menus.contains(&menu) {
            menus.push(menu);
        }
    }
    let order = menu_order();
    menus.sort_by_key(|menu| {
        order
            .iter()
            .position(|title| title == menu)
            .unwrap_or(usize::MAX)
    });
    let mut pieces = Vec::new();
    let mut items = Vec::new();
    for menu in menus {
        pieces.push(ShortcutPiece::Menu(menu.to_owned()));
        items.push(VirtualItem::header(
            format!("shortcut-menu:{menu}"),
            SHORTCUT_MENU_ESTIMATE,
        ));
        let members: Vec<usize> = indices
            .iter()
            .copied()
            .filter(|&index| resolved[index].entry.menu == menu)
            .collect();
        for (at, &index) in members.iter().enumerate() {
            pieces.push(ShortcutPiece::Entry {
                index,
                first: at == 0,
                last: at + 1 == members.len(),
            });
            items.push(VirtualItem::new(
                format!("shortcut-row:{}", resolved[index].entry.id),
                SHORTCUT_ROW_ESTIMATE,
            ));
        }
    }
    ShortcutSections {
        indices,
        pieces,
        items,
        revision: crate::primitives::virtual_list::next_revision(),
        found_by_keyword,
    }
}

type ListedShortcut = (
    (usize, usize),
    SharedString,
    SharedString,
    Option<ardia_state::shortcuts::Shortcut>,
    Option<String>,
);

fn other_keys(
    map: &ardia_state::shortcuts::ShortcutMap,
    id: &str,
    shown: Option<&str>,
    platform: Platform,
) -> Vec<String> {
    let mut also: Vec<String> = Vec::new();
    for keys in map.bindings(id).iter().skip(1).map(|s| s.format(platform)) {
        if Some(keys.as_str()) != shown && !also.contains(&keys) {
            also.push(keys);
        }
    }
    also
}

fn resolve_shortcuts(view: &SettingsWindowView) -> Vec<ResolvedShortcut> {
    let platform = Platform::current();
    let sources = ardia_state::shortcuts::default_sources(platform, &view.state.profile_order);
    let overrides = &view.state.settings.shortcuts;
    let map = crate::keybindings::resolve_bindings_on(&sources, overrides, &view.shift_layer);
    let paths = menu_paths();
    let mouse: HashMap<_, _> = view
        .state
        .settings
        .mouse_shortcuts
        .iter()
        .filter_map(|(id, stored)| {
            crate::keybindings::mouse_chord(stored).map(|chord| (id.as_str(), chord))
        })
        .collect();
    let mut listed: Vec<ListedShortcut> = command_rows()
        .filter(|(_, id, _)| {
            paths.contains_key(menu_anchor(id)) || (paths.is_empty() && !id.starts_with("std:"))
        })
        .chain(expanded_rows(&view.state))
        .map(|(position, id, title)| {
            let primary = map.primary(&id).copied();
            let shown = primary.map(|s| s.format(platform));
            (position, id, title, primary, shown)
        })
        .collect();
    listed.sort_by_key(|(position, ..)| *position);
    listed
        .iter()
        .map(|(_, id, title, primary, shown)| {
            let path = paths
                .get(menu_path_id(menu_anchor(id)))
                .cloned()
                .unwrap_or_else(|| fallback_path(id));
            let chord = mouse.get(id.as_ref());
            let conflicts = listed
                .iter()
                .filter(|(_, other, _, keys, _)| {
                    other != id
                        && (keys
                            .zip(*primary)
                            .is_some_and(|(theirs, ours)| map.layer().same_press(theirs, ours))
                            || chord.is_some_and(|ours| mouse.get(other.as_ref()) == Some(ours)))
                })
                .map(|(_, other, title, _, _)| (other.clone(), title.clone()))
                .collect();
            ShortcutEntry {
                id: id.clone(),
                title: title.clone(),
                menu: path
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "Commands".to_owned()),
                submenu: path.iter().skip(1).cloned().collect::<Vec<_>>().join(" › "),
                shown: shown.clone().unwrap_or_default(),
                also: other_keys(&map, id, shown.as_deref(), platform),
                changed: overrides.contains_key(id.as_ref())
                    || view
                        .state
                        .settings
                        .mouse_shortcuts
                        .contains_key(id.as_ref()),
                conflicts,
                mouse: view
                    .state
                    .settings
                    .mouse_shortcuts
                    .get(id.as_ref())
                    .and_then(|stored| mouse_title(stored, platform)),
            }
        })
        .map(|entry| ResolvedShortcut {
            bindings: map.bindings(&entry.id).to_vec(),
            named_lower: [
                entry.title.as_ref(),
                entry.menu.as_str(),
                entry.submenu.as_str(),
                entry.shown.as_str(),
                entry.also.join("\n").as_str(),
                entry.mouse.as_deref().unwrap_or_default(),
            ]
            .join("\n")
            .to_lowercase(),
            keywords_lower: if menu_path_id(&entry.id) == entry.id.as_ref() {
                ardia_state::omnibox::bar_keywords::command_bar_keywords(&entry.id)
                    .join("\n")
                    .to_lowercase()
            } else {
                PROFILE_ROW_KEYWORDS.to_owned()
            },
            entry,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShortcutFilter {
    #[default]
    All,
    Customized,
    Conflicts,
}

impl ShortcutFilter {
    pub const ALL: [(ShortcutFilter, &'static str); 3] = [
        (ShortcutFilter::All, "All"),
        (ShortcutFilter::Customized, "Customized"),
        (ShortcutFilter::Conflicts, "Conflicts"),
    ];

    pub fn key(self) -> &'static str {
        match self {
            ShortcutFilter::All => "all",
            ShortcutFilter::Customized => "customized",
            ShortcutFilter::Conflicts => "conflicts",
        }
    }
}

mod shortcut_fields;
use shortcut_fields::*;

fn resolved_shortcuts(view: &SettingsWindowView) -> Rc<Vec<ResolvedShortcut>> {
    view.sub.memo.shortcuts.get(
        Memos::shortcut_inputs(&view.state, &view.shift_layer),
        |_| resolve_shortcuts(view),
    )
}

fn hide_tabs_entry(view: &SettingsWindowView) -> Option<&ShortcutEntry> {
    view.sub
        .memo
        .frame
        .hide_tabs
        .get_or_init(|| {
            resolved_shortcuts(view)
                .iter()
                .find(|shortcut| shortcut.entry.id.as_ref() == Command::ToggleSidebar.id())
                .map(|shortcut| shortcut.entry.clone())
        })
        .as_ref()
}

pub(crate) fn auto_hide_conflicts(view: &SettingsWindowView) -> Option<String> {
    let entry = hide_tabs_entry(view)?;
    (!entry.conflicts.is_empty()).then(|| {
        format!(
            "{} {}",
            if entry.conflicts.len() == 1 {
                "This shortcut conflicts with another shortcut:"
            } else {
                "This shortcut conflicts with other shortcuts:"
            },
            conflict_names(&entry.conflicts)
        )
    })
}

fn auto_hide_tabs_control(view: &SettingsWindowView, key: &'static str) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(space::L))
        .children(
            hide_tabs_entry(view)
                .map(|entry| shortcut_key_fields(view, entry, "tabs-shortcut"))
                .unwrap_or_default(),
        )
        .child(setting_toggle(view, key))
        .into_any_element()
}

fn clear_button(
    view: &SettingsWindowView,
    id: SharedString,
    label: &'static str,
    msg: Msg,
) -> gpui::Div {
    let selector = id.clone();
    div()
        .debug_selector(move || selector.to_string())
        .absolute()
        .right_0()
        .top_0()
        .child(
            CloseButton::new(id, &view.look.p)
                .tooltip(label)
                .on_click(view.emit.click(msg)),
        )
}

pub(super) fn shortcut_override_count(settings: &Settings) -> usize {
    settings.shortcuts.len() + settings.mouse_shortcuts.len()
}

fn shortcut_divider(divider: gpui::Hsla, high_contrast: bool) -> gpui::Hsla {
    if high_contrast {
        divider
    } else {
        divider.opacity(ardia_theme::tokens::opacity::MUTED)
    }
}

fn shortcut_list(view: &SettingsWindowView, row: &'static Row) -> AnyElement {
    let p = view.look.p;
    let group = Palette {
        divider: shortcut_divider(p.divider, view.look.high_contrast),
        ..p
    };
    let (resolved, shown) = shortcut_state(view);
    let customized = shortcut_override_count(&view.state.settings);
    let filter_label = ShortcutFilter::ALL
        .iter()
        .find(|(filter, _)| *filter == view.shortcut_filter)
        .map(|(_, label)| *label)
        .unwrap_or("All");
    let filters = ShortcutFilter::ALL
        .iter()
        .map(|(filter, label)| PopupItem {
            value: Some(SharedString::new_static(filter.key())),
            label: SharedString::new_static(label),
            checked: *filter == view.shortcut_filter,
            verbatim: false,
            msgs: vec![Msg::Command(SharedString::from(format!(
                "settings:shortcutFilter:{}",
                filter.key()
            )))],
        })
        .collect();
    let toolbar =
        div()
            .flex()
            .items_center()
            .gap(px(space::M))
            .child(
                if view.key_searching {
                    crate::primitives::controls::search_box(
                        &p,
                        None,
                        div()
                            .text_size(px(crate::primitives::tokens::type_size::body()))
                            .text_color(p.placeholder)
                            .child(crate::i18n::t("Type Shortcut")),
                    )
                } else {
                    crate::primitives::controls::search_field_box(&view.shortcut_search, &p)
                }
                .debug_selector(|| "shortcuts-search".into())
                .flex_1(),
            )
            .child(
                div()
                    .debug_selector(|| "shortcuts-key-search".into())
                    .child(
                        IconButton::new("shortcuts-key-search", Icon::Keyboard, &p)
                            .size(ardia_theme::tokens::icon_button::M)
                            .toggled(view.key_searching.then_some(p.toolbar_pressed))
                            .tooltip("Search by Keys", &p)
                            .on_click(view.emit.click(Msg::Command(SharedString::new_static(
                                "settings:keySearch",
                            )))),
                    ),
            )
            .child(popup(
                view,
                "shortcutFilter",
                filter_label,
                122.,
                false,
                filters,
            ))
            .child(
                div().debug_selector(|| "shortcuts-reset-all".into()).child(
                    PushButton::new("shortcuts-reset-all", "Reset all…", &p)
                        .disabled(customized == 0)
                        .on_click(view.emit.click(Msg::Command(SharedString::new_static(
                            "settings:resetShortcuts",
                        )))),
                ),
            );
    let fit = RevealFit::Around {
        corner: radius::card(),
    };
    div()
        .debug_selector(|| "setting:shortcuts.menuCommands".into())
        .child(reveal_highlight(toolbar, fit, view.flash_glow(row.id), &p))
        .when(shown.indices.is_empty(), |this| {
            this.child(div().mt(px(space::HUGE)).flex().child(
                crate::primitives::list::empty_state(
                    Icon::Search,
                    crate::i18n::t("No matching commands"),
                    None,
                    &p,
                ),
            ))
        })
        .child(
            virtual_list("settings:shortcuts", &view.scroll)
                .notify_owner()
                .items_with(shown.revision, shown.items.len(), |ix| {
                    shown.items[ix].clone()
                })
                .render(|ix, _| match &shown.pieces[ix] {
                    ShortcutPiece::Menu(menu) => wrapped(section_header(&p, menu.clone(), None)),
                    ShortcutPiece::Entry { index, first, last } => group_piece(
                        &group,
                        *first,
                        *last,
                        shortcut_row(view, &resolved[*index].entry),
                    ),
                }),
        )
        .into_any_element()
}

fn plugin_list(view: &SettingsWindowView, row: &'static Row) -> AnyElement {
    let p = view.look.p;
    let rows = crate::settings::extras::plugin_list_rows(view);
    let list = div()
        .child(
            crate::primitives::list::group_header(&p, row.section, None).child(
                PushButton::new(
                    "plugins-show-folder",
                    crate::platform_copy::SHOW_IN_FILE_MANAGER,
                    &p,
                )
                .disabled(view.host.plugin_folder().is_none())
                .on_click(view.emit.click(Msg::Command(SharedString::new_static(
                    "settings:showPluginsFolder",
                )))),
            ),
        )
        .child(group(&p, rows))
        .children(crate::settings::extras::inspector_link(view));
    revealed_block(view, row, list)
}

pub(crate) const OPEN_URL_COMMAND: &str = "settings:openUrl:";

pub(crate) fn open_page_owned(_view: &SettingsWindowView, url: String) -> Msg {
    Msg::Command(SharedString::from(format!("{OPEN_URL_COMMAND}{url}")))
}

pub(crate) fn open_page_in_profile(profile: &ProfileId, url: String) -> Msg {
    Msg::OpenSettingsUrl {
        url,
        profile: Some(profile.clone()),
    }
}

pub const APP_ICON_SIZE: f32 = 56.0;
pub const APP_ICON_CARD: f32 = 70.0;
pub const APP_ICON_COLUMN: f32 = 72.0;

fn app_icon_picker(view: &SettingsWindowView, row: &'static Row) -> AnyElement {
    let p = view.look.p;
    let current = view.host.current_app_icon();
    let card = |choice: &crate::host::AppIconChoice| {
        let selected = current.as_deref() == Some(choice.id.as_str());
        let label = SharedString::from(if choice.flat {
            format!("{}, painted", choice.name)
        } else {
            choice.name.clone()
        });
        let id = choice.id.clone();
        let group_name = SharedString::from(format!("app-icon:{id}"));
        crate::primitives::controls::PushButton::choice(group_name.clone(), label.clone(), selected)
            .group(group_name.clone())
            .debug_selector({
                let id = id.clone();
                move || format!("app-icon:{id}")
            })
            .w(px(APP_ICON_COLUMN))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(space::M))
            .tooltip(crate::primitives::controls::tooltip(label, &p))
            .on_click(view.emit.click(Msg::Command(SharedString::from(format!(
                "settings:appIcon:{id}"
            )))))
            .child(
                div()
                    .id("picture")
                    .size(px(APP_ICON_CARD))
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(
                        choice
                            .preview
                            .clone()
                            .map(|image| gpui::img(image).size(px(APP_ICON_SIZE))),
                    )
                    .map(|face| PushButton::picture_frame(face, group_name, selected, &p)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::XS))
                    .when(selected, |this| {
                        this.child(icon(Icon::CheckCircleFill, 12., p.form_accent))
                    })
                    .child(
                        div()
                            .text_size(px(crate::primitives::tokens::type_size::small()))
                            .text_color(if selected { p.text } else { p.text_secondary })
                            .truncate()
                            .child(choice.name.clone()),
                    ),
            )
    };
    let choices = view.app_icons();
    let both = choices.iter().any(|c| c.flat) && choices.iter().any(|c| !c.flat);
    let grid = div().flex().flex_col().gap(px(space::ML)).children(
        [
            (false, "glass", "Liquid Glass"),
            (true, "painted", "Painted"),
        ]
        .into_iter()
        .filter(|(flat, ..)| choices.iter().any(|c| c.flat == *flat))
        .map(|(flat, key, title)| {
            div()
                .debug_selector(move || format!("app-icon-style:{key}"))
                .children(both.then(|| {
                    crate::primitives::controls::section_label(title, &p)
                        .inset(0.)
                        .spacing(0., space::S)
                }))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x(px(space::S))
                        .gap_y(px(space::ML))
                        .children(choices.iter().filter(|c| c.flat == flat).map(&card)),
                )
        }),
    );
    let picker = div()
        .flex()
        .flex_col()
        .gap(px(space::ML))
        .child(grid)
        .children(view.host.app_icon_note().map(|note| {
            div()
                .id("app-icon-note")
                .a11y(crate::primitives::a11y::Role::Label, note)
                .debug_selector(|| "app-icon-note".to_owned())
                .text_size(px(crate::primitives::tokens::type_size::small()))
                .text_color(p.text_secondary)
                .child(note)
        }))
        .into_any_element();
    form_field(view, row, picker)
}

fn open_page(view: &SettingsWindowView, url: &'static str) -> Msg {
    open_page_owned(view, url.to_owned())
}

fn act(view: &SettingsWindowView, act: Act) -> Msg {
    match act {
        Act::Url(url) => open_page(view, url),
        Act::ProfileUrl(url) => match selected_profile(view) {
            Some(profile) => open_page_in_profile(&profile, url.to_owned()),
            None => open_page(view, url),
        },
        Act::Utility(kind) => Msg::Utility(kind),
        Act::Command(command) => Msg::Command(SharedString::new_static(command)),
        Act::DeleteProfile => Msg::Command(SharedString::new_static("settings:deleteProfile")),
    }
}

fn custom_control(view: &SettingsWindowView, row: &'static Row, which: Custom) -> AnyElement {
    let settings = &view.state.settings;
    let id = row.id;
    match which {
        Custom::DownloadsFolder | Custom::ProfileDownloadsFolder => {
            let (profile, target) = if which == Custom::DownloadsFolder {
                (default_profile(view), "all")
            } else {
                (
                    selected_profile(view).unwrap_or_else(|| default_profile(view)),
                    "profile",
                )
            };
            let locked = view
                .host
                .download_settings(&profile)
                .is_none_or(|current| current.managed);
            PushButton::new(
                SharedString::from(format!("button:{id}")),
                "Change…",
                &view.look.p,
            )
            .disabled(locked)
            .on_click(view.emit.click(Msg::Command(SharedString::from(format!(
                "settings:pickDownloads:{target}"
            )))))
            .into_any_element()
        }
        Custom::SeparateDownloads => div()
            .flex()
            .items_center()
            .gap(px(space::M))
            .when(settings.separate_download_folders, |this| {
                this.child(
                    PushButton::new("profile-folders", "Profiles…", &view.look.p).on_click(
                        view.emit.click(Msg::Command(SharedString::new_static(
                            "settings:reveal:profiles.profileDownloadsFolder",
                        ))),
                    ),
                )
            })
            .child(toggle(
                view,
                "separateDownloadFolders",
                settings.separate_download_folders,
                |on| {
                    Msg::Command(SharedString::from(format!(
                        "settings:separateDownloads:{on}"
                    )))
                },
            ))
            .into_any_element(),
        Custom::AskWhereToSave => {
            let current = view.host.download_settings(&default_profile(view));
            let on = current
                .as_ref()
                .is_some_and(|current| current.ask_where_to_save);
            let locked = current.is_none_or(|current| current.managed);
            toggle_in(view, "askWhereToSave", on, locked, None, |on| {
                Msg::Command(SharedString::from(format!("settings:askWhereToSave:{on}")))
            })
        }
        Custom::KeptSites => PushButton::new("kept-sites-add", "Add Site…", &view.look.p)
            .icon(Icon::Plus)
            .on_click(view.emit.click(Msg::Command(SharedString::new_static(
                "settings:keptSiteSheet",
            ))))
            .into_any_element(),
        Custom::ShareDiagnostics => {
            let on = view.host.sharing();
            toggle(view, "shareDiagnostics", on, |on| {
                Msg::Command(SharedString::from(format!("settings:sharing:{on}")))
            })
        }
        Custom::Version => div().into_any_element(),
        Custom::OfficialPlugins => div().into_any_element(),
        Custom::PasswordManager => {
            let profile = selected_profile(view).unwrap_or_else(|| default_profile(view));
            crate::settings::extras::password_manager_popup(view, &profile)
        }
        Custom::AutoUpdate => crate::settings::updates::auto_update(view),
        Custom::UpdateChannel => crate::settings::updates::channel_picker(view),
        Custom::ProfileFlag(flag) => {
            let profile = selected_profile(view).unwrap_or_else(|| default_profile(view));
            let flags = view.host.profile_flags(&profile).unwrap_or_default();
            let on = match flag {
                crate::host::ProfileFlagKind::PasswordsOffered => flags.passwords_offered,
                crate::host::ProfileFlagKind::AddressesAutofilled => flags.addresses_autofilled,
                crate::host::ProfileFlagKind::CardsAutofilled => flags.cards_autofilled,
                crate::host::ProfileFlagKind::PreloadPages => flags.preload_pages,
            };
            if flag == crate::host::ProfileFlagKind::PasswordsOffered
                && crate::settings::extras::handed_over(view, &profile).is_some()
            {
                return div()
                    .debug_selector(|| "toggle:passwordsOffered".into())
                    .child(
                        Toggle::new("toggle:passwordsOffered", false, &view.look.p)
                            .label(toggle_label("passwordsOffered"))
                            .disabled(true),
                    )
                    .into_any_element();
            }
            let command = format!("settings:profileFlag:{}", flag_key(flag));
            toggle(view, flag_key(flag), on, move |on| {
                Msg::Command(SharedString::from(format!("{command}:{on}")))
            })
        }
        Custom::NewTabUrl => {
            let invalid = invalid_tab_address(&view.new_tab_typed);
            crate::primitives::controls::text_field(&view.new_tab_url, &view.look.p, invalid)
                .debug_selector(|| "new-tab-url".into())
                .w(px(220.))
                .into_any_element()
        }
        Custom::ProfileIcon => crate::settings::profiles::icon_control(view),
        Custom::ProfileSync => crate::settings::profiles::sync_toggle(view),
        Custom::ProfileName => {
            crate::primitives::controls::text_field(&view.profile_name, &view.look.p, false)
                .debug_selector(|| "profile-name".into())
                .w(px(220.))
                .into_any_element()
        }
        Custom::OpenAtLogin => {
            let on = view.login.is_some_and(|login| login.on);
            toggle(view, "openAtLogin", on, |on| {
                Msg::Command(SharedString::from(format!("settings:openAtLogin:{on}")))
            })
        }
        Custom::RestoreSession => static_choice_popup(
            view,
            row,
            rows::on_launch_value(settings.on_launch()),
            rows::WINDOWS_AND_TABS,
            190.,
            false,
            |value| {
                let launch = rows::on_launch_from(value);
                vec![patch(
                    SettingsPatch::new()
                        .set("restoreSession", launch != OnLaunch::StartFresh)
                        .set("restoreTabsUnloaded", launch == OnLaunch::KeepTabsUnloaded),
                )]
            },
        ),
        Custom::EngineMode => crate::settings::engines::engine_mode_control(view),
        Custom::PageEngine => crate::settings::engines::page_engine_control(view),
        Custom::WebsiteEngines => crate::settings::engines::website_engines_control(view),
        Custom::SearchEngine => {
            let engines = view.state.search_engines();
            let current = view.state.default_search_engine().id;
            let options = engines
                .iter()
                .map(|e| (e.id.clone(), e.name.clone()))
                .collect();
            let locked = crate::settings::subpages::controlling_extension(view).is_some();
            raw_choice_popup(view, row, &current, options, 160., locked, |value| {
                vec![set("searchEngine", value.to_owned())]
            })
        }
        Custom::DefaultProfile => profile_popup(
            view,
            row.id,
            row.title,
            &settings.default_profile_id,
            160.,
            |value| set("defaultProfileId", value.to_owned()),
        ),
        Custom::Badges => {
            let on = settings.show_unread_counts || settings.show_top_app_badges;
            toggle(view, "badges", on, |on| {
                patch(
                    SettingsPatch::new()
                        .set("showUnreadCounts", on)
                        .set("showTopAppBadges", on),
                )
            })
        }
        Custom::SleepingTabs => static_choice_popup(
            view,
            row,
            sleeping_look(settings),
            rows::SLEEPING_LOOKS,
            150.,
            false,
            |value| {
                let fade = value == "fade";
                let strike = value == "strike";
                vec![patch(
                    SettingsPatch::new()
                        .set("fadeUnloadedTabs", fade)
                        .set("strikeSleepingTabs", strike),
                )]
            },
        ),
        Custom::NewTabOpens => {
            let minimal = settings.minimalism_mode;
            let current = if minimal {
                "commandBar".to_owned()
            } else {
                text_value(settings, "newTabOpens")
            };
            static_choice_popup(
                view,
                row,
                &current,
                rows::NEW_TAB_OPENS,
                160.,
                minimal,
                |value| vec![set("newTabOpens", value.to_owned())],
            )
        }
        Custom::NewTabPosition => {
            let options = if top_tabs(&view.state) {
                rows::NEW_TABS_ACROSS
            } else {
                rows::NEW_TABS_DOWN
            };
            let current = if ardia_state::strip_mode::new_tabs_beside_by_genius(
                &view.state,
                top_tabs(&view.state),
            ) {
                "nextToCurrent".to_owned()
            } else {
                text_value(settings, "newTabPosition")
            };
            static_choice_popup(view, row, &current, options, 190., false, |value| {
                let next = SettingsPatch::new().set("newTabPosition", value.to_owned());
                vec![patch(if value == "nextToCurrent" {
                    next
                } else {
                    next.set("newTabButtonPosition", value.to_owned())
                })]
            })
        }
        Custom::LinksInLittleArdia if view.state.air_traffic.fallback.is_some() => {
            PushButton::new("link-routing", "Link routing…", &view.look.p)
                .on_click(view.emit.click(Msg::Command(SharedString::new_static(
                    "settings:reveal:automations.linkFallback",
                ))))
                .into_any_element()
        }
        Custom::LinksInLittleArdia => setting_toggle(view, "openLinksInLittleArdia"),
        Custom::PeekOtherSites => {
            let current = if settings.peek_links_to_other_sites {
                "peek"
            } else {
                "same"
            };
            static_choice_popup(
                view,
                row,
                current,
                rows::OTHER_SITE_LINKS,
                120.,
                false,
                |value| vec![set("peekLinksToOtherSites", value == "peek")],
            )
        }
        Custom::CleanUp => {
            let current = clean_up_value(settings);
            choice_popup(
                view,
                row,
                &current,
                clean_up_choices(settings),
                130.,
                false,
                |value| {
                    vec![match (value, value.parse::<f64>()) {
                        (CUSTOM_CLEAN_UP, _) => {
                            Msg::Command(SharedString::new_static("settings:cleanUpCustom"))
                        }
                        (_, Ok(minutes)) => set("cleanUpInactiveTabsAfterMinutes", minutes),
                        (_, Err(_)) => set("cleanUpInactiveTabsAfterMinutes", Value::Null),
                    }]
                },
            )
        }
        Custom::CaptionPreview => {
            PushButton::new("reset-pip-captions", "Reset to Defaults", &view.look.p)
                .on_click(view.emit.click(patch(SettingsPatch::reset_pip_captions())))
                .into_any_element()
        }
        Custom::CaptionSize | Custom::CaptionOpacity => {
            let (key, value, min, range) = if which == Custom::CaptionSize {
                ("pipCaptionSize", settings.pip_caption_size, 75., 65.)
            } else {
                ("pipCaptionOpacity", settings.pip_caption_opacity, 0., 100.)
            };
            amount_slider(
                view,
                row,
                key,
                (f32::from(value) - min) / range,
                format!("{value}%"),
                None,
                move |fraction| set(key, (min + fraction * range).round() as u8),
            )
        }
        Custom::CaptionLines => {
            let emit = view.emit.clone();
            Segmented::new(
                "choice:pipCaptionLines",
                usize::from(settings.pip_caption_lines - 1),
                &view.look.p,
            )
            .label(row.title)
            .option("1", None)
            .option("2", None)
            .option("3", None)
            .on_select(move |index, window, cx| {
                emit.send(set("pipCaptionLines", index + 1), window, cx);
            })
            .into_any_element()
        }
        Custom::GlassTint => glass_tint(view, row),
        Custom::HighContrast => {
            let on = settings.high_contrast_text(crate::look::system_increase_contrast());
            toggle(view, "sidebarTextContrast", on, |on| {
                set("sidebarTextContrast", if on { "high" } else { "standard" })
            })
        }
        Custom::CommandBarOnClick => {
            let on = text_value(settings, "commandBarPlacement") == "centredOnClick";
            toggle(view, "commandBarOnClick", on, |on| {
                set(
                    "commandBarPlacement",
                    if on { "centredOnClick" } else { "centred" },
                )
            })
        }
        Custom::BookmarksBar => {
            let current = if settings.show_bookmarks {
                text_value(settings, "bookmarksBar")
            } else {
                "hidden".to_owned()
            };
            static_choice_popup(
                view,
                row,
                &current,
                rows::BOOKMARKS_BAR,
                190.,
                false,
                |value| {
                    vec![if value == "hidden" {
                        set("showBookmarks", false)
                    } else {
                        patch(
                            SettingsPatch::new()
                                .set("showBookmarks", true)
                                .set("bookmarksBar", value.to_owned()),
                        )
                    }]
                },
            )
        }
        Custom::PageFrame => page_frame(view, row),
        Custom::FullScreenFrame => static_choice_popup(
            view,
            row,
            full_screen_frame(settings),
            rows::FULL_SCREEN_FRAME,
            220.,
            false,
            |value| vec![patch(full_screen_patch(value))],
        ),
        Custom::TabCorners => tab_corners(view, row),
        Custom::CtrlTab => {
            let (label, command) = if ctrl_tab_is_custom(view) {
                let platform = Platform::current();
                let query = custom_switcher_query(&view.state.shortcut_map(platform), platform);
                (
                    "Show shortcut",
                    SharedString::from(format!("{}{query}", super::KEYS_COMMAND)),
                )
            } else {
                (
                    "Switching tabs…",
                    SharedString::new_static("settings:reveal:tabs.ctrlTab"),
                )
            };
            PushButton::new("ctrl-tab-choose", label, &view.look.p)
                .on_click(view.emit.click(Msg::Command(command)))
                .into_any_element()
        }
        Custom::MemorySaver => {
            let level = memory_saver_level(settings);
            let mut options: Vec<(String, String)> = rows::MEMORY_SAVER
                .iter()
                .map(|(value, title, _)| ((*value).to_owned(), (*title).to_owned()))
                .collect();
            if level == "custom" {
                options.push(("custom".to_owned(), "Custom".to_owned()));
            }
            choice_popup(view, row, level, options, 190., false, |value| {
                memory_saver_patch(value).map(patch).into_iter().collect()
            })
        }
        Custom::BatterySaver => {
            let current = text_value(settings, "batterySaverWhen");
            let options = rows::BATTERY_SAVER
                .iter()
                .map(|(value, title, _)| ((*value).to_owned(), (*title).to_owned()))
                .collect();
            choice_popup(view, row, &current, options, 190., false, |value| {
                vec![set("batterySaverWhen", value.to_owned())]
            })
        }
        Custom::InterfaceSize => interface_size(view),
        Custom::SidebarTextSize => sidebar_text_size(view, row),
        Custom::DefaultPageZoom => {
            let current = settings.page_zoom_percent().to_string();
            let options = DEFAULT_PAGE_ZOOM_STOPS
                .iter()
                .map(|(percent, _)| (percent.to_string(), format!("{percent}%")))
                .collect();
            choice_popup(view, row, &current, options, 90., false, |value| {
                value
                    .parse::<u16>()
                    .map(|percent| set("defaultPageZoom", f64::from(percent) / 100.0))
                    .into_iter()
                    .collect()
            })
        }
        Custom::SyncSection
        | Custom::SyncSectionPart
        | Custom::ProfileBar
        | Custom::ProfileColour
        | Custom::Containers
        | Custom::TabIndicator
        | Custom::TabLayout
        | Custom::Buttons
        | Custom::AfterClosing
        | Custom::TabStripMode
        | Custom::CommandBarPlacement
        | Custom::ShortcutList
        | Custom::PluginList
        | Custom::AppIcon
        | Custom::SearchControlled
        | Custom::InstalledExtensions => div().into_any_element(),
        Custom::ExportBookmarks => crate::settings::subpages::export_bookmarks_control(view),
        Custom::BlockCategory => {
            crate::settings::general_subpages::content_blocking_control(view, id)
        }
    }
}

fn buttons_checklist(view: &SettingsWindowView) -> AnyElement {
    let settings = &view.state.settings;
    let p = view.look.p;
    let sidebar_button = settings.show_sidebar_button;
    let clear_button = settings.show_clear_button;
    let top = top_tabs(&view.state);
    let emit = view.emit.clone();
    let clear_emit = view.emit.clone();
    div()
        .flex()
        .items_center()
        .gap(px(space::L))
        .child(
            div()
                .debug_selector(|| "check:showSidebarButton".into())
                .child(
                    Checkbox::new("check:showSidebarButton", sidebar_button, "Hide Tabs", &p)
                        .on_toggle(move |on, window, cx| {
                            emit.send(set("showSidebarButton", on), window, cx)
                        }),
                ),
        )
        .when(!top, |this| {
            this.child(
                div()
                    .debug_selector(|| "check:showClearButton".into())
                    .child(
                        Checkbox::new("check:showClearButton", clear_button, "Clear", &p)
                            .on_toggle(move |on, window, cx| {
                                clear_emit.send(set("showClearButton", on), window, cx)
                            }),
                    ),
            )
        })
        .into_any_element()
}

pub fn kept_site_rows(view: &SettingsWindowView) -> Vec<AnyElement> {
    let p = view.look.p;
    let mut sites = view.state.settings.keep_active_sites.clone();
    sites.sort();
    sites
        .into_iter()
        .map(|site| {
            let label = site.clone();
            crate::primitives::list::Row::new(SharedString::from(format!("kept-site:{site}")), &p)
                .icon(icon(Icon::Globe, 14., p.icon))
                .title_element(
                    div()
                        .truncate()
                        .text_size(px(crate::primitives::tokens::type_size::body()))
                        .child(label),
                )
                .child(
                    div()
                        .debug_selector({
                            let site = site.clone();
                            move || format!("kept-site-remove:{site}")
                        })
                        .child(
                            IconButton::new(
                                SharedString::from(format!("kept-site-remove:{site}")),
                                Icon::Trash,
                                &p,
                            )
                            .size(ardia_theme::tokens::icon_button::M)
                            .tooltip("Remove", &p)
                            .label(crate::i18n::tf("Remove {site}", &[("site", &site)]))
                            .on_click(view.emit.click(Msg::Command(SharedString::from(format!(
                                "settings:keptSiteRemove:{site}"
                            ))))),
                        ),
                )
                .into_any_element()
        })
        .collect()
}

pub fn rename_sheet(view: &SettingsWindowView) -> AnyElement {
    use crate::primitives::sheets::{Dialog, dialog_actions, dialog_title};
    use crate::primitives::tokens::SheetSize;
    let p = view.look.p;
    Dialog::sheet("rename-sheet", SheetSize::S, &p)
        .on_dismiss(view.emit.dismiss(Msg::Command(SharedString::new_static(
            "settings:sheetClose",
        ))))
        .child(dialog_title("Rename Profile", None, None, &p))
        .child(
            crate::primitives::controls::text_field(&view.rename_input, &p, false)
                .debug_selector(|| "rename-field".into())
                .mt(px(space::L)),
        )
        .child(dialog_actions(
            None,
            None,
            [
                PushButton::new("rename-cancel", "Cancel", &p)
                    .on_click(view.emit.click(Msg::Command(SharedString::new_static(
                        "settings:sheetClose",
                    ))))
                    .into_any_element(),
                div()
                    .debug_selector(|| "rename-save".into())
                    .child(
                        PushButton::new("rename-save", "Rename", &p)
                            .kind(ButtonKind::Primary)
                            .on_click(view.emit.click(Msg::Command(SharedString::new_static(
                                "settings:renameSave",
                            )))),
                    )
                    .into_any_element(),
            ],
            &p,
        ))
        .into_any_element()
}

pub fn kept_site_sheet(view: &SettingsWindowView, error: Option<&'static str>) -> AnyElement {
    use crate::primitives::sheets::{Dialog, dialog_actions, dialog_title};
    use crate::primitives::tokens::SheetSize;
    let p = view.look.p;
    Dialog::sheet("kept-site-sheet", SheetSize::M, &p)
        .on_dismiss(view.emit.dismiss(Msg::Command(SharedString::new_static(
            "settings:sheetClose",
        ))))
        .child(dialog_title(
            "Add Site",
            Some(SharedString::new_static(
                "These sites stay awake and don’t trigger busy tab warnings.",
            )),
            None,
            &p,
        ))
        .child(crate::primitives::sheets::sheet_label(&p).child(crate::i18n::t("Site")))
        .child(
            crate::primitives::controls::text_field(&view.site_input, &p, error.is_some())
                .debug_selector(|| "kept-site-field".into()),
        )
        .when_some(error, |this, error| {
            this.child(
                crate::primitives::sheets::sheet_note(p.destructive)
                    .debug_selector(|| "kept-site-error".into())
                    .child(error),
            )
        })
        .child(dialog_actions(
            None,
            None,
            [
                PushButton::new("kept-site-cancel", "Cancel", &p)
                    .on_click(view.emit.click(Msg::Command(SharedString::new_static(
                        "settings:sheetClose",
                    ))))
                    .into_any_element(),
                div()
                    .debug_selector(|| "kept-site-add".into())
                    .child(
                        PushButton::new("kept-site-add", "Add", &p)
                            .kind(ButtonKind::Primary)
                            .disabled(view.site_typed.trim().is_empty())
                            .on_click(view.emit.click(Msg::Command(SharedString::new_static(
                                "settings:keptSiteAdd",
                            )))),
                    )
                    .into_any_element(),
            ],
            &p,
        ))
        .into_any_element()
}

fn inline_row(view: &SettingsWindowView, row: &'static Row) -> AnyElement {
    let settings = &view.state.settings;
    let p = &view.look.p;
    match row.control {
        Control::Toggle(key) if row.id == "tabs.autoHideTabs" => row_shell(
            view,
            row,
            Some(auto_hide_tabs_control(view, key)),
            None,
            None,
        ),
        Control::Toggle(key) => row_shell(view, row, Some(setting_toggle(view, key)), None, None),
        Control::Popup(key, options) => row_shell(
            view,
            row,
            Some(setting_popup(view, row, key, options)),
            None,
            None,
        ),
        Control::Segmented(key, options) => {
            let current = text_value(settings, key);
            let selected = options
                .iter()
                .position(|(value, _)| *value == current)
                .unwrap_or(0);
            let emit = view.emit.clone();
            let control = options
                .iter()
                .fold(
                    Segmented::new(SharedString::from(format!("choice:{key}")), selected, p)
                        .label(row.title),
                    |control, (_, label)| control.option(*label, None),
                )
                .on_select(move |index, window, cx| {
                    if let Some((value, _)) = options.get(index) {
                        emit.send(set(key, *value), window, cx);
                    }
                })
                .into_any_element();
            row_shell(view, row, Some(control), None, None)
        }
        Control::Checklist(items) => {
            row_shell(view, row, Some(checklist(view, row, items)), None, None)
        }
        Control::Button(label, action) => {
            let destructive = matches!(action, Act::DeleteProfile);
            let disabled = destructive && view.state.profile_order.len() <= 1;
            let button = div()
                .debug_selector(move || format!("button:{}", row.id))
                .child(
                    PushButton::new(SharedString::from(format!("button:{}", row.id)), label, p)
                        .when(destructive, |button| button.kind(ButtonKind::Destructive))
                        .disabled(disabled)
                        .on_click(view.emit.click(act(view, action))),
                )
                .into_any_element();
            row_shell(view, row, Some(button), None, None)
        }
        Control::Link(action) => row_shell(view, row, None, None, Some(act(view, action))),
        Control::Note => row_shell(view, row, None, None, None),
        Control::Custom(Custom::SearchControlled) => {
            crate::settings::general_subpages::search_controlled_row(view)
        }
        Control::Custom(Custom::InstalledExtensions) => {
            let shell = row_shell(view, row, None, None, None);
            div()
                .child(shell)
                .children(selected_profile(view).map(|profile| {
                    crate::settings::subpages::installed_extensions_list(view, &profile)
                }))
                .into_any_element()
        }
        Control::Custom(Custom::Version) => row_shell(
            view,
            row,
            crate::settings::updates::check_now_control(view),
            Some(version_details(view)),
            None,
        ),
        Control::Custom(Custom::Buttons) => {
            row_shell(view, row, Some(buttons_checklist(view)), None, None)
        }
        Control::Custom(Custom::CaptionPreview) => div()
            .child(row_shell(
                view,
                row,
                Some(custom_control(view, row, Custom::CaptionPreview)),
                None,
                None,
            ))
            .child(caption_preview(settings, &view.look.p))
            .into_any_element(),
        Control::Custom(which) => row_shell(
            view,
            row,
            Some(custom_control(view, row, which)),
            None,
            None,
        ),
        Control::Cards(..) => div().into_any_element(),
    }
}

fn standalone(view: &SettingsWindowView, row: &'static Row) -> AnyElement {
    let settings = &view.state.settings;
    match row.control {
        Control::Cards(key, options) => {
            let current = match settings.get(key) {
                Some(Value::Bool(on)) => on.to_string(),
                Some(Value::String(text)) => text,
                _ => String::new(),
            };
            let is_bool = matches!(settings.get(key), Some(Value::Bool(_)));
            cards(view, row, true, &current, options, move |value| {
                if key == "newTabCommandBar" && value == "expanded" {
                    patch(
                        SettingsPatch::new()
                            .set(key, value.to_owned())
                            .set("commandBarShowPinned", Value::Null),
                    )
                } else if is_bool {
                    set(key, value == "true")
                } else {
                    set(key, value.to_owned())
                }
            })
        }
        Control::Custom(Custom::SyncSection) => div()
            .mt(px(SECTION_TOP))
            .child(sync_section(view))
            .into_any_element(),
        Control::Custom(Custom::ProfileBar) => {
            revealed_block(view, row, div().child(profile_bar(view)))
        }
        Control::Custom(Custom::ProfileColour) => profile_colour(view, row),
        Control::Custom(Custom::Containers) => crate::settings::containers::section(view, row),
        Control::Custom(Custom::TabIndicator) => tab_indicator(view, row),
        Control::Custom(Custom::TabLayout) => tab_layout(view, row),
        Control::Custom(Custom::AfterClosing) => after_closing(view, row),
        Control::Custom(Custom::TabStripMode) => tab_strip_mode(view, row),
        Control::Custom(Custom::CommandBarPlacement) => command_bar_placement(view, row),
        Control::Custom(Custom::ShortcutList) => shortcut_list(view, row),
        Control::Custom(Custom::PluginList) => plugin_list(view, row),
        Control::Custom(Custom::AppIcon) => app_icon_picker(view, row),
        _ => inline_row(view, row),
    }
}

pub fn clean_up_sheet(view: &SettingsWindowView, unit: &'static str, invalid: bool) -> AnyElement {
    use crate::primitives::sheets::{Dialog, dialog_actions, dialog_title};
    use crate::primitives::tokens::SheetSize;
    let p = view.look.p;
    let unit_label = DURATION_UNITS
        .iter()
        .find(|(key, _, _)| *key == unit)
        .map(|(_, label, _)| *label)
        .unwrap_or("Days");
    let units = DURATION_UNITS
        .iter()
        .map(|(key, label, _)| PopupItem {
            value: Some(SharedString::new_static(key)),
            label: SharedString::new_static(label),
            checked: *key == unit,
            verbatim: false,
            msgs: vec![Msg::Command(SharedString::from(format!(
                "settings:cleanUpUnit:{key}"
            )))],
        })
        .collect();
    Dialog::sheet("clean-up-sheet", SheetSize::S, &p)
        .on_dismiss(view.emit.dismiss(Msg::Command(SharedString::new_static(
            "settings:sheetClose",
        ))))
        .child(dialog_title(
            "Custom Clean Up Time",
            Some(SharedString::new_static("Close unused tabs after:")),
            None,
            &p,
        ))
        .child(
            div()
                .mt(px(space::L))
                .flex()
                .items_center()
                .gap(px(space::M))
                .child(
                    crate::primitives::controls::text_field(&view.sheet_amount, &p, invalid)
                        .debug_selector(|| "clean-up-amount".into())
                        .w(px(80.)),
                )
                .child(popup(view, "cleanUpUnit", unit_label, 110., false, units)),
        )
        .when(invalid, |this| {
            this.child(
                crate::primitives::sheets::sheet_note(p.destructive)
                    .debug_selector(|| "clean-up-invalid".into())
                    .child(crate::i18n::t("Enter a number above zero, up to 365 days.")),
            )
        })
        .child(dialog_actions(
            None,
            None,
            [
                div()
                    .debug_selector(|| "clean-up-cancel".into())
                    .child(PushButton::new("clean-up-cancel", "Cancel", &p).on_click(
                        view.emit.click(Msg::Command(SharedString::new_static(
                            "settings:sheetClose",
                        ))),
                    ))
                    .into_any_element(),
                div()
                    .debug_selector(|| "clean-up-save".into())
                    .child(
                        PushButton::new("clean-up-save", "Save", &p)
                            .kind(ButtonKind::Primary)
                            .on_click(view.emit.click(Msg::Command(SharedString::new_static(
                                "settings:cleanUpSave",
                            )))),
                    )
                    .into_any_element(),
            ],
            &p,
        ))
        .into_any_element()
}

pub struct Block {
    pub rows: Vec<&'static str>,
    pub element: AnyElement,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Planned {
    Links(Vec<Preferences>),
    Header(&'static str),
    Group(Vec<&'static Row>, bool),
    Alone(&'static Row, bool),
}

fn draws_own_header(row: &Row) -> bool {
    matches!(
        row.control,
        Control::Custom(
            Custom::SyncSection | Custom::ProfileBar | Custom::ProfileColour | Custom::PluginList
        )
    )
}

pub fn shown_rows(view: &SettingsWindowView, pane: Pane) -> Vec<&'static Row> {
    rows_for(pane)
        .filter(|row| row.shown_in(&view.state.settings, &view.system))
        .collect()
}

pub fn plan(settings: &Settings, system: &rows::System, pane: Pane) -> Vec<Planned> {
    page_plan(settings, system, pane, None)
}

fn page_plan(
    settings: &Settings,
    system: &rows::System,
    pane: Pane,
    page: Option<Preferences>,
) -> Vec<Planned> {
    let mut links = Vec::new();
    let mut out = Vec::new();
    let mut section: Option<&'static str> = None;
    let mut pending: Vec<&'static Row> = Vec::new();
    let mut after_header = false;
    let flush =
        |pending: &mut Vec<&'static Row>, out: &mut Vec<Planned>, after_header: &mut bool| {
            if !pending.is_empty() {
                out.push(Planned::Group(std::mem::take(pending), !*after_header));
                *after_header = false;
            }
        };
    for row in
        rows_for(pane).filter(|row| row.shown_in(settings, system) && !row.inside_sync_section())
    {
        let destination = Preferences::for_row(row);
        if destination != page {
            if page.is_none()
                && let Some(target) = destination
                && !links.contains(&target)
            {
                links.push(target);
            }
            continue;
        }
        let browser = matches!(
            row.id,
            "general.language"
                | "general.openAtLogin"
                | "general.windowsAndTabs"
                | "general.askBefore"
                | "general.engineMode"
        );
        let heading = if browser {
            "Startup and quitting"
        } else {
            row.section
        };
        if section != Some(heading) {
            flush(&mut pending, &mut out, &mut after_header);
            section = Some(heading);
            if !browser
                && row.id != "general.defaultBrowser"
                && !draws_own_header(row)
                && page.is_none_or(|target| target.title() != row.section)
            {
                out.push(Planned::Header(row.section));
                after_header = true;
            }
        }
        if row.standalone() {
            flush(&mut pending, &mut out, &mut after_header);
            out.push(Planned::Alone(row, !after_header && !draws_own_header(row)));
            after_header = false;
        } else {
            pending.push(row);
        }
    }
    flush(&mut pending, &mut out, &mut after_header);
    if !links.is_empty() {
        out.insert(0, Planned::Links(links));
    }
    out
}

fn section_detail(title: &str) -> Option<&'static str> {
    match title {
        "All profiles" => Some(
            "Each profile keeps its own history, logins, cookies and extensions, unless it was created to share another's data.",
        ),
        _ => None,
    }
}

pub fn block_index(
    settings: &Settings,
    system: &rows::System,
    pane: Pane,
    id: &str,
) -> Option<usize> {
    if pane == Pane::Automations {
        return crate::settings::automations::block_index(id);
    }
    let id = if rows::find(id).is_some_and(rows::Row::inside_sync_section) {
        "general.sync"
    } else {
        id
    };
    page_plan(
        settings,
        system,
        pane,
        rows::find(id).and_then(Preferences::for_row),
    )
    .iter()
    .position(|planned| match planned {
        Planned::Header(_) | Planned::Links(_) => false,
        Planned::Group(rows, _) => rows.iter().any(|row| row.id == id),
        Planned::Alone(row, _) => row.id == id,
    })
}

pub fn blocks(view: &SettingsWindowView, pane: Pane) -> Vec<Block> {
    page_blocks(view, pane, None)
}

pub(super) fn page_blocks(
    view: &SettingsWindowView,
    pane: Pane,
    page: Option<Preferences>,
) -> Vec<Block> {
    if pane == Pane::Automations {
        return crate::settings::automations::blocks(view);
    }
    let p = view.look.p;
    let gap = |spaced: bool| px(if spaced { space::XXL } else { 0. });
    let blocks = match page {
        None => plan(&view.state.settings, &view.system, pane),
        Some(_) => page_plan(&view.state.settings, &view.system, pane, page),
    };
    blocks
        .into_iter()
        .map(|planned| match planned {
            Planned::Links(pages) => Block {
                rows: Vec::new(),
                element: div()
                    .mt(gap(true))
                    .child(crate::primitives::list::group(
                        &p,
                        pages.into_iter().map(|destination| {
                            let key = destination.key();
                            let open = Msg::Command(
                                format!("{}{key}", crate::settings::subpages::OPEN).into(),
                            );
                            div()
                                .debug_selector(move || format!("settings-open:{key}"))
                                .child(
                                    FormRow::new(
                                        SharedString::from(format!("settings-open:{key}")),
                                        &p,
                                    )
                                    .title(destination.title())
                                    .when(destination == Preferences::Search, |row| {
                                        row.child(row_description(
                                            view.state.default_search_engine().name,
                                            &p,
                                        ))
                                    })
                                    .on_click(view.emit.click(open)),
                                )
                                .into_any_element()
                        }),
                    ))
                    .into_any_element(),
            },
            Planned::Header(title) => Block {
                rows: vec![],
                element: if pane == Pane::Profiles && title == "Extensions" {
                    crate::settings::subpages::extensions_header(view, title)
                } else {
                    section_header(
                        &p,
                        title,
                        section_detail(title)
                            .or_else(|| crate::settings::updates::header_detail(view, title)),
                    )
                },
            },
            Planned::Group(rows, spaced) => Block {
                rows: rows.iter().map(|row| row.id).collect(),
                element: div()
                    .mt(gap(spaced))
                    .child(group(
                        &p,
                        rows.into_iter()
                            .flat_map(|row| {
                                if row.id == "plugins.official" {
                                    return crate::settings::extras::official_rows(view);
                                }
                                if row.id == "plugins.cli" {
                                    return Vec::new();
                                }
                                if row.id == "advanced.automationRules" {
                                    return crate::settings::automations::automation_rule_rows(
                                        view,
                                    );
                                }
                                if row.id == "profiles.shareTopApps" {
                                    return std::iter::once(inline_row(view, row))
                                        .chain(crate::settings::profiles::share_top_apps_rows(view))
                                        .collect();
                                }
                                let mut shown = vec![inline_row(view, row)];
                                if row.id == "general.filterLists"
                                    && crate::settings::general_subpages::blocker_unavailable(view)
                                {
                                    shown.push(crate::settings::general_subpages::retry_row(view));
                                }
                                if row.id == "advanced.keepActiveSites" {
                                    shown.extend(kept_site_rows(view));
                                }
                                if row.id == "advanced.websiteEngines" {
                                    shown.extend(crate::settings::engines::extra_rows(view));
                                }
                                if row.id == "general.importBrowser" {
                                    shown.push(crate::settings::extras::setup_code_row(view));
                                }
                                match row.id {
                                    "profiles.icon" => shown
                                        .extend(crate::settings::profiles::shared_data_rows(view)),
                                    "profiles.syncThisProfile" => {
                                        shown.extend(crate::settings::profiles::sync_tab_rows(view))
                                    }
                                    "advanced.showCliPill" => shown.extend(
                                        crate::settings::general_subpages::approval_rows(view),
                                    ),
                                    _ => {}
                                }
                                shown
                            })
                            .collect(),
                    ))
                    .into_any_element(),
            },
            Planned::Alone(row, spaced) => Block {
                rows: vec![row.id],
                element: div()
                    .mt(gap(spaced))
                    .child(standalone(view, row))
                    .into_any_element(),
            },
        })
        .collect()
}

pub fn content(view: &SettingsWindowView) -> Vec<Block> {
    if let Some(blocks) = crate::settings::subpages::blocks(view) {
        return blocks;
    }
    blocks(view, view.pane)
}

#[derive(Clone)]
pub struct KeyHit {
    pub id: SharedString,
    pub title: SharedString,
    pub keys: String,
    pub path: String,
}

pub fn key_hits(view: &SettingsWindowView) -> Vec<KeyHit> {
    key_hit_list(view).rows.clone()
}

pub(crate) fn key_hit_list(view: &SettingsWindowView) -> Rc<Listed<KeyHit>> {
    view.sub.memo.key_hits.get(
        (
            view.query.clone(),
            Memos::shortcut_inputs(&view.state, &view.shift_layer),
        ),
        |_| {
            Listed::new(
                resolve_key_hits(view),
                |hit| format!("settings-keys:{}", hit.id),
                |_| RESULT_ROW_ESTIMATE,
            )
        },
    )
}

const RESULT_ROW_ESTIMATE: f32 = 38.0;

fn resolve_key_hits(view: &SettingsWindowView) -> Vec<KeyHit> {
    let platform = Platform::current();
    let Some(combo) = ardia_state::shortcuts::Shortcut::parse_search(&view.query, platform) else {
        return Vec::new();
    };
    let sources = ardia_state::shortcuts::default_sources(platform, &view.state.profile_order);
    let map = crate::keybindings::resolve_bindings_on(
        &sources,
        &view.state.settings.shortcuts,
        &view.shift_layer,
    );
    let keys = combo.format(platform);
    let paths = menu_paths();
    command_rows()
        .chain(expanded_rows(&view.state))
        .map(|(_, id, title)| (id, title))
        .filter(|(id, _)| {
            map.bindings(id)
                .iter()
                .any(|bound| map.layer().same_press(*bound, combo))
        })
        .map(|(id, title)| {
            let mut path = vec!["Shortcuts".to_owned()];
            path.extend(
                paths
                    .get(menu_path_id(menu_anchor(&id)))
                    .cloned()
                    .unwrap_or_else(|| fallback_path(&id)),
            );
            KeyHit {
                id,
                title,
                keys: keys.clone(),
                path: path.join(" \u{203a} "),
            }
        })
        .collect()
}

pub fn result_rows(view: &SettingsWindowView) -> Vec<&'static Row> {
    result_list(view).rows.clone()
}

pub(crate) fn result_list(view: &SettingsWindowView) -> Rc<Listed<&'static Row>> {
    view.sub.memo.results.get(
        (
            view.query.clone(),
            SameArc(view.state.settings.clone()),
            view.system,
        ),
        |(query, settings, system)| {
            Listed::new(
                rows::search_in(query, &settings.0, system),
                |row| format!("settings-result:{}", row.id),
                |_| RESULT_ROW_ESTIMATE,
            )
        },
    )
}

pub fn all_open_tabs_state(synced: usize, all_tabs: usize) -> (bool, bool) {
    (
        synced > 0 && all_tabs == synced,
        all_tabs > 0 && all_tabs < synced,
    )
}

pub fn what_syncs(view: &SettingsWindowView, synced: usize, all_tabs: usize) -> AnyElement {
    let p = view.look.p;
    let status = &view.sync_status;
    let tabs_on = status.data_types.get("tabs").copied().unwrap_or(false);
    let (on, mixed) = all_open_tabs_state(synced, all_tabs);
    let disabled = !tabs_on || synced == 0;
    let item = |key: &'static str,
                label: &'static str,
                checked: bool,
                mixed: bool,
                disabled: bool,
                command: String| {
        let emit = view.emit.clone();
        let command = SharedString::from(command);
        div()
            .debug_selector(move || format!("sync-type:{key}"))
            .line_height(px(crate::primitives::tokens::line_height::body()))
            .child(
                crate::primitives::controls::Checkbox::new(
                    SharedString::from(format!("sync-type:{key}")),
                    checked,
                    label,
                    &p,
                )
                .mixed(mixed)
                .disabled(disabled)
                .on_toggle(move |_, window, cx| {
                    emit.send(Msg::Command(command.clone()), window, cx)
                }),
            )
    };
    let mut items = Vec::new();
    for (key, label) in SYNC_TYPES {
        let checked = status.data_types.get(key).copied().unwrap_or(false);
        items.push(item(
            key,
            label,
            checked,
            false,
            false,
            format!("settings:syncType:{key}:{}", !checked),
        ));
        if key == "tabs" {
            items.push(
                item(
                    "allOpenTabs",
                    "All open tabs, not just pinned ones",
                    on,
                    mixed,
                    disabled,
                    format!("settings:syncAllTabs:{}", !on),
                )
                .ml(px(space::XL)),
            );
        }
    }
    div()
        .min_h(px(ROW_MIN_HEIGHT))
        .px(px(ROW_PAD_X))
        .py(px(ROW_PAD_Y))
        .flex()
        .flex_col()
        .child(crate::settings::panes::body_text().child(crate::i18n::t("What syncs")))
        .child(
            div()
                .mt(px(space::M))
                .flex()
                .flex_col()
                .gap(px(space::S))
                .children(items),
        )
        .into_any_element()
}

pub const SYNC_TYPES: [(&str, &str); 7] = [
    ("bookmarks", "Bookmarks"),
    ("history", "History"),
    ("tabs", "Open Tabs"),
    ("pinned", "Pinned Tabs and Groups"),
    ("passwords", "Passwords"),
    ("extensions", "Extensions"),
    ("settings", "Settings"),
];

pub const INTERFACE_STEPS: [u32; 15] = [
    80, 85, 90, 95, 100, 105, 110, 115, 120, 125, 130, 135, 140, 145, 150,
];

pub fn interface_percent(scale: f64) -> u32 {
    if scale.is_finite() {
        (scale * 100.0).round().clamp(0.0, 1000.0) as u32
    } else {
        100
    }
}

fn interface_size(view: &SettingsWindowView) -> AnyElement {
    let p = view.look.p;
    let percent = interface_percent(view.state.settings.interface_scale);
    let open = view.scale_menu;
    div()
        .relative()
        .flex()
        .items_center()
        .gap(px(space::S))
        .when(percent != 100, |this| {
            this.child(
                div()
                    .debug_selector(|| "interface-size-reset".into())
                    .child(
                        crate::primitives::controls::IconButton::new(
                            "interface-size-reset",
                            crate::primitives::icons::Icon::Undo,
                            &p,
                        )
                        .size(ardia_theme::tokens::icon_button::S)
                        .tooltip("Back to 100%", &p)
                        .on_click(view.emit.click(set("interfaceScale", 1.0))),
                    ),
            )
        })
        .child(
            div().debug_selector(|| "interface-size".into()).child(
                crate::primitives::controls::PopUp::new(
                    "interface-size",
                    format!("{percent}%"),
                    &p,
                )
                .label("Interface size")
                .min_width(90.)
                .native(true)
                .on_popup(pop_up_menu::popup_opener(
                    &view.host,
                    &view.emit,
                    INTERFACE_STEPS
                        .iter()
                        .map(|step| {
                            PopUpChoice::new(
                                format!("{step}%"),
                                *step == percent,
                                vec![set("interfaceScale", f64::from(*step) / 100.0)],
                            )
                            .value(step.to_string())
                        })
                        .collect(),
                    Msg::Command(SharedString::new_static("settings:interfaceSizeMenu")),
                )),
            ),
        )
        .child(menu_trigger(
            view,
            SharedString::new_static("interface-size-menu"),
            open,
        ))
        .when(open, |this| {
            let items = INTERFACE_STEPS
                .iter()
                .map(|step| FittedItem {
                    id: SharedString::from(format!("interface-size:{step}")),
                    label: SharedString::from(format!("{step}%")),
                    checked: *step == percent,
                    msgs: vec![set("interfaceScale", f64::from(*step) / 100.0)],
                    ..FittedItem::default()
                })
                .collect();
            this.child(fitted_menu(
                view,
                SharedString::new_static("interface-size-menu"),
                110.,
                items,
            ))
        })
        .into_any_element()
}

pub fn sidebar_text_size_label(size: SidebarTextSize) -> String {
    match size.name() {
        Some("large") => "Large".to_owned(),
        Some("larger") => "Larger".to_owned(),
        Some(_) => "Default".to_owned(),
        None => format!("{} pt", size.pt()),
    }
}

pub fn set_sidebar_text_size(size: SidebarTextSize) -> Msg {
    match size.name() {
        Some(name) => set("sidebarTextSize", name),
        None => set("sidebarTextSize", size.pt()),
    }
}

fn sidebar_text_size(view: &SettingsWindowView, row: &'static Row) -> AnyElement {
    let p = view.look.p;
    let size = view.state.settings.sidebar_text_size;
    let emit = view.emit.clone();
    let steps = u32::from(SidebarTextSize::MAX_POINTS - SidebarTextSize::MIN_POINTS);
    let items = SidebarTextSize::all()
        .map(|choice| PopupItem {
            value: Some(SharedString::from(choice.pt().to_string())),
            label: SharedString::from(sidebar_text_size_label(choice)),
            checked: choice == size,
            verbatim: false,
            msgs: vec![set_sidebar_text_size(choice)],
        })
        .collect();
    div()
        .flex()
        .items_center()
        .gap(px(space::M))
        .when(size != SidebarTextSize::DEFAULT, |this| {
            this.child(
                div()
                    .debug_selector(|| "sidebar-text-size-reset".into())
                    .child(
                        IconButton::new("sidebar-text-size-reset", Icon::Undo, &p)
                            .size(ardia_theme::tokens::icon_button::S)
                            .tooltip("Back to Default", &p)
                            .on_click(
                                view.emit
                                    .click(set_sidebar_text_size(SidebarTextSize::DEFAULT)),
                            ),
                    ),
            )
        })
        .child(
            div()
                .debug_selector(|| "slider:sidebarTextSize".into())
                .child(
                    crate::primitives::controls::slider_well("sidebarTextSize").child(
                        Slider::new("slider:sidebarTextSize", size.fraction(), &p)
                            .contained()
                            .steps(steps)
                            .keyboard("Sidebar text size", format!("{} pt", size.pt()))
                            .on_change(move |fraction, window, cx| {
                                let next = SidebarTextSize::at_fraction(fraction);
                                if next != size {
                                    emit.send(set_sidebar_text_size(next), window, cx);
                                }
                            }),
                    ),
                ),
        )
        .child(popup_sized(
            view,
            (row.id, row.title),
            sidebar_text_size_label(size),
            90.,
            false,
            items,
            true,
        ))
        .into_any_element()
}

pub fn sync_section(view: &SettingsWindowView) -> AnyElement {
    crate::settings::sync_sheets::section(view)
}

#[cfg(test)]
mod tests {
    #[test]
    fn caption_preview_matches_native_video_colors_at_every_opacity() {
        use crate::primitives::theme_bridge::theme_color;

        for opacity in 0..=100 {
            let (text, backdrop) = super::caption_colors(opacity);
            assert_eq!(text, gpui::white());
            assert_eq!(backdrop, gpui::black().opacity(f32::from(opacity) / 100.));
            for color in [gpui::white(), gpui::black(), gpui::transparent_black()] {
                let scene = theme_color(super::caption_scene(color));
                let visible = theme_color(backdrop).over(scene);
                assert!(theme_color(text).contrast_ratio(visible) >= 4.5);
            }
        }
    }

    #[test]
    fn shortcut_dividers_keep_their_full_alpha_in_high_contrast() {
        let divider = gpui::black().opacity(ardia_theme::tokens::opacity::HALF);
        assert_eq!(super::shortcut_divider(divider, true), divider);
        assert_eq!(
            super::shortcut_divider(divider, false),
            divider.opacity(ardia_theme::tokens::opacity::MUTED)
        );
    }

    #[test]
    fn a_switch_names_its_shortcut_the_way_its_platform_writes_it() {
        use ardia_state::shortcuts::Platform;
        for (platform, name) in [
            (Platform::Mac, "⌘Z undoes closing and moving tabs"),
            (Platform::Windows, "Ctrl+Z undoes closing and moving tabs"),
            (Platform::Linux, "Ctrl+Z undoes closing and moving tabs"),
        ] {
            assert_eq!(
                super::toggle_label_on(platform, "undoReopensClosedTab"),
                name,
                "{platform:?}"
            );
        }
    }

    fn trigger(left: f32, top: f32, right: f32, bottom: f32) -> gpui::Bounds<gpui::Pixels> {
        gpui::Bounds::from_corners(
            gpui::point(gpui::px(left), gpui::px(top)),
            gpui::point(gpui::px(right), gpui::px(bottom)),
        )
    }

    fn window(width: f32, height: f32) -> gpui::Size<gpui::Pixels> {
        gpui::size(gpui::px(width), gpui::px(height))
    }

    #[test]
    fn a_menu_that_fits_below_hangs_under_its_trigger() {
        let place = super::place_menu(
            trigger(500., 100., 600., 122.),
            window(820., 640.),
            160.,
            200.,
            2.,
            8.,
        );
        assert_eq!(
            place,
            super::MenuPlace {
                left: 440.,
                top: 124.,
                width: 160.,
                max_height: 508.,
                above: false,
            }
        );
    }

    #[test]
    fn a_menu_with_more_room_above_opens_above_without_covering_its_trigger() {
        let place = super::place_menu(
            trigger(500., 500., 600., 522.),
            window(820., 640.),
            110.,
            500.,
            2.,
            8.,
        );
        assert!(place.above, "{place:?}");
        assert_eq!(place.max_height, 490.);
        assert_eq!(place.top, 8.);
        assert!(
            place.top + place.max_height.min(500.) <= 500. - 2.,
            "the menu ends above the trigger, {place:?}"
        );
    }

    #[test]
    fn a_long_menu_keeps_the_side_with_more_room_and_scrolls() {
        let place = super::place_menu(
            trigger(500., 200., 600., 222.),
            window(820., 640.),
            110.,
            500.,
            2.,
            8.,
        );
        assert!(!place.above, "more room below, {place:?}");
        assert_eq!(place.top, 224.);
        assert_eq!(place.max_height, 408.);
    }

    #[test]
    fn a_narrow_or_short_window_clamps_the_menu_inside_it() {
        let place = super::place_menu(
            trigger(40., 30., 120., 52.),
            window(100., 60.),
            160.,
            500.,
            2.,
            8.,
        );
        assert_eq!(place.width, 84.);
        assert_eq!(place.left, 8.);
        assert!(
            place.top >= 8. && place.top + place.max_height <= 52.,
            "{place:?}"
        );
        let gone = super::place_menu(
            trigger(40., 300., 120., 322.),
            window(200., 60.),
            160.,
            500.,
            2.,
            8.,
        );
        assert!(
            gone.top >= 8. && gone.top + gone.max_height <= 52.,
            "{gone:?}"
        );
    }

    #[test]
    fn the_switching_tabs_note_names_the_platforms_key() {
        assert_eq!(super::switch_tabs_key(Platform::Mac), "\u{2303}Tab");
        assert_eq!(super::switch_tabs_key(Platform::Windows), "Ctrl+Tab");
        assert_eq!(super::switch_tabs_key(Platform::Linux), "Ctrl+Tab");
    }

    use super::*;

    #[test]
    fn download_folders_read_from_home() {
        assert_eq!(
            home_relative("/Users/me/Downloads", Some("/Users/me")),
            "~/Downloads"
        );
        assert_eq!(home_relative("/Users/me", Some("/Users/me")), "~");
        assert_eq!(
            home_relative("/Users/meow/Downloads", Some("/Users/me")),
            "/Users/meow/Downloads"
        );
        let managed = crate::host::DownloadSettings {
            folder: "/Volumes/Work".into(),
            ask_where_to_save: false,
            managed: true,
        };
        assert_eq!(
            downloads_line(&managed),
            "/Volumes/Work, set by your organization."
        );
    }

    #[test]
    fn custom_clean_up_reads_like_the_old_sheet() {
        assert_eq!(duration_parts(1440), (1, "days"));
        assert_eq!(duration_parts(90), (90, "minutes"));
        assert_eq!(duration_parts(120), (2, "hours"));
        assert_eq!(duration_minutes("2", "hours"), Some(120));
        assert_eq!(duration_minutes("1.5", "hours"), Some(90));
        assert_eq!(duration_minutes("0", "days"), None);
        assert_eq!(duration_minutes("366", "days"), None);
        assert_eq!(duration_minutes("-1", "days"), None);
        assert_eq!(duration_minutes("1e3", "days"), None);
        let choices: Vec<String> = clean_up_choices(&Settings::default())
            .into_iter()
            .map(|(_, title)| title)
            .collect();
        assert_eq!(
            choices,
            [
                "Never",
                "12 hours",
                "Custom…",
                "24 hours",
                "7 days",
                "30 days"
            ]
        );
    }

    #[test]
    fn dropping_a_profile_moves_it_to_the_target_slot() {
        let order: Vec<ProfileId> = ["a", "b", "c"]
            .iter()
            .map(|id| ProfileId::new(*id))
            .collect();
        let names =
            |order: Vec<ProfileId>| order.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        assert_eq!(
            names(reordered(&order, "c", "a").expect("moved")),
            ["c", "a", "b"]
        );
        assert_eq!(
            names(reordered(&order, "a", "c").expect("moved")),
            ["b", "c", "a"]
        );
        assert!(reordered(&order, "b", "b").is_none());
        assert!(reordered(&order, "x", "b").is_none());
    }

    #[test]
    fn shortcut_labels_keep_names_acronyms_and_profile_spelling() {
        for (title, expected) in [
            ("New Little Ardia Window", "New Little Ardia window"),
            ("Back to Pinned URL", "Back to pinned URL"),
            ("Open Page in WebKit", "Open page in WebKit"),
            (
                "Allow JavaScript from Apple Events",
                "Allow JavaScript from Apple Events",
            ),
            (
                "Open Links from Other Apps in Main Window",
                "Open links from other apps in main window",
            ),
            ("Move to Top Apps", "Move to Top Apps"),
        ] {
            assert_eq!(shortcut_label("command", &title.into()).as_ref(), expected);
        }
        let id = format!("{}:42", Command::SwitchProfile.id());
        assert_eq!(
            shortcut_label(&id, &"Family Work".into()).as_ref(),
            "Family Work"
        );
    }

    #[test]
    fn mouse_shortcuts_read_like_the_old_titles() {
        let platform = Platform::Mac;
        let plain: Vec<String> = vec!["mouse:middle".into()];
        assert_eq!(
            mouse_title(&plain, platform).as_deref(),
            Some("Middle Click")
        );
        let with: Vec<String> = vec!["mouse:4".into(), "command".into()];
        assert_eq!(
            mouse_title(&with, platform).as_deref(),
            Some("⌘ Mouse Button 4")
        );
        crate::i18n::with_locale(crate::i18n::Locale::SimplifiedChinese, || {
            assert_eq!(mouse_title(&plain, platform).as_deref(), Some("鼠标中键"));
            assert_eq!(
                mouse_title(&with, platform).as_deref(),
                Some("⌘ 鼠标按钮 4")
            );
        });
        assert!(mouse_title(&["t".to_owned()], platform).is_none());
    }

    #[test]
    fn sliders_snap_to_their_steps() {
        assert_eq!(snap(4.4, 0.0, 12.0, 1.0), 4.0);
        assert_eq!(snap(13.0, 0.0, 12.0, 1.0), 12.0);
        assert_eq!(snap(1.0333, 0.8, 1.5, 0.05), 1.05);
        assert_eq!(snap(-3.0, 0.8, 1.5, 0.05), 0.8);
    }

    #[test]
    fn all_open_tabs_is_mixed_when_some_profiles_sync_every_tab() {
        assert_eq!(all_open_tabs_state(0, 0), (false, false));
        assert_eq!(all_open_tabs_state(3, 0), (false, false));
        assert_eq!(all_open_tabs_state(3, 1), (false, true));
        assert_eq!(all_open_tabs_state(3, 3), (true, false));
    }
}
