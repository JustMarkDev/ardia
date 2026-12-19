use std::time::Duration;

use ardia_state::model::TabLayout;
use ardia_state::omnibox::Suggestion;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, NewTab, PageUpdate, TabId};
use gpui::{ClipboardItem, TestAppContext};

use super::support::{Browser, InWindow};
use crate::host::UiHost as _;

#[derive(Clone, Copy, Debug)]
enum Layout {
    Vertical,
    Horizontal,
}

fn browser(cx: &mut TestAppContext, layout: Layout, minimal: bool) -> Browser {
    let browser = Browser::open(cx);
    if matches!(layout, Layout::Horizontal) {
        browser.set_tab_layout(cx, TabLayout::Top);
    }
    browser.patch(cx, SettingsPatch::new().set("minimalismMode", minimal));
    browser.redraw(cx);
    browser
}

fn blank_tab(browser: &Browser, cx: &mut TestAppContext) -> TabId {
    let outcome = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab::default(),
        })
        .expect("a blank tab");
    cx.run_until_parked();
    let tab = outcome.tab.expect("a tab id");
    browser.activate_tab(cx, &tab);
    browser.redraw(cx);
    tab
}

const EXTENSION_NEW_TAB: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/newtab.html";

fn view_at(raw: usize) -> ardia_engine::NativeViewHandle {
    ardia_engine::NativeViewHandle(raw as *mut std::ffi::c_void)
}

fn extension_new_tab(browser: &Browser, cx: &mut TestAppContext) -> TabId {
    let tab = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab {
                url: Some(EXTENSION_NEW_TAB.to_owned()),
                ..NewTab::default()
            },
        })
        .expect("a new tab")
        .tab
        .expect("a tab id");
    browser.host.open_extension_new_tab_page_in(tab.clone());
    cx.run_until_parked();
    tab
}

fn extension_page(cx: &mut TestAppContext, layout: Layout) -> Browser {
    let browser = browser(cx, layout, false);
    browser
        .host
        .set_extension_new_tab_page(Some(EXTENSION_NEW_TAB.to_owned()));
    extension_new_tab(&browser, cx);
    browser.redraw(cx);
    browser
}

fn boxes(browser: &Browser, cx: &mut TestAppContext) -> (bool, bool) {
    browser.redraw(cx);
    (
        browser.bounds(cx, "ntp-bar").is_some(),
        browser.bounds(cx, "command-panel").is_some(),
    )
}

#[gpui::test]
fn an_extensions_new_tab_page_leaves_the_page_free_until_the_bar_is_clicked(
    cx: &mut TestAppContext,
) {
    for layout in [Layout::Vertical, Layout::Horizontal] {
        let browser = extension_page(cx, layout);
        let field = "url-field";
        assert!(
            browser.bounds(cx, "command-panel").is_none(),
            "{layout:?}: nothing covers the extension's page"
        );
        assert!(
            browser.bounds(cx, field).is_some(),
            "{layout:?}: the omnibar is still there"
        );
        assert!(
            browser.bounds(cx, "ntp-bar").is_none(),
            "{layout:?}: no centred New Tab hero sits over the page"
        );
        browser.typed(cx, "h");
        let (open, hero, placement, typed, searched) =
            browser.view(cx, |v| {
                (
                    v.panel.is_open(),
                    v.panel.is_hero(),
                    v.panel.placement.clone(),
                    v.panel.typed().to_owned(),
                    v.panel.result.items.iter().any(
                        |item| matches!(item, Suggestion::Search { query, .. } if query == "h"),
                    ),
                )
            });
        assert!(open && !hero, "{layout:?}: typing opens the top bar");
        assert_eq!(
            placement,
            ardia_state::windows::CommandBarPlacementState::Field
        );
        assert_eq!(typed, "h", "{layout:?}: the first key is kept");
        assert!(searched, "{layout:?}: the seeded character has suggestions");
        browser.keys(cx, "escape");
        browser.click(cx, field);
        let (open, hero, placement, typed) = browser.view(cx, |v| {
            (
                v.panel.is_open(),
                v.panel.is_hero(),
                v.panel.placement.clone(),
                v.panel.typed().to_owned(),
            )
        });
        assert!(open && !hero, "{layout:?}: the top bar, not the hero");
        assert_eq!(
            placement,
            ardia_state::windows::CommandBarPlacementState::Field,
            "{layout:?}: the bar sits in the omnibar"
        );
        assert_eq!(
            typed, "",
            "{layout:?}: the chrome-extension address isn't pre-filled"
        );
        browser.keys(cx, "escape");
        assert!(
            !browser.view(cx, |v| v.panel.is_open()),
            "{layout:?}: escape closes the bar"
        );
    }
}

