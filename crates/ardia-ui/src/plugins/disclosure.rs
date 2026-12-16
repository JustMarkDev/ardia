use std::fmt::Write as _;
use std::rc::Rc;

use gpui::{
    AnyElement, App, FontWeight, IntoElement, ParentElement, SharedString, Styled, Window, div,
    prelude::*,
};

use crate::look::Palette;
use crate::primitives::controls::Toggle;
use crate::primitives::list::{Row, group};
use crate::primitives::tokens::space;
use crate::primitives::tokens::type_size;
use crate::scale::px;

pub const MAX_DETAILS_SHOWN: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Blast {
    Subprocesses,
    Filesystem,
    Network,
    BrowserTabs,
    Engine,
    Cdp,
    ChromeOverrides,
    WebViewOrigins,
    SecretsClipboard,
    PageScripts,
}

impl Blast {
    pub const ALL: [Blast; 10] = [
        Blast::Subprocesses,
        Blast::Filesystem,
        Blast::Network,
        Blast::Cdp,
        Blast::Engine,
        Blast::BrowserTabs,
        Blast::ChromeOverrides,
        Blast::PageScripts,
        Blast::WebViewOrigins,
        Blast::SecretsClipboard,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Blast::Subprocesses => "Subprocesses",
            Blast::Filesystem => "Filesystem",
            Blast::Network => "Network",
            Blast::BrowserTabs => "Browser & Tabs",
            Blast::Engine => "Engine & Browser State",
            Blast::Cdp => "CDP DevTools",
            Blast::ChromeOverrides => "Chrome & Window Overrides",
            Blast::WebViewOrigins => "WebView Origins",
            Blast::SecretsClipboard => "Secrets & Clipboard",
            Blast::PageScripts => "Extensions & Page Scripts",
        }
    }

    pub const fn symbol(self) -> &'static str {
        match self {
            Blast::Subprocesses => "terminal",
            Blast::Filesystem => "folder",
            Blast::Network => "network",
            Blast::BrowserTabs => "macwindow",
            Blast::Engine => "cpu",
            Blast::Cdp => "wrench.and.screwdriver",
            Blast::ChromeOverrides => "rectangle.3.group",
            Blast::WebViewOrigins => "globe",
            Blast::SecretsClipboard => "key",
            Blast::PageScripts => "puzzlepiece.extension",
        }
    }

    pub const fn summary(self) -> &'static str {
        match self {
            Blast::Subprocesses => "Runs programs on this computer with your account's access.",
            Blast::Filesystem => "Reads and writes files your account can reach.",
            Blast::Network => "Connects to any server, including ones on your network.",
            Blast::BrowserTabs => {
                "Reads and changes windows, tabs, groups, splits, bookmarks, history and settings."
            }
            Blast::Engine => {
                "Reads full browser state and calls Chromium and WebKit engine services directly."
            }
            Blast::Cdp => "Drives pages through Chrome DevTools: it can read and change them.",
            Blast::ChromeOverrides => "Adds or replaces parts of Ardia's window.",
            Blast::WebViewOrigins => "Shows web pages from these sites inside its panels.",
            Blast::SecretsClipboard => "Keeps its own secrets and reads or writes the clipboard.",
            Blast::PageScripts => {
                "Installs its own Chrome extensions and runs scripts and styles on the sites it lists."
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AccessToggle {
    Enabled,
    PrivateWindows,
    Subprocesses,
    ArdiaData,
    Engine,
    UiOverrides,
    WindowRoot,
    TabViewport,
    WebViewOrigins,
    Extensions,
    Scripts,
}

impl AccessToggle {
    pub const ALL: [AccessToggle; 11] = [
        AccessToggle::Enabled,
        AccessToggle::PrivateWindows,
        AccessToggle::Subprocesses,
        AccessToggle::ArdiaData,
        AccessToggle::Engine,
        AccessToggle::UiOverrides,
        AccessToggle::WindowRoot,
        AccessToggle::TabViewport,
        AccessToggle::WebViewOrigins,
        AccessToggle::Extensions,
        AccessToggle::Scripts,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            AccessToggle::Enabled => "enabled",
            AccessToggle::PrivateWindows => "privateWindows",
            AccessToggle::Subprocesses => "subprocesses",
            AccessToggle::ArdiaData => "ardiaData",
            AccessToggle::Engine => "engine",
            AccessToggle::UiOverrides => "uiOverrides",
            AccessToggle::WindowRoot => "windowRoot",
            AccessToggle::TabViewport => "tabViewport",
            AccessToggle::WebViewOrigins => "webviewOrigins",
            AccessToggle::Extensions => "extensions",
            AccessToggle::Scripts => "scripts",
        }
    }

    pub fn parse(key: &str) -> Option<AccessToggle> {
        AccessToggle::ALL
            .into_iter()
            .find(|toggle| toggle.key() == key)
    }

    pub const fn title(self) -> &'static str {
        match self {
            AccessToggle::Enabled => "Enabled",
            AccessToggle::PrivateWindows => "Private Windows",
            AccessToggle::Subprocesses => "Subprocesses",
            AccessToggle::ArdiaData => "Ardia Data & Config",
            AccessToggle::Engine => "Engine Services",
            AccessToggle::UiOverrides => "UI Overrides",
            AccessToggle::WindowRoot => "Replace the Whole Window",
            AccessToggle::TabViewport => "Show Tabs in Its Panels",
            AccessToggle::WebViewOrigins => "Show Its Web Pages",
            AccessToggle::Extensions => "Chrome Extensions",
            AccessToggle::Scripts => "Page Scripts and Styles",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            AccessToggle::Enabled => {
                "Runs the plugin. Turning it off stops every process it started."
            }
            AccessToggle::PrivateWindows => "Lets its chrome and tab events reach private windows.",
            AccessToggle::Subprocesses => "Lets it start programs on this computer.",
            AccessToggle::ArdiaData => {
                "Lets it read and write Ardia's internal data and config folders (profiles, sessions, history, favicons)."
            }
            AccessToggle::Engine => {
                "Lets it call Ardia's Chromium and WebKit engine services directly."
            }
            AccessToggle::UiOverrides => {
                "Lets it wrap or replace parts of the window, not just add to them."
            }
            AccessToggle::WindowRoot => "Lets it lay out the entire window (window.root).",
            AccessToggle::TabViewport => {
                "Lets it show cached previews and live tabs. Live tabs stay awake while visible."
            }
            AccessToggle::WebViewOrigins => "Lets it show pages from the sites listed above.",
            AccessToggle::Extensions => "Lets it install its bundled Chrome extensions.",
            AccessToggle::Scripts => "Lets it run scripts and styles on the sites listed above.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessItem {
    pub blast: Blast,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToggleState {
    pub toggle: AccessToggle,
    pub on: bool,
    pub available: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccessDisclosure {
    pub id: String,
    pub title: String,
    pub version: String,
    pub description: String,
    pub items: Vec<AccessItem>,
    pub toggles: Vec<ToggleState>,
    pub running: bool,
    pub needs_review: bool,
    pub problems: Vec<String>,
    pub capability_hash: String,
}

impl AccessDisclosure {
    pub fn groups(&self) -> Vec<(Blast, Vec<&AccessItem>)> {
        Blast::ALL
            .into_iter()
            .filter_map(|blast| {
                let items: Vec<&AccessItem> = self
                    .items
                    .iter()
                    .filter(|item| item.blast == blast)
                    .collect();
                (!items.is_empty()).then_some((blast, items))
            })
            .collect()
    }

    pub fn toggle(&self, toggle: AccessToggle) -> Option<&ToggleState> {
        self.toggles.iter().find(|state| state.toggle == toggle)
    }

    pub fn is_on(&self, toggle: AccessToggle) -> bool {
        self.toggle(toggle).is_some_and(|state| state.on)
    }
}

pub const MAX_REVIEWED_HASH_LEN: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessChange {
    pub plugin: String,
    pub toggle: AccessToggle,
    pub on: bool,
    pub reviewed: String,
}

pub fn toggle_command(change: &AccessChange) -> String {
    format!(
        "{}:{}:{}:{}",
        change.toggle.key(),
        if change.on { "on" } else { "off" },
        change.reviewed,
        change.plugin
    )
}

pub fn parse_toggle_command(argument: &str) -> Option<AccessChange> {
    let mut parts = argument.splitn(4, ':');
    let toggle = AccessToggle::parse(parts.next()?)?;
    let on = match parts.next()? {
        "on" => true,
        "off" => false,
        _ => return None,
    };
    let reviewed = parts.next().filter(|hash| {
        hash.len() <= MAX_REVIEWED_HASH_LEN && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
    })?;
    let plugin = parts.next().filter(|plugin| {
        !plugin.is_empty() && plugin.len() <= 64 && !plugin.chars().any(char::is_control)
    })?;
    Some(AccessChange {
        plugin: plugin.to_owned(),
        toggle,
        on,
        reviewed: reviewed.to_owned(),
    })
}

pub type OnToggle = Rc<dyn Fn(AccessChange, &mut Window, &mut App)>;

fn group_row(id: &str, blast: Blast, items: &[&AccessItem], p: &Palette) -> AnyElement {
    let mut details: Vec<&str> = items
        .iter()
        .map(|item| item.detail.as_str())
        .filter(|detail| !detail.is_empty())
        .collect();
    let limit = if blast == Blast::PageScripts {
        details.len()
    } else {
        MAX_DETAILS_SHOWN
    };
    let hidden = details.len().saturating_sub(limit);
    details.truncate(limit);
    let mut description = blast.summary().to_owned();
    if !details.is_empty() {
        description.push('\n');
        description.push_str(&details.join(" · "));
        if hidden > 0 {
            let _ = write!(description, " · {hidden} more");
        }
    }
    let selector = format!("access:{id}:{blast:?}");
    div()
        .debug_selector(move || selector)
        .child(
            Row::new(
                SharedString::from(format!("access-group:{id}:{blast:?}")),
                p,
            )
            .native(true)
            .title(blast.title())
            .description(description),
        )
        .into_any_element()
}

fn toggle_row(
    disclosure: &AccessDisclosure,
    state: ToggleState,
    p: &Palette,
    on_toggle: &OnToggle,
) -> AnyElement {
    let id = disclosure.id.clone();
    let reviewed = disclosure.capability_hash.clone();
    let selector = format!("access-toggle:{}:{}", id, state.toggle.key());
    let handler = on_toggle.clone();
    let toggle = state.toggle;
    let blocked = !state.available;
    div()
        .debug_selector(move || selector)
        .child(
            Row::new(
                SharedString::from(format!("access-row:{}:{}", id, toggle.key())),
                p,
            )
            .native(true)
            .title(toggle.title())
            .description(toggle.description())
            .child(
                Toggle::new(
                    SharedString::from(format!("access:{}:{}", id, toggle.key())),
                    state.on,
                    p,
                )
                .native(true)
                .label(format!("{} for {}", toggle.title(), disclosure.title))
                .disabled(blocked)
                .asks_first(toggle == AccessToggle::Enabled && !state.on)
                .on_toggle(move |on, window, cx| {
                    handler(
                        AccessChange {
                            plugin: id.clone(),
                            toggle,
                            on,
                            reviewed: reviewed.clone(),
                        },
                        window,
                        cx,
                    )
                }),
            ),
        )
        .into_any_element()
}

pub fn card(disclosure: &AccessDisclosure, p: &Palette, on_toggle: OnToggle) -> AnyElement {
    let id = disclosure.id.clone();
    let heading = if disclosure.version.is_empty() {
        disclosure.title.clone()
    } else {
        format!("{} {}", disclosure.title, disclosure.version)
    };
    let status = if !disclosure.problems.is_empty() {
        disclosure
            .problems
            .iter()
            .take(2)
            .cloned()
            .collect::<Vec<_>>()
            .join("; ")
    } else if disclosure.needs_review {
        "It asks for new access. Review it, then turn it on.".to_owned()
    } else if disclosure.running {
        "Running".to_owned()
    } else {
        "Off".to_owned()
    };
    let groups: Vec<AnyElement> = disclosure
        .groups()
        .into_iter()
        .map(|(blast, items)| group_row(&id, blast, &items, p))
        .collect();
    let toggles: Vec<AnyElement> = disclosure
        .toggles
        .iter()
        .copied()
        .filter(|state| state.available)
        .map(|state| toggle_row(disclosure, state, p, &on_toggle))
        .collect();
    let selector = format!("access-card:{id}");
    div()
        .debug_selector(move || selector)
        .flex()
        .flex_col()
        .gap(px(space::M))
        .mt(px(space::L))
        .child(
            div()
                .px(px(space::S))
                .flex()
                .flex_col()
                .gap(px(space::XXS))
                .child(
                    div()
                        .text_size(px(type_size::body()))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(heading),
                )
                .when(!disclosure.description.is_empty(), |this| {
                    this.child(
                        div()
                            .text_size(px(type_size::small()))
                            .text_color(p.text_secondary)
                            .child(disclosure.description.clone()),
                    )
                })
                .child(
                    div()
                        .text_size(px(type_size::small()))
                        .text_color(p.text_tertiary)
                        .child(status),
                ),
        )
        .when(!groups.is_empty(), |this| this.child(group(p, groups)))
        .when(!toggles.is_empty(), |this| this.child(group(p, toggles)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disclosure() -> AccessDisclosure {
        AccessDisclosure {
            id: "chat".into(),
            title: "Chat".into(),
            items: vec![
                AccessItem {
                    blast: Blast::SecretsClipboard,
                    detail: "secrets".into(),
                },
                AccessItem {
                    blast: Blast::Subprocesses,
                    detail: "opencode".into(),
                },
                AccessItem {
                    blast: Blast::Subprocesses,
                    detail: "git".into(),
                },
            ],
            toggles: vec![ToggleState {
                toggle: AccessToggle::Enabled,
                on: true,
                available: true,
            }],
            ..AccessDisclosure::default()
        }
    }

    #[test]
    fn groups_follow_blast_radius_and_skip_empty_groups() {
        let found = disclosure();
        let groups = found.groups();
        assert_eq!(
            groups.iter().map(|(blast, _)| *blast).collect::<Vec<_>>(),
            vec![Blast::Subprocesses, Blast::SecretsClipboard]
        );
        assert_eq!(groups[0].1.len(), 2);
        assert!(found.is_on(AccessToggle::Enabled));
        assert!(!found.is_on(AccessToggle::WindowRoot));
    }

    #[test]
    fn toggle_commands_round_trip_the_reviewed_hash_and_refuse_garbage() {
        for toggle in AccessToggle::ALL {
            for on in [true, false] {
                for reviewed in ["", "0a1b2c"] {
                    let change = AccessChange {
                        plugin: "open-chat".into(),
                        toggle,
                        on,
                        reviewed: reviewed.into(),
                    };
                    assert_eq!(parse_toggle_command(&toggle_command(&change)), Some(change));
                }
            }
        }
        assert_eq!(parse_toggle_command("enabled:maybe:ab:x"), None);
        assert_eq!(parse_toggle_command("nope:on:ab:x"), None);
        assert_eq!(parse_toggle_command("enabled:on:ab:"), None);
        assert_eq!(parse_toggle_command("enabled:on:ab:a\nb"), None);
        assert_eq!(parse_toggle_command("enabled:on:x"), None);
        assert_eq!(parse_toggle_command("enabled:on:zz:x"), None);
    }
}
