use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use ardia_engine::{EngineTabId, PageMessage, TabInfo};
use ardia_state::TabId;
use ardia_state::actions::Action;
use ardia_state::windows::WindowKind;
use serde_json::Value;

use crate::coordinator::AppCoordinator;

const PAIR_WITHIN: Duration = Duration::from_millis(500);
const APP_LINK_WAIT: Duration = Duration::from_secs(10);
const KEPT_FOR: Duration = Duration::from_secs(2);
const MAX_URL: usize = 8192;
const MARKS_KEPT: usize = 256;
const PAGE_SCHEMES: [&str; 8] = [
    "http",
    "https",
    "javascript",
    "about",
    "data",
    "blob",
    "file",
    "filesystem",
];

const BROWSER_SCHEMES: [&str; 10] = [
    "chrome",
    "chrome-extension",
    "chrome-untrusted",
    "chrome-search",
    "devtools",
    "view-source",
    "isolated-app",
    "ardia",
    "ws",
    "wss",
];

pub fn opens_in_another_app(url: &str) -> bool {
    is_app_address(url)
        && url::Url::parse(url).is_ok_and(|parsed| !BROWSER_SCHEMES.contains(&parsed.scheme()))
}

pub fn is_app_address(url: &str) -> bool {
    if url.is_empty() || url.len() > MAX_URL || !url.bytes().all(|b| b.is_ascii_graphic()) {
        return false;
    }
    url::Url::parse(url).is_ok_and(|parsed| !PAGE_SCHEMES.contains(&parsed.scheme()))
}

const ESCAPED_FOR_EXTERNAL_HANDLERS: &[u8] = b"\"%<>\\^`{|}";