#[gpui::test]
fn the_sidebar_address_hides_an_extensions_new_tab_page(cx: &mut TestAppContext) {
    let browser = browser(cx, Layout::Vertical, false);
    browser.patch(cx, SettingsPatch::new().set("addressBar", "sidebar"));
    browser
        .host
        .set_extension_new_tab_page(Some(EXTENSION_NEW_TAB.to_owned()));
    extension_new_tab(&browser, cx);
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "arc-address").is_some(),
        "the sidebar omnibar stays"
    );
    browser.typed(cx, "h");
    assert_eq!(
        browser.view(cx, |view| view.panel.typed().to_owned()),
        "h",
        "typing still opens the omnibar"
    );
    browser.keys(cx, "escape");
    browser.click(cx, "arc-address");
    assert_eq!(
        browser.view(cx, |view| view.panel.typed().to_owned()),
        "",
        "the sidebar field does not pre-fill the extension address"
    );
    browser.keys(cx, "escape");
    cx.write_to_clipboard(ClipboardItem::new_string(
        "https://example.com/from-clipboard".to_owned(),
    ));
    browser.keys(cx, "cmd-v");
    browser.redraw(cx);
    assert_eq!(
        browser.view(cx, |view| view.panel.typed().to_owned()),
        "https://example.com/from-clipboard",
        "pasting opens the sidebar omnibar"
    );
}

#[gpui::test]
fn a_typed_extension_address_stays_a_normal_page(cx: &mut TestAppContext) {
    let browser = browser(cx, Layout::Vertical, false);
    browser.new_tab(
        cx,
        "chrome-extension://abcdefghijklmnopabcdefghijklmnop/other.html",
    );
    browser.redraw(cx);
    browser.typed(cx, "h");
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "typing does not open the omnibar unless this is the extension's own new tab"
    );
    browser.click(cx, "url-field");
    assert_eq!(
        browser.view(cx, |view| view.panel.typed().to_owned()),
        "chrome-extension://abcdefghijklmnopabcdefghijklmnop/other.html",
        "a typed extension address is pre-filled like any other page"
    );
}

#[gpui::test]
fn a_direct_visit_to_the_override_address_shows_it_and_keeps_typing_on_the_page(
    cx: &mut TestAppContext,
) {
    let browser = browser(cx, Layout::Vertical, false);
    browser
        .host
        .set_extension_new_tab_page(Some(EXTENSION_NEW_TAB.to_owned()));
    browser.new_tab(cx, EXTENSION_NEW_TAB);
    browser.redraw(cx);
    browser.typed(cx, "h");
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "typing on a directly visited override address stays on the page"
    );
    cx.write_to_clipboard(ClipboardItem::new_string(
        "https://example.com/from-clipboard".to_owned(),
    ));
    browser.keys(cx, "cmd-v");
    browser.redraw(cx);
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "pasting on a directly visited override address stays on the page"
    );
    browser.click(cx, "url-field");
    assert_eq!(
        browser.view(cx, |view| view.panel.typed().to_owned()),
        EXTENSION_NEW_TAB,
        "a directly visited override address is shown like any other page"
    );
}

#[gpui::test]
fn retyping_the_override_address_hands_the_keyboard_to_the_page(cx: &mut TestAppContext) {
    let browser = browser(cx, Layout::Vertical, false);
    browser
        .host
        .set_extension_new_tab_page(Some(EXTENSION_NEW_TAB.to_owned()));
    let opened = extension_new_tab(&browser, cx);
    browser
        .host
        .set_native_views(opened.clone(), Some(view_at(0x4100_7500)), None);
    browser.redraw(cx);
    browser.typed(cx, EXTENSION_NEW_TAB);
    assert_eq!(
        browser.view(cx, |view| view.panel.typed().to_owned()),
        EXTENSION_NEW_TAB,
        "the extension's own new tab page sends typing to the omnibar"
    );
    browser.keys(cx, "enter");
    settle_page_focus(&browser, cx);
    assert_eq!(
        browser.active(),
        opened,
        "Enter loads the address in the same tab"
    );
    assert_eq!(
        browser
            .host
            .extension_new_tab_page(&browser.window, &opened),
        None,
        "retyping the override address makes it an ordinary page"
    );
    let (panel_open, root_focused, page_focused) = browser.update(cx, |view, window, cx| {
        (
            view.panel.is_open(),
            view.focus.is_focused(window),
            view.natives
                .focus_handle(&opened, cx)
                .is_some_and(|handle| handle.is_focused(window)),
        )
    });
    assert!(
        !panel_open && !root_focused && page_focused,
        "retyping the override address hands the keyboard to the page (root={root_focused} page={page_focused})"
    );
}

fn settle_page_focus(browser: &Browser, cx: &mut TestAppContext) {
    let frames = (crate::window::browser_window::PAGE_FOCUS_RETRY.as_micros()
        / Duration::from_micros(16_667).as_micros()) as usize
        + 3;
    for _ in 0..frames {
        cx.executor().advance_clock(Duration::from_micros(16_667));
        cx.in_window(browser.handle.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
        });
        cx.run_until_parked();
    }
}

