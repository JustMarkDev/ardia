use crate::primitives::a11y::Accessible;
use crate::primitives::symbol_glyphs::tinted_png_mask;
use crate::scale::px;
use ardia_state::BrowserState;
use ardia_state::tabs::Tab;
use gpui::{
    AnyElement, ElementId, Hsla, IntoElement, MouseButton, ParentElement, SharedString, Styled,
    div, prelude::*,
};

use crate::content::toolbar::{ToolbarInk, ink_for};
use crate::look::Palette;
use crate::msg::{Emit, Msg};
use crate::primitives::controls::tooltip;
use crate::window::chrome::Chrome;

pub const HEIGHT: f32 = 34.0;
pub const BUTTON: f32 = 24.0;
pub const BUTTON_RADIUS: f32 = 6.0;
pub fn url_size() -> f32 {
    crate::primitives::tokens::type_size::caption()
}
pub const DIVIDER_LENGTH: f32 = 14.0;
pub const LEADING_EDGE: f32 = 7.0;
pub const TRAILING_EDGE: f32 = 5.0;
pub const URL_GAP: f32 = 6.0;
pub const GROUP_GAP: f32 = 7.5;
pub const GLYPH: f32 = 15.0;
pub const EXTENSIONS_GLYPH: f32 = 14.0;
pub const FIELD_GLYPH: f32 = 13.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevIcon {
    Info,
    Link,
    Console,
    Inspect,
    Network,
    Extensions,
    Split,
}

pub fn png(icon: DevIcon) -> &'static [u8] {
    match icon {
        DevIcon::Info => include_bytes!("../../assets/developer-bar/info.png"),
        DevIcon::Link => include_bytes!("../../assets/developer-bar/link.png"),
        DevIcon::Console => include_bytes!("../../assets/developer-bar/console.png"),
        DevIcon::Inspect => include_bytes!("../../assets/developer-bar/inspect.png"),
        DevIcon::Network => include_bytes!("../../assets/developer-bar/network.png"),
        DevIcon::Extensions => include_bytes!("../../assets/developer-bar/extensions.png"),
        DevIcon::Split => include_bytes!("../../assets/developer-bar/split.png"),
    }
}

#[cfg(test)]
const ALL: [DevIcon; 7] = [
    DevIcon::Info,
    DevIcon::Link,
    DevIcon::Console,
    DevIcon::Inspect,
    DevIcon::Network,
    DevIcon::Extensions,
    DevIcon::Split,
];

pub fn developer_host(url: &str) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host.starts_with('[') {
        host.split(']').next().map(|h| format!("{h}]"))?
    } else {
        host.split(':').next()?.to_owned()
    };
    let host = host.trim_end_matches('.').to_owned();
    (!host.is_empty()).then_some(host)
}

pub const DEVELOPER_BAR_IN_CORE: bool = false;

pub fn is_loopback_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let dotted_loopback = host.strip_prefix("127.").is_some_and(|rest| {
        let parts: Vec<&str> = rest.split('.').collect();
        (1..=3).contains(&parts.len())
            && parts
                .iter()
                .all(|p| (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
    });
    let named_localhost = host.strip_suffix(".localhost").is_some_and(|name| {
        !name.is_empty()
            && !name
                .chars()
                .any(|c| matches!(c, '/' | '?' | '#' | ':' | '@') || c.is_whitespace())
    });
    host == "localhost"
        || named_localhost
        || dotted_loopback
        || host == "0.0.0.0"
        || host == "[::1]"
}

pub fn can_choose_developer_mode(url: &str) -> bool {
    developer_host(url).is_some()
}

pub fn developer_mode_shown(state: &BrowserState, url: &str) -> bool {
    #[cfg(test)]
    let enabled = DEVELOPER_BAR_IN_CORE || TEST_DEVELOPER_BAR.get();
    #[cfg(not(test))]
    let enabled = DEVELOPER_BAR_IN_CORE;
    enabled && developer_mode_on(state, url)
}

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_DEVELOPER_BAR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn set_developer_mode(state: &BrowserState, url: &str, on: bool) -> Vec<Msg> {
    let Some(host) = developer_host(url) else {
        return Vec::new();
    };
    if developer_mode_on(state, url) == on {
        return Vec::new();
    }
    let mut sites = state.settings.developer_mode_sites.clone();
    if on {
        sites.insert(host.clone(), true);
    } else {
        sites.shift_remove(&host);
    }
    let mut msgs = vec![Msg::Store(ardia_state::Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new().set("developerModeSites", sites),
        from_sync: false,
    })];
    if on {
        msgs.push(Msg::Count("developer_mode_turned_on"));
    } else {
        msgs.push(Msg::Count("developer_mode_turned_off"));
        if is_loopback_host(&host) {
            msgs.push(Msg::Count("developer_mode_turned_off_on_local_sites"));
        }
    }
    msgs
}