pub fn escaped_like_chrome(url: &str) -> String {
    let bytes = url.as_bytes();
    let mut out = String::with_capacity(url.len());
    for (i, &byte) in bytes.iter().enumerate() {
        let kept_escape = byte == b'%'
            && bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
            && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit);
        if kept_escape || !ESCAPED_FOR_EXTERNAL_HANDLERS.contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub fn closes_on_cancel(note_url: &str, request_url: &str, info: &TabInfo) -> bool {
    let asked_for = escaped_like_chrome(note_url);
    request_url == asked_for
        && !info.closed
        && !info.loading
        && info.committed_initial
        && !info.can_go_back
        && (info.url.is_empty()
            || info.url == "about:blank"
            || info.url == note_url
            || info.url == asked_for)
}

fn gap(a: Instant, b: Instant) -> Duration {
    if a > b { a - b } else { b - a }
}

#[derive(Clone, Debug)]
struct Note {
    opener: EngineTabId,
    url: String,
    at: Instant,
    marked_at: Option<Instant>,
}

#[derive(Clone, Copy, Debug)]
struct Opening {
    tab: EngineTabId,
    opener: EngineTabId,
    at: Instant,
}

#[derive(Debug, Default)]
pub struct AppLinkTabs {
    notes: VecDeque<Note>,
    openings: VecDeque<Opening>,
    marked: HashMap<EngineTabId, Note>,
}

impl AppLinkTabs {
    pub fn note(&mut self, opener: EngineTabId, url: &str, now: Instant) {
        if !is_app_address(url) {
            return;
        }
        self.expire(now);
        self.notes.push_back(Note {
            opener,
            url: url.to_owned(),
            at: now,
            marked_at: None,
        });
        self.pair(now);
    }

    pub fn opened(&mut self, tab: EngineTabId, opener: EngineTabId, now: Instant) {
        self.expire(now);
        if self.openings.iter().any(|o| o.tab == tab) {
            return;
        }
        self.marked
            .retain(|marked, note| *marked == tab || gap(note.at, now) >= PAIR_WITHIN);
        self.openings.push_back(Opening {
            tab,
            opener,
            at: now,
        });
        self.pair(now);
    }

    pub fn marked_url(&self, tab: EngineTabId) -> Option<&str> {
        self.marked.get(&tab).map(|note| note.url.as_str())
    }

    pub fn forget(&mut self, tab: EngineTabId) {
        self.marked.remove(&tab);
        self.openings.retain(|o| o.tab != tab);
        self.notes.retain(|n| n.opener != tab);
    }

    fn expire(&mut self, now: Instant) {
        self.notes
            .retain(|n| now.saturating_duration_since(n.at) < KEPT_FOR);
        self.openings
            .retain(|o| now.saturating_duration_since(o.at) < KEPT_FOR);
    }

    fn pair(&mut self, now: Instant) {
        let openings = self.openings.clone();
        let near = |at: Instant| {
            openings
                .iter()
                .filter(|o| gap(o.at, at) < PAIR_WITHIN)
                .count()
        };
        for opening in &openings {
            if self.marked.contains_key(&opening.tab) {
                continue;
            }
            let found = self.notes.iter().position(|n| {
                n.opener == opening.opener && gap(n.at, opening.at) < PAIR_WITHIN && near(n.at) == 1
            });
            if let Some(found) = found
                && let Some(note) = self.notes.remove(found)
            {
                self.marked.insert(
                    opening.tab,
                    Note {
                        marked_at: Some(now),
                        ..note
                    },
                );
            }
        }
        while self.marked.len() > MARKS_KEPT {
            let oldest = self
                .marked
                .iter()
                .min_by_key(|(_, note)| note.marked_at)
                .map(|(tab, _)| *tab);
            let Some(oldest) = oldest else {
                break;
            };
            self.marked.remove(&oldest);
        }
    }
}

impl AppCoordinator {
    pub(crate) fn note_app_link_message(&self, opener: EngineTabId, message: &PageMessage) {
        let Some(data) = message.data() else {
            return;
        };
        let Some(url) = data.get("url").and_then(Value::as_str) else {
            return;
        };
        self.bridge
            .lock()
            .app_link_tabs
            .note(opener, url, Instant::now());
    }

    pub(crate) fn note_link_tab_opening(&self, tab: EngineTabId, opener: EngineTabId) {
        self.bridge
            .lock()
            .app_link_tabs
            .opened(tab, opener, Instant::now());
    }

    pub(crate) fn hold_app_link_tab(&self, tab: EngineTabId, url: &str) -> bool {
        if !opens_in_another_app(url) {
            return false;
        }
        let mut bridge = self.bridge.lock();
        let Some(pending) = bridge.pending_links.get_mut(&tab) else {
            return false;
        };
        pending.get_mut().app_link = true;
        true
    }

    pub(crate) fn waits_on_app_link(&self, tab: EngineTabId) -> bool {
        let waits = {
            let bridge = self.bridge.lock();
            bridge.pending_links.get(&tab).is_some_and(|pending| {
                pending.get().app_link || bridge.app_link_tabs.marked_url(tab).is_some()
            })
        };
        if !waits {
            return false;
        }
        let started = self.later_under(
            "ardia-app-link-wait",
            crate::counted::token(),
            APP_LINK_WAIT,
            move |me| me.list_pending_link(tab, "link_tabs_listed_after_app_link_wait"),
        );
        if started {
            ardia_telemetry::counts::count("link_tabs_held_for_app_links");
        }
        started
    }

    pub(crate) fn forget_app_link_tab(&self, tab: EngineTabId) {
        self.bridge.lock().app_link_tabs.forget(tab);
    }

    pub(crate) fn app_link_tab_closes_on_cancel(&self, tab: &TabId, request_url: &str) -> bool {
        if self.store.snapshot().in_pinned_container(tab.as_str()) {
            return false;
        }
        let Some(engine_tab) = self.engine_tab(tab) else {
            return false;
        };
        let Some(note_url) = self
            .bridge
            .lock()
            .app_link_tabs
            .marked_url(engine_tab)
            .map(str::to_owned)
        else {
            return false;
        };
        self.engine()
            .and_then(|engine| engine.tab_info(engine_tab).ok())
            .is_some_and(|info| closes_on_cancel(&note_url, request_url, &info))
    }

    pub(crate) fn close_app_link_tab(&self, tab: TabId) {
        ardia_telemetry::counts::count("external_app_declines_closing_tab");
        let state = self.store.snapshot();
        let single = state
            .tab(tab.as_str())
            .and_then(|listed| state.window(listed.window_id.as_str()))
            .is_some_and(|w| w.kind == WindowKind::LittleArdia);
        self.dispatch_quietly(Action::CloseTabs {
            tabs: vec![tab],
            last_closes_window: single,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(n: u64) -> EngineTabId {
        EngineTabId::from_raw(n).expect("a tab id")
    }

    fn blank_link_tab() -> TabInfo {
        TabInfo {
            url: "about:blank".into(),
            committed_initial: true,
            ..TabInfo::default()
        }
    }

    const MUSIC: &str = "music://music.apple.com/us/album/test/1";

    fn marked_after_note(url: &str) -> Option<String> {
        let now = Instant::now();
        let mut links = AppLinkTabs::default();
        links.opened(tab(2), tab(1), now);
        links.note(tab(1), url, now);
        links.marked_url(tab(2)).map(str::to_owned)
    }

    #[test]
    fn only_another_apps_whole_address_reaches_a_mark() {
        assert_eq!(marked_after_note(MUSIC).as_deref(), Some(MUSIC));
        for page in [
            "https://a.test/",
            "javascript:void(0)",
            "about:blank",
            "data:text/html,x",
            "blob:https://a.test/x",
            "file:///etc/hosts",
            "filesystem:https://a.test/x",
            "music",
            "music://a b",
        ] {
            assert_eq!(marked_after_note(page), None, "{page}");
        }
        assert_eq!(
            marked_after_note(&format!("music://{}", "a".repeat(MAX_URL))),
            None
        );
        for value in crate::control_ops::tests::shared_hostile_values() {
            let Some(text) = value.as_str() else {
                continue;
            };
            if let Some(marked) = marked_after_note(text) {
                assert!(marked.len() <= MAX_URL, "{marked:?}");
                assert!(marked.bytes().all(|b| b.is_ascii_graphic()), "{marked:?}");
                let scheme = url::Url::parse(&marked)
                    .expect("parsed")
                    .scheme()
                    .to_owned();
                assert!(!PAGE_SCHEMES.contains(&scheme.as_str()), "{marked:?}");
            }
        }
    }

    #[test]
    fn only_links_chromium_hands_to_another_app_hold_their_tab() {
        for app in [
            "mailto:a@b.test",
            "tel:+15550100",
            "zoommtg://zoom.us/join?confno=1",
            "slack://open",
            "vscode://file/a",
            MUSIC,
        ] {
            assert!(opens_in_another_app(app), "{app}");
        }
        for browser in [
            "chrome://newtab/",
            "CHROME://NEWTAB",
            "chrome-extension://abc/page.html",
            "devtools://devtools/bundled/inspector.html",
            "view-source:https://a.test/",
            "ardia://settings",
            "https://a.test/",
            "about:blank",
            "",
        ] {
            assert!(!opens_in_another_app(browser), "{browser}");
        }
    }

    #[test]
    fn only_the_one_tab_a_link_opened_alone_is_marked_and_the_mark_lasts() {
        let now = Instant::now();
        let mut links = AppLinkTabs::default();
        links.note(tab(1), MUSIC, now);
        links.opened(tab(2), tab(1), now + Duration::from_millis(5));
        for n in 0..3 {
            links.opened(tab(10 + n), tab(1), now + Duration::from_secs(3 + n));
        }
        assert_eq!(links.marked_url(tab(2)), Some(MUSIC));

        let mut twins = AppLinkTabs::default();
        twins.note(tab(1), MUSIC, now);
        twins.opened(tab(2), tab(1), now + Duration::from_millis(2));
        twins.opened(tab(3), tab(1), now + Duration::from_millis(14));
        assert_eq!(twins.marked_url(tab(2)), None);
        assert_eq!(twins.marked_url(tab(3)), None);

        let mut stranger = AppLinkTabs::default();
        stranger.note(tab(9), MUSIC, now);
        stranger.opened(tab(2), tab(1), now);
        assert_eq!(stranger.marked_url(tab(2)), None);
    }

    #[test]
    fn cancel_closes_only_a_link_tab_chrome_still_has_on_its_first_blank_page() {
        assert!(closes_on_cancel(MUSIC, MUSIC, &blank_link_tab()));
        assert!(closes_on_cancel(
            "shortcuts://run?name=A|B",
            "shortcuts://run?name=A%7CB",
            &blank_link_tab()
        ));
        assert!(closes_on_cancel(
            "shortcuts://run?name=%+F%41",
            "shortcuts://run?name=%25+F%41",
            &blank_link_tab()
        ));
        assert!(!closes_on_cancel(
            "shortcuts://run?name=A%26input%3Dclipboard",
            "shortcuts://run?name=A&input=clipboard",
            &blank_link_tab()
        ));
        for kept in [
            TabInfo {
                committed_initial: false,
                ..blank_link_tab()
            },
            TabInfo {
                can_go_back: true,
                ..blank_link_tab()
            },
            TabInfo {
                loading: true,
                ..blank_link_tab()
            },
            TabInfo {
                url: "https://music.apple.com/".into(),
                ..blank_link_tab()
            },
        ] {
            assert!(!closes_on_cancel(MUSIC, MUSIC, &kept), "{kept:?}");
        }
        assert!(!closes_on_cancel(
            MUSIC,
            "music://music.apple.com/us/album/test/2",
            &blank_link_tab()
        ));
    }
}