#[gpui::test]
fn option_typed_characters_open_the_omnibar_on_an_extensions_new_tab_page(cx: &mut TestAppContext) {
    for (key, typed) in [("k", "˚"), ("2", "€"), ("l", "@"), ("5", "[")] {
        let browser = extension_page(cx, Layout::Vertical);
        cx.dispatch_keystroke(
            browser.handle.into(),
            gpui::Keystroke {
                key: key.into(),
                key_char: Some(typed.into()),
                modifiers: gpui::Modifiers {
                    alt: true,
                    ..gpui::Modifiers::default()
                },
                ..gpui::Keystroke::default()
            },
        );
        cx.run_until_parked();
        assert_eq!(
            browser.view(cx, |view| view.panel.typed().to_owned()),
            typed,
            "⌥{key} types {typed} into the omnibar"
        );
    }
    let browser = extension_page(cx, Layout::Vertical);
    for modifiers in [
        gpui::Modifiers {
            alt: true,
            control: true,
            ..gpui::Modifiers::default()
        },
        gpui::Modifiers {
            alt: true,
            platform: true,
            ..gpui::Modifiers::default()
        },
    ] {
        cx.dispatch_keystroke(
            browser.handle.into(),
            gpui::Keystroke {
                key: "k".into(),
                key_char: Some("˚".into()),
                modifiers,
                ..gpui::Keystroke::default()
            },
        );
        cx.run_until_parked();
        assert!(
            !browser.view(cx, |view| view.panel.is_open()),
            "a shortcut chord with ⌥ does not type into the omnibar ({modifiers:?})"
        );
    }
}

#[gpui::test]
fn an_option_character_does_not_open_the_omnibar_over_the_tab_switcher(cx: &mut TestAppContext) {
    let browser = extension_page(cx, Layout::Vertical);
    browser.act(
        cx,
        Action::SetShortcut {
            id: ardia_state::ctrl_tab_keys::SWITCHER_FORWARD.to_owned(),
            shortcut: ardia_state::shortcuts::Shortcut::parse_glyphs("⌥K"),
        },
    );
    browser.keys(cx, "alt-k");
    assert!(crate::sidebar::tab_switcher::is_open(
        browser.window.as_str()
    ));
    cx.dispatch_keystroke(
        browser.handle.into(),
        gpui::Keystroke {
            key: "j".into(),
            key_char: Some("∆".into()),
            modifiers: gpui::Modifiers {
                alt: true,
                ..gpui::Modifiers::default()
            },
            ..gpui::Keystroke::default()
        },
    );
    cx.run_until_parked();
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "an unbound ⌥ character stays out of the omnibar while the switcher is open"
    );
}

#[gpui::test]
fn clicking_into_an_extensions_new_tab_split_pane_keeps_the_keyboard_there(
    cx: &mut TestAppContext,
) {
    let browser = browser(cx, Layout::Vertical, false);
    browser
        .host
        .set_extension_new_tab_page(Some(EXTENSION_NEW_TAB.to_owned()));
    let home = extension_new_tab(&browser, cx);
    let article = browser.new_tab(cx, "https://example.com/article");
    browser.split_tabs(
        cx,
        vec![article.clone(), home.clone()],
        ardia_state::model::Orientation::Horizontal,
    );
    browser.activate_tab(cx, &article);
    browser
        .host
        .set_native_views(article.clone(), Some(view_at(0x4100_7600)), None);
    browser
        .host
        .set_native_views(home.clone(), Some(view_at(0x4100_7700)), None);
    browser.redraw(cx);
    assert_eq!(browser.active(), article);
    let clicked = browser.update(cx, |view, window, cx| view.natives.focus(&home, window, cx));
    assert!(clicked, "the click focuses the extension page's view");
    cx.run_until_parked();
    browser.redraw(cx);
    settle_page_focus(&browser, cx);
    let (page_focused, root_focused, waiting) = browser.update(cx, |view, window, cx| {
        (
            view.natives
                .focus_handle(&home, cx)
                .is_some_and(|handle| handle.is_focused(window)),
            view.focus.is_focused(window),
            view.waits_for_page_focus(),
        )
    });
    assert_eq!(browser.active(), home, "the clicked pane becomes active");
    assert!(
        page_focused && !root_focused && !waiting,
        "the clicked field keeps the keyboard (page={page_focused} root={root_focused} waiting={waiting})"
    );

    for url in ["https://example.com/next", EXTENSION_NEW_TAB] {
        browser.update_page(
            cx,
            &home,
            PageUpdate {
                url: Some(url.to_owned()),
                ..PageUpdate::default()
            },
        );
        browser.redraw(cx);
    }
    let parked = browser.update(cx, |view, window, _cx| view.focus.is_focused(window));
    assert!(
        parked,
        "Back to the extension page after leaving it parks the keyboard again"
    );
    browser.typed(cx, "h");
    assert_eq!(
        browser.view(cx, |view| view.panel.typed().to_owned()),
        "h",
        "the first key after Back opens the omnibar"
    );
}

