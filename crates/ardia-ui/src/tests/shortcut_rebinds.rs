use ardia_state::bookmarks::BookmarkNode;
use ardia_state::shortcuts::Shortcut;
use ardia_state::{Action, TabId};
use gpui::TestAppContext;

use super::support::{Browser, outlast_page_focus_wait, sleep_frames as frames};

const PEEK_URL: &str = "https://peek.example/page";

pub(super) fn rebound(browser: &Browser, cx: &mut TestAppContext, keys: &[(&str, Option<&str>)]) {
    for (id, glyphs) in keys {
        browser.act(
            cx,
            Action::SetShortcut {
                id: (*id).to_owned(),
                shortcut: glyphs.map(|glyphs| Shortcut::parse_glyphs(glyphs).expect("keys")),
            },
        );
    }
    browser.redraw(cx);
}

fn search_tabs_open(browser: &Browser) -> bool {
    crate::sidebar::search_tabs::is_open(browser.window.as_str())
}

fn bookmarked(browser: &Browser, url: &str) -> bool {
    let state = browser.state();
    let Some(window) = state.window(browser.window.as_str()) else {
        return false;
    };
    state.bookmarks_of(&window.profile_id).is_some_and(|tree| {
        tree.nodes()
            .any(|node| matches!(node, BookmarkNode::Url { url: kept, .. } if kept == url))
    })
}

fn copied(cx: &mut TestAppContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

fn peeked(browser: &Browser, cx: &mut TestAppContext) -> TabId {
    let source = browser.new_tab(cx, "https://source.test/");
    browser.open_peek(cx, PEEK_URL, Some(source));
    browser
        .state()
        .shown_peek(browser.window.as_str())
        .expect("a peek")
        .tab_id
        .clone()
}

fn open_mac(cx: &mut TestAppContext) -> Browser {
    Browser::open_on(cx, ardia_state::platform::Platform::Mac)
}

#[gpui::test]
fn a_rebound_search_tabs_runs_on_its_new_keys_and_not_its_old_ones(cx: &mut TestAppContext) {
    let browser = open_mac(cx);
    rebound(&browser, cx, &[("searchTabs", Some("⇧⌘E"))]);
    browser.keys(cx, "cmd-shift-a");
    assert!(
        !search_tabs_open(&browser),
        "the old ⇧⌘A no longer opens it"
    );
    browser.keys(cx, "cmd-shift-e");
    assert!(search_tabs_open(&browser), "the new ⇧⌘E opens it");
}

#[gpui::test]
fn cmd_d_duplicates_once_bookmark_lets_it_go(cx: &mut TestAppContext) {
    let browser = open_mac(cx);
    rebound(
        &browser,
        cx,
        &[("bookmarkPage", None), ("duplicateTab", Some("⌘D"))],
    );
    let page = browser
        .state()
        .active_tab(browser.window.as_str())
        .expect("a page")
        .url
        .clone();
    let before = browser.tab_count();
    browser.keys(cx, "cmd-d");
    assert_eq!(browser.tab_count(), before + 1, "⌘D duplicates the tab");
    assert!(!bookmarked(&browser, &page), "⌘D bookmarks nothing");
}

#[gpui::test]
fn cmd_d_still_duplicates_after_reopening_from_saved_settings(cx: &mut TestAppContext) {
    let browser = open_mac(cx);
    rebound(
        &browser,
        cx,
        &[("bookmarkPage", None), ("duplicateTab", Some("⌘D"))],
    );
    let saved = browser.state().settings.shortcuts.clone();
    let browser = browser.reopened(cx);
    let shortcuts = &browser.state().settings.shortcuts;
    assert_eq!(
        shortcuts.get("bookmarkPage"),
        Some(&vec![String::new()]),
        "the cleared Bookmark stays cleared"
    );
    assert_eq!(
        shortcuts.get("duplicateTab"),
        saved.get("duplicateTab"),
        "Duplicate Tab keeps ⌘D"
    );
    assert_eq!(
        crate::keybindings::hint(&browser.state(), "bookmarkPage"),
        None,
        "no default key comes back to Bookmark"
    );
    let page = browser
        .state()
        .active_tab(browser.window.as_str())
        .expect("a page")
        .url
        .clone();
    let before = browser.tab_count();
    browser.keys(cx, "cmd-d");
    assert_eq!(
        browser.tab_count(),
        before + 1,
        "⌘D duplicates the tab after reopening"
    );
    assert!(
        !bookmarked(&browser, &page),
        "⌘D bookmarks nothing after reopening"
    );
}

#[gpui::test]
fn copy_url_copies_the_peek_from_the_chrome(cx: &mut TestAppContext) {
    let browser = open_mac(cx);
    peeked(&browser, cx);
    browser.open_peek_fully(cx);
    browser.keys(cx, "cmd-shift-c");
    assert_eq!(copied(cx).as_deref(), Some(PEEK_URL));
}

#[gpui::test]
fn copy_url_copies_the_peek_while_its_page_has_the_keyboard(cx: &mut TestAppContext) {
    let browser = open_mac(cx);
    let peek = peeked(&browser, cx);
    browser.host.set_native_views(
        peek.clone(),
        Some(ardia_engine::NativeViewHandle(
            std::ptr::NonNull::<u8>::dangling().as_ptr().cast(),
        )),
        None,
    );
    browser.redraw(cx);
    browser.open_peek_fully(cx);
    outlast_page_focus_wait(cx);
    frames(&browser, cx, 40);
    let page_focused = browser.update(cx, |view, window, cx| {
        view.natives
            .focus_handle(&peek, cx)
            .is_some_and(|handle| handle.is_focused(window))
    });
    assert!(page_focused, "the peek page has the keyboard");
    let before_page = |keys: &'static str| {
        cx.simulate_key_down_before_native_view(
            browser.handle.into(),
            gpui::KeyDownEvent {
                keystroke: gpui::Keystroke::parse(keys).unwrap(),
                is_held: false,
                prefer_character_input: false,
            },
        )
    };
    assert!(!before_page("cmd-c"), "the page can copy its selection");
    assert!(
        before_page("cmd-shift-c"),
        "a page that calls preventDefault() on keydown must never receive Copy URL"
    );
    cx.run_until_parked();
    assert_eq!(copied(cx).as_deref(), Some(PEEK_URL));
}