pub fn developer_mode_on(state: &BrowserState, url: &str) -> bool {
    developer_host(url).is_some_and(|host| {
        state
            .settings
            .developer_mode_sites
            .get(&host)
            .copied()
            .unwrap_or(false)
    })
}

pub fn without_user_info(url: &str) -> String {
    let Some(scheme_end) = url.find("://") else {
        return url.to_owned();
    };
    let valid = url[..scheme_end].chars().enumerate().all(|(i, ch)| {
        if i == 0 {
            ch.is_ascii_alphabetic()
        } else {
            ch.is_ascii_alphanumeric() || "+.-".contains(ch)
        }
    });
    if !valid || scheme_end == 0 {
        return url.to_owned();
    }
    let rest = &url[scheme_end + 3..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    match rest[..end].rfind('@') {
        Some(at) => format!("{}{}", &url[..scheme_end + 3], &rest[at + 1..]),
        None => url.to_owned(),
    }
}

pub struct DevButton {
    pub id: ElementId,
    pub icon: DevIcon,
    pub glyph: f32,
    pub square: f32,
    pub radius: f32,
    pub ink: ToolbarInk,
    pub toggled: bool,
    pub tip: SharedString,
    pub p: Palette,
    pub msgs: Vec<Msg>,
    pub emit: Emit,
}

impl DevButton {
    pub fn render(self) -> AnyElement {
        let (hover, pressed) = (self.ink.hover, self.ink.pressed);
        let emit = self.emit;
        let msgs = self.msgs;
        div()
            .id(self.id)
            .a11y_button(self.tip.clone())
            .flex_none()
            .size(px(self.square))
            .rounded(px(self.radius))
            .flex()
            .items_center()
            .justify_center()
            .when(self.toggled, move |this| this.bg(pressed))
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(pressed))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                for msg in msgs.clone() {
                    emit.send(msg, window, cx);
                }
            })
            .tooltip(tooltip(self.tip, &self.p))
            .child(tinted_png_mask(png(self.icon), self.glyph, self.ink.icon))
            .into_any_element()
    }
}

pub(super) fn tools(
    c: &Chrome,
    tab: &Tab,
) -> [(DevIcon, crate::popovers::context_menu::MenuItem); 3] {
    use crate::DevToolsTool;
    use crate::popovers::context_menu::MenuItem;

    let item = |key: &'static str, title: &'static str, hint: Option<&str>, count, tool| {
        MenuItem::new(key, title)
            .shortcut(hint.and_then(|id| crate::keybindings::hint(c.state, id)))
            .msg(Msg::Store(ardia_state::Action::ActivateTab {
                tab: tab.id.clone(),
            }))
            .msg(Msg::FocusPanePage)
            .msg(Msg::Count(count))
            .msg(Msg::DevToolsTool(tab.id.clone(), tool))
    };
    [
        (
            DevIcon::Console,
            item(
                "console",
                "Toggle Console",
                Some("javaScriptConsole"),
                "developer_bar_console_opens",
                DevToolsTool::Console,
            ),
        ),
        (
            DevIcon::Network,
            item(
                "network",
                "Toggle Network Panel",
                None,
                "developer_bar_network_opens",
                DevToolsTool::Network,
            ),
        ),
        (
            DevIcon::Inspect,
            item(
                "inspect",
                "Inspect Element",
                Some("inspectElements"),
                "developer_bar_inspects",
                DevToolsTool::Inspect,
            ),
        ),
    ]
}

pub fn tools_buttons(
    c: &Chrome,
    tab: &Tab,
    ink: ToolbarInk,
    square: f32,
    radius: f32,
    glyph: f32,
) -> Vec<AnyElement> {
    tools(c, tab)
        .into_iter()
        .map(|(icon, item)| {
            DevButton {
                id: ElementId::Name(SharedString::from(format!("dev-{}:{}", item.key, tab.id))),
                icon,
                glyph,
                square,
                radius,
                ink,
                toggled: false,
                tip: crate::content::find_bar::with_shortcut(&item.title, item.shortcut),
                p: *c.p,
                msgs: item.msgs,
                emit: c.emit.clone(),
            }
            .render()
        })
        .collect()
}

fn divider(color: Hsla) -> AnyElement {
    div()
        .flex_none()
        .mx(px(GROUP_GAP))
        .w(px(0.5))
        .h(px(DIVIDER_LENGTH))
        .bg(color)
        .into_any_element()
}

pub fn shows(
    state: &BrowserState,
    window: &ardia_state::WindowId,
    layout: &crate::window::layout::ChromeLayout,
    page_full_screen: bool,
) -> bool {
    layout.toolbar <= 0.0
        && !page_full_screen
        && state
            .active_tab(window.as_str())
            .is_some_and(|tab| developer_mode_shown(state, &tab.url))
}