#[gpui::test]
fn closing_an_article_restores_typing_on_an_extensions_new_tab_page(cx: &mut TestAppContext) {
    let browser = browser(cx, Layout::Vertical, false);
    browser
        .host
        .set_extension_new_tab_page(Some(EXTENSION_NEW_TAB.to_owned()));
    let new_tab = extension_new_tab(&browser, cx);
    browser
        .host
        .set_native_views(new_tab.clone(), Some(view_at(0x4100_7100)), None);
    let article = browser.new_tab(cx, "https://example.com/article");
    browser
        .host
        .set_native_views(article.clone(), Some(view_at(0x4100_7200)), None);
    browser.redraw(cx);
    let article_focused = browser.update(cx, |view, window, cx| {
        view.natives.focus(&article, window, cx)
    });
    assert!(article_focused, "the article holds the keyboard before ⌘W");
    browser.keys(cx, "cmd-w");
    assert_eq!(browser.active(), new_tab);
    let (root_focused, native_focused, waiting) = browser.update(cx, |view, window, cx| {
        (
            view.focus.is_focused(window),
            view.natives.holds_focus(window, cx),
            view.waits_for_page_focus(),
        )
    });
    assert!(
        root_focused && !waiting,
        "closing the article returns the keyboard to Ardia (native={native_focused})"
    );
    browser.typed(cx, "h");
    assert_eq!(
        browser.view(cx, |view| view.panel.typed().to_owned()),
        "h",
        "the first key after closing the article opens the omnibar"
    );
}

#[gpui::test]
fn back_and_forward_between_an_article_and_an_extensions_new_tab_page_keep_the_keyboard(
    cx: &mut TestAppContext,
) {
    let browser = browser(cx, Layout::Vertical, false);
    browser
        .host
        .set_extension_new_tab_page(Some(EXTENSION_NEW_TAB.to_owned()));
    let tab = browser.new_tab(cx, "https://example.com/article");
    browser.host.open_extension_new_tab_page_in(tab.clone());
    browser
        .host
        .set_native_views(tab.clone(), Some(view_at(0x4100_7300)), None);
    browser.redraw(cx);
    let article_focused = browser.update(cx, |view, window, cx| {
        let focused = view.natives.focus(&tab, window, cx);
        view.pane_focused(tab.clone(), window, cx);
        focused
    });
    assert!(article_focused, "the article starts with the keyboard");
    browser.update_page(
        cx,
        &tab,
        PageUpdate {
            url: Some(EXTENSION_NEW_TAB.to_owned()),
            ..PageUpdate::default()
        },
    );
    browser.redraw(cx);
    let parked = browser.update(cx, |view, window, _cx| {
        view.focus.is_focused(window) && !view.waits_for_page_focus()
    });
    assert!(parked, "Back parks the keyboard on Ardia");
    browser.typed(cx, "h");
    assert_eq!(
        browser.view(cx, |view| view.panel.typed().to_owned()),
        "h",
        "the first key after Back opens the omnibar"
    );
    browser.keys(cx, "escape");
    browser.update_page(
        cx,
        &tab,
        PageUpdate {
            url: Some("https://example.com/article".to_owned()),
            ..PageUpdate::default()
        },
    );
    browser.redraw(cx);
    let page_focused = browser.update(cx, |view, window, cx| {
        view.natives
            .focus_handle(&tab, cx)
            .is_some_and(|handle| handle.is_focused(window))
    });
    assert!(
        page_focused,
        "leaving the extension page returns the keyboard to the article"
    );
    browser.typed(cx, "h");
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "typing on the article does not open the omnibar"
    );
}

#[gpui::test]
fn a_pending_page_focus_cannot_steal_the_keyboard_back_from_an_extensions_new_tab_page(
    cx: &mut TestAppContext,
) {
    let browser = browser(cx, Layout::Vertical, false);
    browser
        .host
        .set_extension_new_tab_page(Some(EXTENSION_NEW_TAB.to_owned()));
    let tab = browser.new_tab(cx, "https://example.com/article");
    browser.host.open_extension_new_tab_page_in(tab.clone());
    browser.redraw(cx);
    assert!(
        browser.view(cx, |view| view.waits_for_page_focus()),
        "the article waits for its view before taking the keyboard"
    );
    browser.update_page(
        cx,
        &tab,
        PageUpdate {
            url: Some(EXTENSION_NEW_TAB.to_owned()),
            ..PageUpdate::default()
        },
    );
    browser.redraw(cx);
    browser
        .host
        .set_native_views(tab.clone(), Some(view_at(0x4100_7400)), None);
    browser.redraw(cx);
    let retry = (crate::window::browser_window::PAGE_FOCUS_RETRY.as_micros()
        / Duration::from_micros(16_667).as_micros()) as usize
        + 3;
    for _ in 0..retry {
        cx.executor().advance_clock(Duration::from_micros(16_667));
        cx.in_window(browser.handle.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
        });
        cx.run_until_parked();
    }
    let (parked, waiting, page_focused) = browser.update(cx, |view, window, cx| {
        (
            view.focus.is_focused(window),
            view.waits_for_page_focus(),
            view.natives
                .focus_handle(&tab, cx)
                .is_some_and(|handle| handle.is_focused(window)),
        )
    });
    assert!(
        parked && !waiting && !page_focused,
        "the extension page keeps the keyboard after its view arrives (waiting={waiting} page={page_focused})"
    );
}

