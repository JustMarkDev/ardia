use ardia_state::platform::Platform;
use gpui::{AnyWindowHandle, TestAppContext};

use super::shortcut_rebinds::rebound;
use super::support::{Browser, chord, split_enter};
use crate::UiHost;
use crate::mock::MockUiHost;

fn use_field_keys_of(platform: Platform, cx: &mut TestAppContext) {
    cx.update(|cx| {
        crate::platform::set(platform, cx);
        if platform != Platform::current() {
            cx.clear_key_bindings();
            cx.bind_keys(crate::primitives::text_input::bindings_for(platform));
        }
    });
}

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str, keys: &str) {
    cx.simulate_input(window, text);
    cx.run_until_parked();
    cx.simulate_keystrokes(window, keys);
    cx.run_until_parked();
}

fn open_here(cx: &mut TestAppContext) -> Browser {
    Browser::open_on(cx, Platform::current())
}

fn bar_after(cx: &mut TestAppContext, platform: Platform, text: &str, keys: &str) -> Browser {
    let browser = open_here(cx);
    browser.keys(cx, "cmd-l");
    use_field_keys_of(platform, cx);
    press(cx, browser.handle.into(), text, keys);
    browser
}

fn active_url(browser: &Browser) -> String {
    let state = browser.state();
    let tab = state.active_tab(browser.window.as_str());
    tab.expect("an active tab").url.clone()
}

#[gpui::test]
fn ctrl_enter_in_the_command_bar_adds_www_and_com_on_every_os(cx: &mut TestAppContext) {
    for platform in Platform::ALL {
        let browser = bar_after(cx, platform, "apple", "ctrl-enter");
        assert_eq!(
            active_url(&browser),
            "https://www.apple.com",
            "{platform:?}"
        );
        assert_eq!(browser.tab_count(), 1, "{platform:?} stays in this tab");
    }
}

#[gpui::test]
fn ctrl_enter_on_a_full_address_opens_it_in_this_tab_on_every_os(cx: &mut TestAppContext) {
    for platform in Platform::ALL {
        let browser = bar_after(cx, platform, "enter-keys.test/page", "ctrl-enter");
        assert!(
            active_url(&browser).contains("enter-keys.test/page"),
            "{platform:?}: {}",
            active_url(&browser)
        );
        assert_eq!(browser.tab_count(), 1, "{platform:?} stays in this tab");
    }
}

#[gpui::test]
fn each_os_opens_a_typed_address_in_a_new_tab_from_the_command_bar(cx: &mut TestAppContext) {
    for platform in Platform::ALL {
        let keys = if platform.is_mac() {
            "cmd-enter"
        } else {
            "alt-enter"
        };
        let browser = bar_after(cx, platform, "enter-keys.test", keys);
        assert_eq!(browser.tab_count(), 2, "{platform:?}");
        assert!(
            active_url(&browser).contains("enter-keys.test"),
            "{platform:?} shows the new tab: {}",
            active_url(&browser)
        );
        assert!(browser.state().splits.is_empty(), "{platform:?}");
    }
}

#[gpui::test]
fn each_os_keeps_a_split_view_key_in_the_command_bar(cx: &mut TestAppContext) {
    for platform in Platform::ALL {
        let browser = bar_after(cx, platform, "enter-keys.test", split_enter(platform));
        assert_eq!(browser.state().splits.len(), 1, "{platform:?}");
    }
}

#[gpui::test]
fn ctrl_enter_in_little_ardia_adds_www_and_com_on_every_os(cx: &mut TestAppContext) {
    for platform in Platform::ALL {
        cx.update(|cx| crate::platform::set(Platform::current(), cx));
        let host = MockUiHost::fresh();
        let (window, tab) = super::little_ardia_counts::little_ardia(cx, &host, false);
        cx.simulate_keystrokes(window.into(), &chord("cmd-l"));
        cx.run_until_parked();
        use_field_keys_of(platform, cx);
        press(cx, window.into(), "apple", "ctrl-enter");
        let state = host.store().snapshot();
        let page = state.tab(tab.as_str()).expect("the Little Ardia page");
        assert_eq!(page.url, "https://www.apple.com", "{platform:?}");
    }
}

#[gpui::test]
fn a_persons_own_shortcut_beats_the_command_bar_enter_keys(cx: &mut TestAppContext) {
    for platform in [Platform::Linux, Platform::Windows] {
        for (glyphs, keys) in [("⌘↩", "ctrl-enter"), ("⌥↩", "alt-enter")] {
            let browser = open_here(cx);
            let page = active_url(&browser);
            rebound(&browser, cx, &[("duplicateTab", Some(glyphs))]);
            browser.keys(cx, "cmd-l");
            if keys == "ctrl-enter" {
                use_field_keys_of(platform, cx);
            } else {
                cx.update(|cx| crate::platform::set(platform, cx));
            }
            press(cx, browser.handle.into(), "apple", keys);
            assert_eq!(browser.tab_count(), 2, "{platform:?} {keys} duplicates");
            assert_eq!(active_url(&browser), page, "{platform:?} {keys}");
        }
    }
}