pub fn developer_bar(c: &Chrome, tab: &Tab, width: f32) -> AnyElement {
    let ink = ink_for(c, Some(tab));
    let p = *c.p;
    let site_open =
        c.window.chrome.popover.as_ref() == Some(&ardia_state::windows::Popover::SiteControls);
    let button =
        |key: &str, icon: DevIcon, glyph: f32, tip: SharedString, toggled: bool, msgs: Vec<Msg>| {
            DevButton {
                id: ElementId::Name(SharedString::from(format!("devbar-{key}"))),
                icon,
                glyph,
                square: BUTTON,
                radius: BUTTON_RADIUS,
                ink,
                toggled,
                tip,
                p,
                msgs,
                emit: c.emit.clone(),
            }
            .render()
        };
    let menu_emit = c.emit.clone();
    let menu_tab = tab.id.clone();
    let stripes = if ink.text.l > 0.5 { 0.025 } else { 0.035 };
    div()
        .id("developer-bar")
        .debug_selector(|| "developer-bar".into())
        .absolute()
        .left_0()
        .top_0()
        .w(px(width))
        .h(px(HEIGHT))
        .when_some(ink.fill, |this, fill| this.bg(fill))
        .on_mouse_down(MouseButton::Left, |event, window, _| {
            crate::sidebar::header::titlebar_press(event, window)
        })
        .child(div().absolute().inset_0().bg(gpui::pattern_slash(
            ink.text.opacity(stripes),
            1.0,
            5.0,
        )))
        .child(
            div()
                .absolute()
                .inset_0()
                .pl(px(LEADING_EDGE + c.layout.toolbar_lights_inset()))
                .pr(px(crate::window::caption_buttons::bar_trailing_edge(
                    c.layout,
                    crate::window::caption_buttons::platform(),
                    width,
                    TRAILING_EDGE,
                )))
                .flex()
                .items_center()
                .child(button(
                    "info",
                    DevIcon::Info,
                    GLYPH,
                    "Site Controls".into(),
                    site_open,
                    vec![
                        Msg::Count("developer_bar_site_controls"),
                        Msg::TogglePopover(ardia_state::windows::Popover::SiteControls),
                    ],
                ))
                .child(
                    div()
                        .id("developer-bar-url")
                        .a11y_button("Edit Address")
                        .flex_1()
                        .min_w_0()
                        .h(px(BUTTON))
                        .pl(px(URL_GAP))
                        .pr(px(GROUP_GAP))
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .font_family(crate::look::mono_font())
                        .text_size(px(url_size()))
                        .text_color(ink.text)
                        .map(|field| {
                            let emit = c.emit.clone();
                            c.ui.address_press
                                .drags_window(field, move |_, window, cx| {
                                    emit.send(
                                        Msg::Count("developer_bar_address_opens"),
                                        window,
                                        cx,
                                    );
                                    emit.send(Msg::OPEN_COMMAND_BAR, window, cx);
                                })
                        })
                        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                            cx.stop_propagation();
                            menu_emit.open_url_bar_menu(
                                menu_tab.clone(),
                                event.position,
                                window,
                                cx,
                            );
                        })
                        .child(
                            div()
                                .truncate()
                                .child(SharedString::from(without_user_info(&tab.url))),
                        ),
                )
                .when(
                    crate::content::toolbar::incognito_cue_placement(c)
                        == crate::content::toolbar::IncognitoCuePlacement::CustomBar,
                    |this| this.child(crate::content::toolbar::inline_incognito_pill(c, ink)),
                )
                .child(button(
                    "link",
                    DevIcon::Link,
                    GLYPH,
                    crate::content::find_bar::with_shortcut(
                        "Copy URL",
                        crate::keybindings::hint(c.state, "copyUrl"),
                    ),
                    false,
                    vec![
                        Msg::Count("developer_bar_link_copies"),
                        Msg::command("copyUrl"),
                    ],
                ))
                .child(divider(ink.divider))
                .children(tools_buttons(c, tab, ink, BUTTON, BUTTON_RADIUS, GLYPH))
                .child(divider(ink.divider))
                .child(button(
                    "extensions",
                    DevIcon::Extensions,
                    EXTENSIONS_GLYPH,
                    "Extensions".into(),
                    false,
                    vec![
                        Msg::Count("developer_bar_extension_runs"),
                        Msg::TogglePopover(ardia_state::windows::Popover::Extensions),
                    ],
                ))
                .child(button(
                    "split",
                    DevIcon::Split,
                    GLYPH,
                    "Split View Options".into(),
                    false,
                    vec![
                        Msg::Count("developer_bar_split_menus"),
                        Msg::Store(ardia_state::Action::OpenSplitPane {
                            window: c.window.id.clone(),
                            side: ardia_state::splits::SplitSide::Right,
                            url: None,
                        }),
                    ],
                )),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(crate::content::toolbar::DIVIDER))
                .bg(ink.divider),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn developer_hosts_come_from_web_urls_only() {
        assert_eq!(
            developer_host("http://user@LocalHost:3000/x").as_deref(),
            Some("localhost")
        );
        assert_eq!(
            developer_host("https://[::1]:8080/").as_deref(),
            Some("[::1]")
        );
        assert_eq!(
            developer_host("https://example.com./a").as_deref(),
            Some("example.com")
        );
        assert_eq!(developer_host("file:///tmp/a"), None);
        let mut state = BrowserState::default();
        std::sync::Arc::make_mut(&mut state.settings)
            .developer_mode_sites
            .insert("localhost".into(), true);
        assert!(developer_mode_on(&state, "http://localhost:3000/"));
        assert!(!developer_mode_on(&state, "http://example.com/"));
    }

    fn with_sites(sites: &[(&str, bool)]) -> BrowserState {
        let mut state = BrowserState::default();
        let settings = std::sync::Arc::make_mut(&mut state.settings);
        for (host, on) in sites {
            settings.developer_mode_sites.insert((*host).into(), *on);
        }
        state
    }

    fn sites_after(msgs: &[Msg]) -> Option<serde_json::Value> {
        msgs.iter().find_map(|msg| match msg {
            Msg::Store(ardia_state::Action::UpdateSettings { patch, .. }) => {
                patch.get("developerModeSites").cloned()
            }
            _ => None,
        })
    }

    fn counted(msgs: &[Msg]) -> Vec<&'static str> {
        msgs.iter()
            .filter_map(|msg| match msg {
                Msg::Count(field) => Some(*field),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn developer_mode_stays_out_of_core_as_in_the_old_app() {
        let state = with_sites(&[("localhost", true)]);
        assert!(developer_mode_on(&state, "http://localhost:3000/"));
        assert!(
            !developer_mode_shown(&state, "http://localhost:3000/"),
            "DEVELOPER_BAR_IN_CORE is off, so a site saved as on shows no developer bar"
        );
    }

    #[test]
    fn turning_developer_mode_on_and_off_saves_the_host_and_counts_like_the_old_app() {
        let off = with_sites(&[]);
        let msgs = set_developer_mode(&off, "http://localhost:3000/app", true);
        assert_eq!(
            sites_after(&msgs),
            Some(serde_json::json!({"localhost": true}))
        );
        assert_eq!(counted(&msgs), ["developer_mode_turned_on"]);
        assert!(set_developer_mode(&off, "http://localhost:3000/", false).is_empty());
        assert!(set_developer_mode(&off, "file:///tmp/x", true).is_empty());

        let on = with_sites(&[("localhost", true), ("example.com", true)]);
        let msgs = set_developer_mode(&on, "http://localhost:3000/", false);
        assert_eq!(
            sites_after(&msgs),
            Some(serde_json::json!({"example.com": true}))
        );
        assert_eq!(
            counted(&msgs),
            [
                "developer_mode_turned_off",
                "developer_mode_turned_off_on_local_sites"
            ]
        );
        let msgs = set_developer_mode(&on, "https://example.com/", false);
        assert_eq!(counted(&msgs), ["developer_mode_turned_off"]);
        assert!(set_developer_mode(&on, "https://example.com/", true).is_empty());
    }

    #[test]
    fn local_hosts_match_the_old_loopback_pattern() {
        for host in [
            "localhost",
            "app.localhost",
            "127.0.0.1",
            "127.1",
            "0.0.0.0",
            "[::1]",
        ] {
            assert!(is_loopback_host(host), "{host}");
        }
        for host in [
            "example.com",
            ".localhost",
            "127.0.0.0.1",
            "128.0.0.1",
            "[::2]",
            "localhost.example",
        ] {
            assert!(!is_loopback_host(host), "{host}");
        }
    }

    #[test]
    fn user_info_is_dropped_from_shown_urls() {
        assert_eq!(
            without_user_info("https://a:b@site.test/p@q"),
            "https://site.test/p@q"
        );
        assert_eq!(
            without_user_info("https://site.test/"),
            "https://site.test/"
        );
    }

    #[test]
    fn every_developer_icon_renders_as_a_tinted_png_mask() {
        for icon in ALL {
            let image = crate::primitives::symbol_glyphs::tinted_png_image(
                png(icon),
                gpui::hsla(0.0, 0.0, 1.0, 1.0),
            )
            .expect("developer icon PNG decodes");
            let bytes = image.as_bytes(0).expect("frame bytes");
            assert!(bytes.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0));
        }
    }
}