#[gpui::test]
fn function_keys_and_an_open_peek_do_not_type_into_the_omnibar(cx: &mut TestAppContext) {
    let browser = extension_page(cx, Layout::Vertical);
    cx.dispatch_keystroke(
        browser.handle.into(),
        gpui::Keystroke {
            key: "f5".into(),
            key_char: Some("h".into()),
            modifiers: gpui::Modifiers {
                function: true,
                ..gpui::Modifiers::default()
            },
            ..gpui::Keystroke::default()
        },
    );
    cx.run_until_parked();
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "a function key does not open the omnibar"
    );
    browser.open_peek(cx, "https://peek.example", Some(browser.active()));
    browser.redraw(cx);
    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    browser.typed(cx, "h");
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "an open peek keeps the first key"
    );
    browser.act(
        cx,
        Action::ClosePeek {
            window: browser.window.clone(),
        },
    );
    browser.redraw(cx);
    browser.typed(cx, "h");
    assert_eq!(
        browser.view(cx, |view| view.panel.typed().to_owned()),
        "h",
        "closing the peek restores typing on the extension page"
    );
}

#[gpui::test]
fn pasting_opens_the_bar_on_an_extensions_new_tab_page(cx: &mut TestAppContext) {
    for layout in [Layout::Vertical, Layout::Horizontal] {
        let browser = extension_page(cx, layout);
        cx.write_to_clipboard(ClipboardItem::new_string(
            "  https://exa\nmple.com/a\n".to_owned(),
        ));
        browser.keys(cx, "cmd-v");
        browser.redraw(cx);
        let (open, hero, placement, typed) = browser.view(cx, |v| {
            (
                v.panel.is_open(),
                v.panel.is_hero(),
                v.panel.placement.clone(),
                v.panel.typed().to_owned(),
            )
        });
        assert!(open && !hero, "{layout:?}: pasting opens the top bar");
        assert_eq!(
            placement,
            ardia_state::windows::CommandBarPlacementState::Field
        );
        assert_eq!(
            typed, "https://example.com/a",
            "{layout:?}: the pasted link is folded like a paste inside the bar"
        );
        browser.keys(cx, "escape");
        cx.write_to_clipboard(ClipboardItem::new_string("ardia.dev".to_owned()));
        browser.keys(cx, "cmd-shift-v");
        browser.redraw(cx);
        assert_eq!(
            browser.view(cx, |view| view.panel.typed().to_owned()),
            "ardia.dev",
            "{layout:?}: paste and match style opens the bar too"
        );
        browser.keys(cx, "escape");
    }
}

#[gpui::test]
fn an_empty_clipboard_and_the_wrong_platform_chord_do_not_open_the_bar(cx: &mut TestAppContext) {
    let browser = extension_page(cx, Layout::Vertical);
    cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
    browser.keys(cx, "cmd-v");
    browser.redraw(cx);
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "an empty clipboard does not open the omnibar"
    );
    cx.write_to_clipboard(ClipboardItem::new_string(" \n\t ".to_owned()));
    browser.keys(cx, "cmd-v");
    browser.redraw(cx);
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "a clipboard of only whitespace does not open the omnibar"
    );
    cx.write_to_clipboard(ClipboardItem::new_string(
        "https://example.com/from-clipboard".to_owned(),
    ));
    let modifiers = if cx.read(crate::platform::current).is_mac() {
        gpui::Modifiers {
            control: true,
            ..gpui::Modifiers::default()
        }
    } else {
        gpui::Modifiers {
            platform: true,
            ..gpui::Modifiers::default()
        }
    };
    cx.dispatch_keystroke(
        browser.handle.into(),
        gpui::Keystroke {
            key: "v".into(),
            modifiers,
            ..gpui::Keystroke::default()
        },
    );
    cx.run_until_parked();
    browser.redraw(cx);
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "the other platform's paste chord does not open the omnibar"
    );
}

fn slow_clipboard(cx: &mut TestAppContext) -> impl Fn(&str) + use<> {
    type Answers =
        std::rc::Rc<std::cell::RefCell<Vec<futures::channel::oneshot::Sender<Option<String>>>>>;
    let answers: Answers = Default::default();
    let pending = answers.clone();
    cx.update(|cx| {
        cx.set_global(crate::primitives::text_input::EngineClipboard(
            std::rc::Rc::new(move || {
                let (send, receive) = futures::channel::oneshot::channel();
                pending.borrow_mut().push(send);
                futures::FutureExt::boxed_local(async move { receive.await.ok().flatten() })
            }),
        ))
    });
    move |text: &str| {
        let send = answers.borrow_mut().remove(0);
        send.send(Some(text.to_owned())).ok();
    }
}

#[gpui::test]
fn enter_pressed_before_a_slow_paste_answers_goes_to_the_pasted_address(cx: &mut TestAppContext) {
    let answer = slow_clipboard(cx);
    let browser = extension_page(cx, Layout::Vertical);
    let tab = browser.active();
    browser.keys(cx, "cmd-v");
    browser.keys(cx, "enter");
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "the bar waits for the clipboard"
    );
    answer("https://example.com/quick");
    cx.run_until_parked();
    browser.redraw(cx);
    let url = browser
        .state()
        .tab(tab.as_str())
        .map(|tab| tab.url.clone())
        .unwrap_or_default();
    assert!(
        url.contains("example.com/quick"),
        "Enter pressed while the paste was on its way goes to the pasted address, got {url}"
    );
}

#[gpui::test]
fn a_slow_paste_the_person_moved_on_from_never_opens_the_bar(cx: &mut TestAppContext) {
    let answer = slow_clipboard(cx);
    let browser = extension_page(cx, Layout::Vertical);
    browser.keys(cx, "cmd-v");
    browser.typed(cx, "h");
    assert_eq!(
        browser.view(cx, |view| view.panel.typed().to_owned()),
        "h",
        "typing opens the bar while the paste waits"
    );
    browser.keys(cx, "escape");
    browser.redraw(cx);
    answer("https://example.com/superseded");
    cx.run_until_parked();
    browser.redraw(cx);
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "a paste superseded by typing and Escape does not reopen the bar"
    );
    browser.keys(cx, "cmd-v");
    browser.keys(cx, "escape");
    answer("https://example.com/cancelled");
    cx.run_until_parked();
    browser.redraw(cx);
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "Escape before the clipboard answers cancels the paste"
    );
}

#[gpui::test]
fn a_shortcut_pressed_while_a_slow_paste_waits_cancels_it(cx: &mut TestAppContext) {
    let answer = slow_clipboard(cx);
    let browser = extension_page(cx, Layout::Vertical);
    let tab = browser.active();
    browser.keys(cx, "cmd-v");
    browser.keys(cx, "enter");
    browser.keys(cx, "cmd-s");
    answer("https://example.com/after-a-shortcut");
    cx.run_until_parked();
    browser.redraw(cx);
    let url = browser
        .state()
        .tab(tab.as_str())
        .map(|tab| tab.url.clone())
        .unwrap_or_default();
    assert!(
        !browser.view(cx, |view| view.panel.is_open()) && !url.contains("after-a-shortcut"),
        "a bound shortcut between the paste and its answer cancels the paste and its held Enter, got {url}"
    );
}

#[gpui::test]
fn a_late_clipboard_answer_pastes_only_into_the_tab_it_was_pressed_on(cx: &mut TestAppContext) {
    let answer = slow_clipboard(cx);
    let browser = extension_page(cx, Layout::Vertical);
    browser.keys(cx, "cmd-v");
    extension_new_tab(&browser, cx);
    browser.redraw(cx);
    answer("https://example.com/meant-for-the-first-tab");
    cx.run_until_parked();
    browser.redraw(cx);
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "a paste answered after the tab changed opens nothing on the new tab"
    );
    browser.keys(cx, "cmd-v");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    answer("https://example.com/second");
    cx.run_until_parked();
    browser.redraw(cx);
    assert_eq!(
        browser.view(cx, |view| view.panel.typed().to_owned()),
        "https://example.com/second",
        "a slow paste answered on the tab it was pressed on still opens the omnibar"
    );
}

#[test]
fn only_each_platforms_paste_chords_open_the_bar() {
    use crate::window::extension_new_tab_keys::paste_extension_key_on;
    use ardia_state::shortcuts::Platform;
    let opens = |platform: Platform, keys: &'static str| {
        let keystroke = gpui::Keystroke::parse(keys).expect("keystroke");
        paste_extension_key_on(platform, &keystroke)
    };
    for keys in ["cmd-v", "cmd-shift-v", "cmd-alt-shift-v"] {
        assert!(opens(Platform::Mac, keys), "{keys} pastes on macOS");
    }
    for keys in [
        "ctrl-v",
        "ctrl-shift-v",
        "cmd-alt-v",
        "ctrl-cmd-v",
        "alt-v",
        "v",
        "fn-cmd-v",
        "cmd-c",
    ] {
        assert!(!opens(Platform::Mac, keys), "{keys} stays put on macOS");
    }
    for platform in [Platform::Windows, Platform::Linux] {
        for keys in ["ctrl-v", "ctrl-shift-v"] {
            assert!(opens(platform, keys), "{keys} pastes on {platform:?}");
        }
        for keys in [
            "cmd-v",
            "cmd-shift-v",
            "ctrl-alt-v",
            "ctrl-cmd-v",
            "alt-v",
            "v",
            "fn-ctrl-v",
            "ctrl-c",
        ] {
            assert!(!opens(platform, keys), "{keys} stays put on {platform:?}");
        }
    }
}

#[gpui::test]
fn pasting_on_a_normal_page_does_not_open_the_bar(cx: &mut TestAppContext) {
    let browser = browser(cx, Layout::Vertical, false);
    browser.new_tab(cx, "https://example.com/article");
    browser.redraw(cx);
    cx.write_to_clipboard(ClipboardItem::new_string(
        "https://example.com/from-clipboard".to_owned(),
    ));
    browser.keys(cx, "cmd-v");
    browser.redraw(cx);
    assert!(
        !browser.view(cx, |view| view.panel.is_open()),
        "pasting on a normal page stays on the page"
    );
}

#[gpui::test]
fn minimalism_never_shows_the_new_tab_hero_over_an_empty_card(cx: &mut TestAppContext) {
    for layout in [Layout::Vertical, Layout::Horizontal] {
        let browser = browser(cx, layout, true);
        let empty = blank_tab(&browser, cx);
        assert!(
            browser
                .state()
                .tab(empty.as_str())
                .is_some_and(|t| browser.state().hidden_empty_card(t)),
            "{layout:?}: the blank tab is an empty card while minimalism is on"
        );
        let (hero, _) = boxes(&browser, cx);
        assert!(
            !hero,
            "{layout:?}: an empty card shows no search box of its own, as in the old app's EmptyCard"
        );
        assert_eq!(
            crate::omnibox::hero::hero_shown(&browser.state(), browser.window.as_str()),
            None,
            "{layout:?}: no hero is armed behind an empty card"
        );
    }
}

#[gpui::test]
fn minimalism_command_t_shows_one_search_box(cx: &mut TestAppContext) {
    for layout in [Layout::Vertical, Layout::Horizontal] {
        let browser = browser(cx, layout, true);
        blank_tab(&browser, cx);
        browser.keys(cx, "escape");
        browser.keys(cx, "cmd-t");
        let (hero, bar) = boxes(&browser, cx);
        assert!(
            bar,
            "{layout:?}: ⌘T opens the command bar while minimalism is on"
        );
        assert!(
            !hero,
            "{layout:?}: ⌘T shows one search box, never the command bar over a hero box"
        );
        assert_eq!(
            crate::omnibox::hero::hero_shown(&browser.state(), browser.window.as_str()),
            None,
            "{layout:?}: no hero waits behind the bar to come back"
        );
        let state = browser.state();
        let target = browser.view(cx, |view| view.panel.new_tab.clone());
        assert_eq!(
            target,
            Some(ardia_state::windows::NewTabTarget::Into(browser.active())),
            "{layout:?}: the bar opens into the empty card, as the old app's barTarget does"
        );
        assert!(
            state
                .active_tab(browser.window.as_str())
                .is_some_and(|t| state.hidden_empty_card(t)),
            "{layout:?}: no new tab until a result is picked"
        );
    }
}

#[gpui::test]
fn minimalism_command_t_over_a_page_opens_only_the_bar(cx: &mut TestAppContext) {
    for layout in [Layout::Vertical, Layout::Horizontal] {
        let browser = browser(cx, layout, true);
        let count = browser.tab_count();
        browser.keys(cx, "cmd-t");
        let (hero, bar) = boxes(&browser, cx);
        assert!(bar && !hero, "{layout:?}: one search box over the page");
        assert_eq!(browser.tab_count(), count, "{layout:?}: no tab opens yet");
    }
}

#[gpui::test]
fn without_minimalism_command_t_opens_the_new_tab_page_and_focuses_its_box(
    cx: &mut TestAppContext,
) {
    for layout in [Layout::Vertical, Layout::Horizontal] {
        let browser = browser(cx, layout, false);
        let count = browser.tab_count();
        browser.keys(cx, "cmd-t");
        let (hero, _) = boxes(&browser, cx);
        assert_eq!(browser.tab_count(), count + 1, "{layout:?}: ⌘T opens a tab");
        assert!(hero, "{layout:?}: the new tab page shows its own box");
        assert!(
            browser.view(cx, |v| v.panel.is_open() && v.panel.is_hero()),
            "{layout:?}: ⌘T focuses that box instead of opening the bar over it"
        );
    }
}

#[gpui::test]
fn minimalism_keeps_a_new_tab_blank_after_the_engine_reports_its_page(cx: &mut TestAppContext) {
    for layout in [Layout::Vertical, Layout::Horizontal] {
        let browser = browser(cx, layout, true);
        let blank = blank_tab(&browser, cx);
        browser.update_page(
            cx,
            &blank,
            ardia_state::PageUpdate {
                url: Some(String::new()),
                ..ardia_state::PageUpdate::default()
            },
        );
        assert!(
            browser
                .state()
                .tab(blank.as_str())
                .is_some_and(|t| t.page.has_page()),
            "{layout:?}: the engine has a page for the blank tab"
        );
        browser.keys(cx, "escape");
        let (hero, _) = boxes(&browser, cx);
        assert!(
            !hero,
            "{layout:?}: a tab with no address stays a blank card, as the old TabPane's emptyCard"
        );
        browser.keys(cx, "cmd-t");
        let (hero, bar) = boxes(&browser, cx);
        assert!(bar && !hero, "{layout:?}: ⌘T shows the bar alone");
    }
}

#[gpui::test]
fn minimalism_command_l_on_a_new_tab_page_opens_the_full_centred_bar(cx: &mut TestAppContext) {
    for layout in [Layout::Vertical, Layout::Horizontal] {
        let browser = browser(cx, layout, true);
        let blank = blank_tab(&browser, cx);
        browser.update_page(
            cx,
            &blank,
            ardia_state::PageUpdate {
                url: Some(String::new()),
                ..ardia_state::PageUpdate::default()
            },
        );
        browser.keys(cx, "escape");
        for key in ["cmd-l", "cmd-t"] {
            browser.keys(cx, key);
            browser.redraw(cx);
            let (open, hero, variant, placement) = browser.view(cx, |v| {
                (
                    v.panel.is_open(),
                    v.panel.is_hero(),
                    v.panel.variant,
                    v.panel.placement.clone(),
                )
            });
            assert!(
                open && !hero,
                "{layout:?} {key}: the command bar, not the new tab page's box"
            );
            assert_eq!(
                placement,
                ardia_state::windows::CommandBarPlacementState::Centred,
                "{layout:?} {key}: centred near the top, as the old app's centredNoField"
            );
            assert_ne!(
                variant,
                crate::omnibox::frame::Variant::Hero,
                "{layout:?} {key}"
            );
            assert!(
                browser.bounds(cx, "ntp-bar").is_none(),
                "{layout:?} {key}: no hero box under it"
            );
            browser.keys(cx, "escape");
        }
    }
}

#[gpui::test]
fn a_file_dropped_on_the_new_tab_command_bar_opens_in_its_empty_card(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("ardia-ui-bar-drop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pdf = std::fs::canonicalize(&dir).unwrap().join("Bar notes.pdf");
    std::fs::write(&pdf, b"dropped").unwrap();
    let url =
        ardia_state::omnibox::local_file::local_file_url_of_path(pdf.to_str().unwrap()).unwrap();
    for layout in [Layout::Vertical, Layout::Horizontal] {
        let browser = browser(cx, layout, true);
        blank_tab(&browser, cx);
        browser.keys(cx, "escape");
        browser.keys(cx, "cmd-t");
        let (hero, bar) = boxes(&browser, cx);
        assert!(bar && !hero, "{layout:?}: one command bar, no hero box");
        let card = browser.active();
        assert_eq!(
            browser.view(cx, |view| view.panel.new_tab.clone()),
            Some(ardia_state::windows::NewTabTarget::Into(card.clone())),
            "{layout:?}: the bar opens into the empty card"
        );
        let panel = browser.drawn(cx, "command-panel");
        browser.host.take_calls();
        let mut visual = browser.visual(cx);
        visual.simulate_event(gpui::FileDropEvent::Entered {
            position: panel.center(),
            paths: gpui::ExternalPaths(smallvec::smallvec![pdf.clone()]),
        });
        visual.simulate_event(gpui::FileDropEvent::Pending {
            position: panel.center(),
        });
        visual.simulate_event(gpui::FileDropEvent::Submit {
            position: panel.center(),
        });
        visual.run_until_parked();
        let navigations: Vec<(TabId, String)> = browser
            .host
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                crate::mock::HostCall::Navigate { tab, input, .. } => Some((tab, input)),
                _ => None,
            })
            .collect();
        assert_eq!(
            navigations,
            vec![(card, url.clone())],
            "{layout:?}: the dropped file opens in the empty card"
        );
        assert!(
            !browser.view(cx, |view| view.panel.is_open()),
            "{layout:?}: the bar closes once the file opens"
        );
        assert!(
            !browser
                .state()
                .window(browser.window.as_str())
                .is_some_and(|w| w.chrome.command_bar.open),
            "{layout:?}: the window's command bar state closes too"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
