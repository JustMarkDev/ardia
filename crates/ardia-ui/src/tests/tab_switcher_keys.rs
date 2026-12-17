use gpui::{TestAppContext, VisualTestContext, point, px};

use super::support::{AnyWindow, InWindow};
use crate::tests::support::Browser;

fn browser_with_tabs(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("tabSwitcherOrder", "inOrder"),
            from_sync: false,
        },
    );
    for i in 0..3 {
        browser.new_tab(cx, &format!("https://site{i}.example/"));
    }
    browser
}

fn open(browser: &Browser, cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    browser.keys(cx, "ctrl-tab");
    crate::sidebar::motion_clock::advance(
        crate::sidebar::tab_switcher::SHOW_AFTER + std::time::Duration::from_millis(20),
    );
    browser.redraw(cx);
    crate::sidebar::motion_clock::advance(std::time::Duration::from_secs(1));
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_some(),
        "the switcher shows"
    );
}

fn slot(browser: &Browser) -> usize {
    let active = browser.active();
    browser
        .state()
        .view_tabs(browser.window.as_str(), None)
        .iter()
        .position(|tab| tab.id == active)
        .expect("the active tab is in the strip")
}

fn picked_after(cx: &mut TestAppContext, keys: &str) -> usize {
    let browser = browser_with_tabs(cx);
    open(&browser, cx);
    if !keys.is_empty() {
        browser.keys(cx, keys);
    }
    browser.keys(cx, "enter");
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_none(),
        "Return picks and closes"
    );
    slot(&browser)
}

#[gpui::test]
fn the_arrow_keys_move_the_open_switchers_pick(cx: &mut TestAppContext) {
    let first = picked_after(cx, "");
    let moved = picked_after(cx, "right");
    assert_ne!(first, moved, "→ moves the pick before Return takes it");
    let back = picked_after(cx, "right left");
    assert_eq!(first, back, "← moves it back");
}

#[gpui::test]
fn the_preview_highlight_follows_mouse_moves_across_card_gaps(cx: &mut TestAppContext) {
    use crate::sidebar::tab_switcher::peek;

    let browser = browser_with_tabs(cx);
    open(&browser, cx);
    let panel = browser.drawn(cx, "tab-switcher");
    let current = || peek(browser.window.as_str()).expect("the switcher");
    let initial = current().index;
    let first = (initial + 1) % current().ids.len();
    let second = if first == 0 { 1 } else { first - 1 };
    let card_bounds = |cx: &mut TestAppContext, index: usize| {
        let id = current().ids[index].clone();
        browser.drawn(
            cx,
            Box::leak(format!("switcher-card:{id}").into_boxed_str()),
        )
    };
    let exposed_point = |cx: &mut TestAppContext, index: usize| {
        let b = card_bounds(cx, index);
        let focus = current().index;
        let x = if index > focus {
            b.right() - px(18.0)
        } else if index < focus {
            b.left() + px(18.0)
        } else {
            b.center().x
        };
        point(x, b.center().y)
    };
    let move_to = |cx: &mut TestAppContext, pos| {
        let mut visual = browser.visual(cx);
        visual.simulate_mouse_move(pos, None, gpui::Modifiers::control());
        visual.run_until_parked();
        browser.redraw(cx);
        settled_focus(&browser, cx, browser.window.as_str());
    };
    let first_pos = exposed_point(cx, first);
    move_to(cx, first_pos);
    assert_eq!(current().index, first);
    move_to(
        cx,
        point(panel.origin.x + px(4.0), panel.origin.y + px(4.0)),
    );
    assert_eq!(current().index, first);
    let second_pos = exposed_point(cx, second);
    move_to(cx, second_pos);
    assert_eq!(current().index, second);

    browser.keys(cx, "ctrl-right");
    browser.redraw(cx);
    settled_focus(&browser, cx, browser.window.as_str());
    assert_ne!(current().index, second);
    let second_again = exposed_point(cx, second);
    move_to(cx, point(second_again.x + px(1.0), second_again.y));
    assert_eq!(current().index, second);

    let expected = current().ids[second].clone();
    browser.keys(cx, "ctrl-enter");
    assert_eq!(browser.active(), expected);
}

#[gpui::test]
fn a_mouse_move_before_the_repaint_after_a_row_closes_picks_the_card_under_it(
    cx: &mut TestAppContext,
) {
    use crate::sidebar::tab_switcher::{move_focus, peek};

    let browser = browser_with_tabs(cx);
    open(&browser, cx);
    let window_key = browser.window.as_str().to_owned();
    let selected = || {
        let open = peek(&window_key).expect("the switcher");
        open.ids[open.index].clone()
    };
    let active = browser.active();
    let ids = peek(&window_key).expect("the switcher").ids;
    let closing = (0..ids.len().saturating_sub(2))
        .find(|&i| ids[i..i + 3].iter().all(|id| *id != active))
        .expect("three cards in a row that are not the active tab");
    let (closed, next, after) = (
        ids[closing].clone(),
        ids[closing + 1].clone(),
        ids[closing + 2].clone(),
    );
    let exposed_shoulder = |cx: &mut TestAppContext, id: &ardia_state::TabId, right_side: bool| {
        let b = browser.drawn(
            cx,
            Box::leak(format!("switcher-card:{id}").into_boxed_str()),
        );
        let x = if right_side {
            b.right() - px(42.0)
        } else {
            b.center().x
        };
        point(x, b.center().y)
    };
    let closed_at = exposed_shoulder(cx, &closed, false);
    let pointer = |position| {
        gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: gpui::Modifiers::control(),
        })
    };
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(closed_at, None, gpui::Modifiers::control());
    browser.redraw(cx);
    assert_eq!(selected(), closed);
    let closed_centered = exposed_shoulder(cx, &closed, false);
    let next_at = exposed_shoulder(cx, &next, true);

    let mut visual = browser.visual(cx);
    let (over_closed, over_next) = visual.update(|window, cx| {
        window.dispatch_keystroke(gpui::Keystroke::parse("ctrl-w").expect("a key"), cx);
        assert!(move_focus(&window_key, 1));
        window.dispatch_event(pointer(closed_centered), cx);
        let over_closed = selected();
        window.dispatch_event(pointer(next_at), cx);
        (over_closed, selected())
    });
    assert!(
        browser.state().tab(closed.as_str()).is_none(),
        "the row closed"
    );
    assert_eq!(
        over_closed, after,
        "the closed card's stale picture is ignored"
    );
    assert_eq!(over_next, next, "the card under the pointer is picked");

    browser.redraw(cx);
    browser.keys(cx, "ctrl-enter");
    assert_eq!(browser.active(), next);
}

#[gpui::test]
fn escape_or_a_click_outside_closes_the_switcher_without_switching(cx: &mut TestAppContext) {
    let browser = browser_with_tabs(cx);
    let before = browser.active();
    open(&browser, cx);
    browser.keys(cx, "escape");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "tab-switcher").is_none());
    assert_eq!(browser.active(), before);

    open(&browser, cx);
    let panel = browser.drawn(cx, "tab-switcher");
    let outside = point(panel.origin.x, panel.origin.y - px(40.));
    let mut visual = browser.visual(cx);
    visual.simulate_click(outside, gpui::Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_none(),
        "a click outside the panel closes it"
    );
    assert_eq!(browser.active(), before);
}

#[gpui::test]
fn releasing_control_takes_the_pick_even_while_an_unrelated_option_key_is_held(
    cx: &mut TestAppContext,
) {
    let browser = browser_with_tabs(cx);
    let before = browser.active();
    open(&browser, cx);
    let mut visual = browser.visual(cx);
    visual.simulate_modifiers_change(gpui::Modifiers {
        control: true,
        alt: true,
        ..gpui::Modifiers::none()
    });
    visual.run_until_parked();
    assert!(
        browser.bounds(cx, "tab-switcher").is_some(),
        "the switcher stays while ⌃ is held"
    );
    let mut visual = browser.visual(cx);
    visual.simulate_modifiers_change(gpui::Modifiers {
        alt: true,
        ..gpui::Modifiers::none()
    });
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_none(),
        "releasing ⌃ takes the pick and closes the switcher"
    );
    assert_ne!(browser.active(), before, "the picked tab is shown");
}

#[gpui::test]
fn an_option_switcher_binding_stays_open_until_option_is_released(cx: &mut TestAppContext) {
    let browser = browser_with_tabs(cx);
    browser.act(
        cx,
        ardia_state::Action::SetShortcut {
            id: ardia_state::ctrl_tab_keys::SWITCHER_FORWARD.to_owned(),
            shortcut: ardia_state::shortcuts::Shortcut::parse_glyphs("⌥K"),
        },
    );
    let before = browser.active();
    let is_open = || crate::sidebar::tab_switcher::is_open(browser.window.as_str());
    browser.keys(cx, "alt-k");
    assert!(is_open());

    let mut visual = browser.visual(cx);
    visual.simulate_modifiers_change(gpui::Modifiers {
        alt: true,
        control: true,
        ..gpui::Modifiers::none()
    });
    visual.run_until_parked();
    assert!(is_open());
    visual.simulate_modifiers_change(gpui::Modifiers {
        control: true,
        ..gpui::Modifiers::none()
    });
    visual.run_until_parked();
    assert!(!is_open());
    assert_ne!(browser.active(), before);
}

#[gpui::test]
fn a_mouse_switcher_shortcut_follows_the_mouse_chord_instead_of_the_keyboard_binding(
    cx: &mut TestAppContext,
) {
    let browser = browser_with_tabs(cx);
    let before = browser.active();
    let switch_by_mouse = |cx: &mut TestAppContext| {
        browser.update(cx, |_, window, cx| {
            let action = crate::keybindings::mouse_action_for(
                ardia_state::ctrl_tab_keys::SWITCHER_FORWARD,
                1 << 19,
            );
            window.dispatch_action(action, cx);
        });
    };
    switch_by_mouse(cx);
    let is_open = || crate::sidebar::tab_switcher::is_open(browser.window.as_str());
    assert!(is_open());

    let mut visual = browser.visual(cx);
    visual.simulate_modifiers_change(gpui::Modifiers {
        alt: true,
        ..gpui::Modifiers::none()
    });
    visual.run_until_parked();
    assert!(is_open());
    visual.simulate_modifiers_change(gpui::Modifiers::none());
    visual.run_until_parked();
    assert!(!is_open());
    assert_ne!(browser.active(), before);

    let before = browser.active();
    browser.visual(cx).deactivate_window();
    cx.run_until_parked();
    switch_by_mouse(cx);
    assert!(!is_open());
    assert_ne!(browser.active(), before);
}

fn bind_switcher(browser: &Browser, cx: &mut TestAppContext, forward: &str, backward: &str) {
    for (id, glyphs) in [
        ("tabSwitcher:forward", forward),
        ("tabSwitcher:backward", backward),
    ] {
        browser.act(
            cx,
            ardia_state::Action::SetShortcut {
                id: id.into(),
                shortcut: ardia_state::shortcuts::Shortcut::parse_glyphs(glyphs),
            },
        );
    }
    browser.redraw(cx);
}

fn option_held(visual: &mut VisualTestContext, held: bool) {
    visual.simulate_modifiers_change(gpui::Modifiers {
        alt: held,
        ..gpui::Modifiers::none()
    });
    visual.run_until_parked();
}

#[gpui::test]
fn a_switcher_bound_to_option_stays_up_while_option_is_held_and_commits_on_release(
    cx: &mut TestAppContext,
) {
    let browser = browser_with_tabs(cx);
    bind_switcher(&browser, cx, "⌥›", "›");
    let before = browser.active();
    let window = browser.window.as_str();
    let keys = if cx.read(crate::platform::current).is_mac() {
        "alt-$->›"
    } else {
        "alt-›"
    };

    browser.keys(cx, keys);
    assert!(
        crate::sidebar::tab_switcher::is_open(window),
        "⌥› opens the switcher"
    );
    let first = crate::sidebar::tab_switcher::peek(window)
        .expect("open")
        .index;

    let mut visual = browser.visual(cx);
    option_held(&mut visual, true);
    assert!(
        crate::sidebar::tab_switcher::is_open(window),
        "the switcher stays while ⌥ is held"
    );

    browser.keys(cx, keys);
    let second = crate::sidebar::tab_switcher::peek(window)
        .expect("still open")
        .index;
    assert_ne!(first, second, "a second ⌥› steps to the next tab");
    assert_eq!(
        browser.active(),
        before,
        "nothing is picked while ⌥ is held"
    );

    let mut visual = browser.visual(cx);
    option_held(&mut visual, false);
    browser.redraw(cx);
    assert!(
        !crate::sidebar::tab_switcher::is_open(window),
        "releasing ⌥ closes the switcher"
    );
    assert_ne!(browser.active(), before, "and takes the pick");
}

#[gpui::test]
fn a_plain_binding_gives_the_focused_page_first_refusal(cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let browser = browser_with_tabs(cx);
    bind_switcher(&browser, cx, "⌥›", "ß");
    cx.update(|app| {
        let context = gpui::KeyContext::parse(crate::keybindings::BROWSER_CONTEXT).unwrap();
        let keymap = app.key_bindings();
        let bindings = keymap.borrow();
        let match_for = |key| {
            bindings
                .bindings_for_input(
                    &[gpui::Keystroke::parse(key).unwrap()],
                    std::slice::from_ref(&context),
                )
                .0
                .into_iter()
                .next()
                .expect("a browser binding")
        };
        assert!(
            match_for("alt-s->ß")
                .action()
                .as_any()
                .is::<crate::keybindings::RunCommand>()
        );
        assert!(
            match_for("alt-$->›")
                .action()
                .as_any()
                .is::<crate::keybindings::RunReservedCommand>()
        );
    });
}

#[gpui::test]
fn an_exact_chord_wins_over_the_glyph_it_types(cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let browser = browser_with_tabs(cx);
    bind_switcher(&browser, cx, "⌥›", "⌥$");
    let window = browser.window.as_str();

    browser.keys(cx, "alt-$");
    let exact = crate::sidebar::tab_switcher::peek(window).expect("exact binding");
    browser.keys(cx, "escape");
    browser.keys(cx, "alt-$->›");
    let translated = crate::sidebar::tab_switcher::peek(window).expect("same exact binding");
    assert_eq!(translated.index, exact.index);
}

#[gpui::test]
fn an_uppercase_option_glyph_matches_its_normalized_binding(cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let browser = browser_with_tabs(cx);
    bind_switcher(&browser, cx, "⌥⇧Ø", "⌃⇧⇥");
    let window = browser.window.as_str();

    browser.keys(cx, "alt-shift-o->Ø");
    assert!(crate::sidebar::tab_switcher::is_open(window));
    assert!(browser.view(cx, |view| view.switcher_modifiers.option));
}

#[gpui::test]
fn a_shifted_glyph_matches_when_macos_folds_shift_into_punctuation(cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let browser = browser_with_tabs(cx);
    bind_switcher(&browser, cx, "⌥›", "⌥⇧‹");
    let window = browser.window.as_str();
    let key = gpui::Keystroke::parse("alt-#->‹").unwrap();

    cx.dispatch_keystroke(browser.handle.into(), key.clone());
    assert!(!crate::sidebar::tab_switcher::is_open(window));
    cx.dispatch_keystroke(
        browser.handle.into(),
        gpui::Keystroke {
            shift_consumed: true,
            ..key
        },
    );
    assert!(crate::sidebar::tab_switcher::is_open(window));
    assert!(browser.view(cx, |view| view.switcher_modifiers.option));
}

#[gpui::test]
fn a_switcher_bound_to_command_still_commits_when_command_goes_up_with_option_down(
    cx: &mut TestAppContext,
) {
    let browser = browser_with_tabs(cx);
    bind_switcher(&browser, cx, "⌘›", "⌘⇧›");
    let before = browser.active();
    let window = browser.window.as_str();

    browser.keys(cx, "cmd-›");
    assert!(
        crate::sidebar::tab_switcher::is_open(window),
        "⌘› opens the switcher"
    );

    let mut visual = browser.visual(cx);
    option_held(&mut visual, true);
    browser.redraw(cx);
    assert!(
        !crate::sidebar::tab_switcher::is_open(window),
        "⌥ doesn't hold a switcher that ⌘ opened: ⌘ is up, so it commits"
    );
    assert_ne!(browser.active(), before, "and takes the pick");
}

#[gpui::test]
fn with_control_held_escape_cancels_and_return_or_the_arrows_act(cx: &mut TestAppContext) {
    let browser = browser_with_tabs(cx);
    let before = browser.active();
    open(&browser, cx);
    browser.keys(cx, "ctrl-escape");
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_none(),
        "⌃Esc cancels while ⌃ is held"
    );
    assert_eq!(browser.active(), before, "⌃Esc doesn't switch");

    open(&browser, cx);
    browser.keys(cx, "ctrl-enter");
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_none(),
        "⌃Return takes the pick"
    );
    let first_pick = browser.active();
    assert_ne!(first_pick, before);

    let browser = browser_with_tabs(cx);
    open(&browser, cx);
    browser.keys(cx, "ctrl-right");
    browser.keys(cx, "ctrl-enter");
    let moved = slot(&browser);
    let browser = browser_with_tabs(cx);
    open(&browser, cx);
    browser.keys(cx, "ctrl-tab");
    browser.keys(cx, "ctrl-enter");
    assert_eq!(slot(&browser), moved, "⌃→ moves the pick like ⌃Tab again");
}

fn bar_field_focused(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser.update(cx, |view, window, cx| {
        gpui::Focusable::focus_handle(&view.panel.input, cx).is_focused(window)
    })
}

#[gpui::test]
fn from_a_focused_field_control_return_commits_and_control_escape_gives_the_field_back(
    cx: &mut TestAppContext,
) {
    let browser = browser_with_tabs(cx);
    let before = browser.active();
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "abc");
    assert!(
        bar_field_focused(&browser, cx),
        "the command bar has the keyboard"
    );
    open(&browser, cx);
    browser.keys(cx, "ctrl-escape");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "tab-switcher").is_none(), "⌃Esc cancels");
    assert_eq!(browser.active(), before, "⌃Esc doesn't switch");
    assert!(
        bar_field_focused(&browser, cx),
        "the field that had the keyboard gets it back"
    );

    open(&browser, cx);
    browser.keys(cx, "ctrl-enter");
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_none(),
        "⌃Return takes the pick"
    );
    assert_ne!(browser.active(), before, "the picked tab is shown");
    let navigated = browser
        .state()
        .tabs
        .values()
        .any(|tab| tab.url.contains("abc"));
    assert!(
        !navigated,
        "⌃Return goes to the switcher, not the field's submit"
    );
}

#[gpui::test]
fn a_browser_shortcut_on_control_return_doesnt_beat_the_open_switcher(cx: &mut TestAppContext) {
    let browser = browser_with_tabs(cx);
    cx.update(|cx| {
        cx.bind_keys([gpui::KeyBinding::new(
            "ctrl-enter",
            crate::keybindings::Dismiss,
            Some(crate::keybindings::BROWSER_CONTEXT),
        )])
    });
    let before = browser.active();
    open(&browser, cx);
    browser.keys(cx, "ctrl-enter");
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_none(),
        "⌃Return closes it"
    );
    assert_ne!(
        browser.active(),
        before,
        "⌃Return takes the pick instead of running the shortcut bound to it"
    );
}

#[gpui::test]
fn a_click_on_the_page_before_the_panel_is_drawn_cancels_the_switch(cx: &mut TestAppContext) {
    let browser = browser_with_tabs(cx);
    let before = browser.active();
    browser.host.set_native_views(
        before.clone(),
        Some(ardia_engine::NativeViewHandle(
            std::ptr::NonNull::<u8>::dangling().as_ptr().cast(),
        )),
        None,
    );
    browser.redraw(cx);
    let attached = browser.update(cx, |view, _, cx| {
        view.natives.focus_handle(&before, cx).is_some()
    });
    assert!(
        attached,
        "the page's native view is attached, so the press lands on it"
    );
    let page = browser.drawn(cx, "page");
    let key = browser.window.as_str().to_owned();
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_keystroke(gpui::Keystroke::parse("ctrl-tab").expect("a keystroke"), cx);
        assert!(
            crate::sidebar::tab_switcher::is_open(&key),
            "⌃Tab opened the switcher"
        );
        std::thread::sleep(
            crate::sidebar::tab_switcher::SHOW_AFTER + std::time::Duration::from_millis(20),
        );
        window.dispatch_event(
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                position: page.center(),
                modifiers: gpui::Modifiers::control(),
                button: gpui::MouseButton::Left,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
    });
    cx.run_until_parked();
    let mut visual = browser.visual(cx);
    visual.simulate_modifiers_change(gpui::Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-switcher").is_none(),
        "the press cancelled the switcher"
    );
    assert_eq!(
        browser.active(),
        before,
        "a press on the page before the panel is drawn cancels, so releasing ⌃ doesn't switch"
    );
}

#[gpui::test]
fn tab_switcher_pill_matches_active_card_width(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    for idx in 0..7 {
        browser.new_tab(cx, &format!("https://tab-{idx}.example/"));
    }
    browser.redraw(cx);

    let key = browser.window.as_str().to_owned();
    let active_before = browser.active();
    crate::sidebar::motion_clock::step_by_hand();
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_keystroke(gpui::Keystroke::parse("ctrl-tab").expect("keystroke"), cx);
    });
    assert!(crate::sidebar::tab_switcher::is_open(&key));
    crate::sidebar::motion_clock::advance(
        crate::sidebar::tab_switcher::SHOW_AFTER + std::time::Duration::from_millis(20),
    );
    for _ in 0..30 {
        crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(16));
        browser.redraw(cx);
    }
    let chosen = crate::sidebar::tab_switcher::peek(&key)
        .and_then(|open| open.chosen().cloned())
        .unwrap_or(active_before);
    let card_selector: &'static str = Box::leak(format!("switcher-card:{chosen}").into_boxed_str());
    let card = browser.drawn(cx, card_selector);
    let pill = browser.drawn(cx, "switcher-pill");
    assert!(
        (f32::from(pill.size.width) - f32::from(card.size.width)).abs() < 0.5,
        "pill width {:?} should match active card width {:?}",
        pill.size.width,
        card.size.width
    );
    assert!(
        (f32::from(pill.origin.x) - f32::from(card.origin.x)).abs() < 0.5,
        "pill origin {:?} should align with centered active card {:?}",
        pill.origin.x,
        card.origin.x
    );
    crate::sidebar::tab_switcher::cancel(&key);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn tab_switcher_background_follows_theme_and_becomes_liquid_glass_in_glass_mode(
    cx: &mut TestAppContext,
) {
    use super::support::MacGlass;
    use ardia_state::Action;
    use ardia_state::settings::SettingsPatch;

    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://a.example/");
    browser.new_tab(cx, "https://b.example/");
    let profile = browser
        .state()
        .profile_order
        .first()
        .cloned()
        .expect("default profile");
    let custom_theme: std::sync::Arc<ardia_theme::ProfileTheme> = std::sync::Arc::new(
        serde_json::from_value(serde_json::json!({
            "angle": 135,
            "grain": 1.0,
            "intensity": 0.7,
            "mode": "auto",
            "texture": "grain",
            "translucency": 1,
            "stops": [
                {"color": {"a": 1, "r": 0.48, "g": 0.14, "b": 0.62}, "x": 0.2, "y": 0.3},
                {"color": {"a": 1, "r": 0.24, "g": 0.12, "b": 0.46}, "x": 0.8, "y": 0.7}
            ]
        }))
        .expect("profile theme"),
    );
    browser.act(
        cx,
        Action::UpdateProfile {
            profile,
            patch: ardia_state::actions::ProfilePatch {
                theme: Some(Some(custom_theme)),
                ..Default::default()
            },
        },
    );
    browser.patch(cx, SettingsPatch::new().set("interfaceStyle", "classic"));
    let mut visual = browser.visual(cx);
    visual.composite_mac_glass(true);
    visual.set_composites_visual_effects(false);
    crate::look::note_liquid_glass_available(true);
    browser.redraw(cx);

    crate::sidebar::motion_clock::step_by_hand();
    let key = browser.window.as_str().to_owned();
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_keystroke(gpui::Keystroke::parse("ctrl-tab").expect("keystroke"), cx);
    });
    crate::sidebar::motion_clock::advance(
        crate::sidebar::tab_switcher::SHOW_AFTER + std::time::Duration::from_millis(20),
    );
    for _ in 0..30 {
        crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(16));
        browser.redraw(cx);
    }

    let panel = browser.drawn(cx, "tab-switcher");
    let (classic_glass_matches, themed_quad_matches, fallback_grain_sprites) =
        cx.in_window(browser.handle.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let scale = window.scale_factor();
            let scene = window.rendered_scene();
            let same_panel = |bounds: gpui::Bounds<gpui::ScaledPixels>| {
                (bounds.size.width.0 / scale - f32::from(panel.size.width)).abs() < 2.0
                    && (bounds.size.height.0 / scale - f32::from(panel.size.height)).abs() < 2.0
            };
            let glass_matches = scene
                .liquid_glass_regions
                .iter()
                .filter(|region| same_panel(region.bounds))
                .count();
            let themed_quads = scene
                .quads
                .iter()
                .filter(|quad| same_panel(quad.bounds))
                .filter(|quad| match quad.background.as_solid() {
                    None => true,
                    Some(solid) => {
                        let rgb = gpui::Rgba::from(solid);
                        (rgb.r - rgb.g).abs() > 0.05 || (rgb.b - rgb.g).abs() > 0.05
                    }
                })
                .count();
            let panel_min_quad_order = scene
                .quads
                .iter()
                .filter(|quad| same_panel(quad.bounds))
                .map(|quad| quad.order)
                .min()
                .unwrap_or(0);
            let grain_side = ardia_theme::GrainTexture::Grain.points() * scale;
            let grain_sprites = scene
                .polychrome_sprites
                .iter()
                .filter(|sprite| {
                    sprite.order > panel_min_quad_order
                        && (sprite.bounds.size.width.0 - grain_side).abs() < 1.0
                        && (sprite.bounds.size.height.0 - grain_side).abs() < 1.0
                        && sprite.bounds.origin.x.0 / scale >= f32::from(panel.origin.x) - 1.0
                        && sprite.bounds.origin.y.0 / scale >= f32::from(panel.origin.y) - 1.0
                        && (sprite.bounds.origin.x.0 + sprite.bounds.size.width.0) / scale
                            <= f32::from(panel.origin.x + panel.size.width) + 1.0
                        && (sprite.bounds.origin.y.0 + sprite.bounds.size.height.0) / scale
                            <= f32::from(panel.origin.y + panel.size.height) + 1.0
                })
                .count();
            (glass_matches, themed_quads, grain_sprites)
        });
    assert_eq!(
        classic_glass_matches, 0,
        "classic mode should use the theme background, not Liquid Glass"
    );
    assert!(
        themed_quad_matches > 0,
        "classic mode should paint themed gradient/color quads matching the profile theme"
    );
    assert!(
        fallback_grain_sprites > 0,
        "classic mode should paint tiled grain over the theme backdrop when visual effects are not composited"
    );

    browser.visual(cx).set_composites_visual_effects(true);
    let native_grain_regions = cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scene = window.rendered_scene();
        scene
            .visual_effect_regions
            .iter()
            .filter(|region| {
                (region.bounds.size.width.0 / scale - f32::from(panel.size.width)).abs() < 2.0
                    && (region.bounds.size.height.0 / scale - f32::from(panel.size.height)).abs()
                        < 2.0
                    && region
                        .layers
                        .as_ref()
                        .and_then(|layers| layers.grain)
                        .is_some_and(|grain| {
                            grain.intensity > 0.0 && grain.texture == gpui::GrainTexture::Grain
                        })
            })
            .count()
    });
    assert_eq!(
        native_grain_regions, 1,
        "classic mode should attach the theme grain layer to the native visual effect on macOS"
    );
    browser.visual(cx).set_composites_visual_effects(false);

    browser.patch(cx, SettingsPatch::new().set("interfaceStyle", "glass"));
    browser.redraw(cx);

    let glass_panel_regions = cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scene = window.rendered_scene();
        scene
            .liquid_glass_regions
            .iter()
            .filter(|region| {
                (region.bounds.size.width.0 / scale - f32::from(panel.size.width)).abs() < 2.0
                    && (region.bounds.size.height.0 / scale - f32::from(panel.size.height)).abs()
                        < 2.0
            })
            .count()
    });
    assert_eq!(
        glass_panel_regions, 1,
        "glass mode should render the switcher panel with Liquid Glass"
    );

    crate::sidebar::tab_switcher::cancel(&key);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn deck_wheel_scrolls_to_last_tab_and_does_not_snap_back_from_tail(cx: &mut TestAppContext) {
    use gpui::{Modifiers, ScrollDelta, ScrollEvent, TouchPhase, point, px};

    let browser = Browser::open(cx);
    for idx in 0..15 {
        browser.new_tab(cx, &format!("https://deck-wheel-{idx}.example/"));
    }
    browser.redraw(cx);

    crate::sidebar::motion_clock::step_by_hand();
    let key = browser.window.as_str().to_owned();
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_keystroke(gpui::Keystroke::parse("ctrl-tab").expect("keystroke"), cx);
    });
    crate::sidebar::motion_clock::advance(
        crate::sidebar::tab_switcher::SHOW_AFTER + std::time::Duration::from_millis(20),
    );
    browser.redraw(cx);

    let panel = browser.drawn(cx, "tab-switcher");
    let total = crate::sidebar::tab_switcher::peek(&key)
        .expect("open")
        .ids
        .len();
    assert_eq!(total, 16);

    let mut visual = browser.visual(cx);
    for _ in 0..20 {
        visual.simulate_event(ScrollEvent {
            position: panel.center(),
            delta: ScrollDelta::Pixels(point(px(-172.0), px(0.0))),
            modifiers: Modifiers::none(),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        visual.run_until_parked();
        browser.redraw(cx);
    }
    let at_tail = crate::sidebar::tab_switcher::peek(&key).expect("open");
    assert_eq!(
        at_tail.index,
        total - 1,
        "wheel scrubbing should reach the final tab in a 16-tab deck"
    );

    crate::sidebar::tab_switcher::move_focus(&key, 0);
    assert!(
        crate::sidebar::tab_switcher::peek(&key)
            .expect("open")
            .scrub_focus
            .is_none()
    );
    visual.simulate_event(ScrollEvent {
        position: panel.center(),
        delta: ScrollDelta::Pixels(point(px(172.0), px(0.0))),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    visual.run_until_parked();
    browser.redraw(cx);
    let stepped_back = crate::sidebar::tab_switcher::peek(&key).expect("open");
    assert_eq!(
        stepped_back.index,
        total - 2,
        "scrolling back from the tail should step by one instead of snapping to the old strip offset"
    );

    crate::sidebar::tab_switcher::cancel(&key);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn deck_wheel_reaches_cards_past_the_depth_window_when_the_old_strip_would_fit(
    cx: &mut TestAppContext,
) {
    use gpui::{Modifiers, ScrollDelta, ScrollEvent, TouchPhase, point, px};

    let browser = Browser::open(cx);
    for idx in 0..4 {
        browser.new_tab(cx, &format!("https://deck-five-{idx}.example/"));
    }
    browser.redraw(cx);

    crate::sidebar::motion_clock::step_by_hand();
    let key = browser.window.as_str().to_owned();
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_keystroke(gpui::Keystroke::parse("ctrl-tab").expect("keystroke"), cx);
    });
    crate::sidebar::motion_clock::advance(
        crate::sidebar::tab_switcher::SHOW_AFTER + std::time::Duration::from_millis(20),
    );
    browser.redraw(cx);

    let panel = browser.drawn(cx, "tab-switcher");
    let total = crate::sidebar::tab_switcher::peek(&key)
        .expect("open")
        .ids
        .len();
    assert_eq!(total, 5);
    assert!(crate::sidebar::tab_switcher::deck::hides_cards(total));

    let mut visual = browser.visual(cx);
    for direction in [-1.0f32, 1.0] {
        for _ in 0..12 {
            visual.simulate_event(ScrollEvent {
                position: panel.center(),
                delta: ScrollDelta::Pixels(point(px(172.0 * direction), px(0.0))),
                modifiers: Modifiers::none(),
                touch_phase: TouchPhase::Moved,
                ..ScrollEvent::default()
            });
            visual.run_until_parked();
            browser.redraw(cx);
        }
        let expected = if direction < 0.0 { total - 1 } else { 0 };
        assert_eq!(
            crate::sidebar::tab_switcher::peek(&key)
                .expect("open")
                .index,
            expected,
            "wheel scrubbing reaches every card in a five-tab deck"
        );
    }

    crate::sidebar::tab_switcher::cancel(&key);
    crate::sidebar::motion_clock::run_freely();
}

fn open_deck_by_hand(
    cx: &mut TestAppContext,
    prefix: &str,
    extra_tabs: usize,
) -> (Browser, String) {
    let browser = Browser::open(cx);
    for idx in 0..extra_tabs {
        browser.new_tab(cx, &format!("https://{prefix}-{idx}.example/"));
    }
    browser.redraw(cx);
    crate::sidebar::motion_clock::step_by_hand();
    let key = browser.window.as_str().to_owned();
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_keystroke(gpui::Keystroke::parse("ctrl-tab").expect("keystroke"), cx);
    });
    crate::sidebar::motion_clock::advance(
        crate::sidebar::tab_switcher::SHOW_AFTER + std::time::Duration::from_millis(20),
    );
    browser.redraw(cx);
    crate::sidebar::motion_clock::advance(std::time::Duration::from_secs(1));
    browser.redraw(cx);
    (browser, key)
}

fn deck_scroll(browser: &Browser, cx: &mut TestAppContext, delta: gpui::ScrollDelta) {
    let panel = browser.drawn(cx, "tab-switcher");
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_event(gpui::ScrollEvent {
        position: panel.center(),
        delta,
        modifiers: gpui::Modifiers::none(),
        touch_phase: gpui::TouchPhase::Moved,
        ..gpui::ScrollEvent::default()
    });
    visual.run_until_parked();
    browser.redraw(cx);
}

fn settled_focus(browser: &Browser, cx: &mut TestAppContext, key: &str) -> f32 {
    for _ in 0..30 {
        crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(16));
        browser.redraw(cx);
    }
    crate::sidebar::tab_switcher::motion::track(key)
        .expect("motion track")
        .focus
        .value as f32
}

#[gpui::test]
fn a_partial_trackpad_scrub_settles_the_deck_on_a_whole_card(cx: &mut TestAppContext) {
    let (browser, key) = open_deck_by_hand(cx, "deck-settle", 7);
    let before = crate::sidebar::tab_switcher::peek(&key)
        .expect("open")
        .index;
    let stride = crate::sidebar::tab_switcher::CARD + crate::sidebar::tab_switcher::GAP;
    deck_scroll(
        &browser,
        cx,
        gpui::ScrollDelta::Pixels(gpui::point(gpui::px(-0.3 * stride), gpui::px(0.0))),
    );
    let index = crate::sidebar::tab_switcher::peek(&key)
        .expect("open")
        .index;
    assert_eq!(index, before, "a third of a card keeps the pick");
    let focus = settled_focus(&browser, cx, &key);
    assert!(
        (focus - index as f32).abs() < 1e-3,
        "the deck rests centered on the pick, not between cards: {focus} vs {index}"
    );
    crate::sidebar::tab_switcher::cancel(&key);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn each_mouse_wheel_notch_steps_the_deck_by_one_card(cx: &mut TestAppContext) {
    let (browser, key) = open_deck_by_hand(cx, "deck-notch", 7);
    let before = crate::sidebar::tab_switcher::peek(&key)
        .expect("open")
        .index;
    deck_scroll(
        &browser,
        cx,
        gpui::ScrollDelta::Lines(gpui::point(0.0, -1.0)),
    );
    let after = crate::sidebar::tab_switcher::peek(&key)
        .expect("open")
        .index;
    assert_eq!(after, before + 1, "one notch moves the pick one card");
    let focus = settled_focus(&browser, cx, &key);
    assert!((focus - after as f32).abs() < 1e-3, "{focus} vs {after}");
    crate::sidebar::tab_switcher::cancel(&key);
    crate::sidebar::motion_clock::run_freely();
}

fn card_bounds_of(
    browser: &Browser,
    cx: &mut TestAppContext,
    key: &str,
    index: usize,
) -> gpui::Bounds<gpui::Pixels> {
    let id = crate::sidebar::tab_switcher::peek(key).expect("open").ids[index].clone();
    browser.drawn(
        cx,
        Box::leak(format!("switcher-card:{id}").into_boxed_str()),
    )
}

#[gpui::test]
fn hovering_a_shoulder_card_does_not_run_the_deck_away_under_a_still_pointer(
    cx: &mut TestAppContext,
) {
    let (browser, key) = open_deck_by_hand(cx, "deck-hover", 9);
    let start = crate::sidebar::tab_switcher::peek(&key)
        .expect("open")
        .index;
    let target = start + 1;
    let shoulder = card_bounds_of(&browser, cx, &key, target);
    let pointer = point(shoulder.right() - px(18.0), shoulder.center().y);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(pointer, None, gpui::Modifiers::control());
    visual.run_until_parked();
    browser.redraw(cx);
    assert_eq!(
        crate::sidebar::tab_switcher::peek(&key)
            .expect("open")
            .index,
        target,
        "hovering a shoulder card picks it"
    );
    for nudge in 1..=6 {
        crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(16 * nudge));
        browser.redraw(cx);
        let mut visual = browser.visual(cx);
        visual.simulate_mouse_move(
            point(pointer.x + px(nudge as f32), pointer.y),
            None,
            gpui::Modifiers::control(),
        );
        visual.run_until_parked();
        browser.redraw(cx);
    }
    settled_focus(&browser, cx, &key);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(
        point(pointer.x + px(7.0), pointer.y),
        None,
        gpui::Modifiers::control(),
    );
    visual.run_until_parked();
    browser.redraw(cx);
    assert_eq!(
        crate::sidebar::tab_switcher::peek(&key)
            .expect("open")
            .index,
        target,
        "a pointer that barely moved keeps the pick while the deck recenters under it"
    );
    crate::sidebar::tab_switcher::cancel(&key);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn pressing_a_receded_deck_card_with_assistive_technology_picks_that_card(cx: &mut TestAppContext) {
    use gpui::accesskit::{Action as A11yAction, Role};

    let (browser, key) = open_deck_by_hand(cx, "deck-press", 9);
    let open = crate::sidebar::tab_switcher::peek(&key).expect("open");
    let target = (open.index + 2).min(open.ids.len() - 1);
    assert_ne!(target, open.index);
    let wanted = open.ids[target].clone();
    let label = crate::window::chrome::display_title(
        browser.state().tab(wanted.as_str()).expect("the tab"),
    );
    let window: gpui::AnyWindowHandle = browser.handle.into();
    window.with_view(cx, |_, window, _| window.activate_a11y_for_tests());
    browser.redraw(cx);
    let node = window
        .with_view(cx, |_, window, _| window.a11y_tree_for_tests())
        .and_then(|update| {
            update
                .nodes
                .iter()
                .find(|(_, data)| data.role() == Role::Button && data.label() == Some(&label))
                .map(|(id, _)| *id)
        })
        .expect("the receded card is a button");
    window.with_view(cx, |_, window, cx| {
        window.perform_a11y_action_for_tests(node, A11yAction::Click, cx)
    });
    cx.run_until_parked();
    browser.redraw(cx);
    assert_eq!(
        browser.active(),
        wanted,
        "pressing a card two places out picks it, not the card drawn over its centre"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn deck_entrance_starts_when_the_panel_first_shows_at_the_chosen_card(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    for idx in 0..5 {
        browser.new_tab(cx, &format!("https://deck-entrance-{idx}.example/"));
    }
    browser.redraw(cx);

    crate::sidebar::motion_clock::step_by_hand();
    let key = browser.window.as_str().to_owned();
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_keystroke(gpui::Keystroke::parse("ctrl-tab").expect("keystroke"), cx);
    });
    crate::sidebar::tab_switcher::move_focus(&key, 1);
    crate::sidebar::tab_switcher::move_focus(&key, 1);
    crate::sidebar::motion_clock::advance(
        crate::sidebar::tab_switcher::SHOW_AFTER + std::time::Duration::from_millis(20),
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "tab-switcher").is_some());

    let index = crate::sidebar::tab_switcher::peek(&key)
        .expect("open")
        .index;
    let track = crate::sidebar::tab_switcher::motion::track(&key).expect("motion track");
    assert_eq!(
        track.focus.value, index as f64,
        "the deck appears on the chosen card instead of sweeping from the opening one"
    );
    assert!(
        track.open.value < 0.05,
        "the entrance starts on the first shown frame, got {}",
        track.open.value
    );

    crate::sidebar::tab_switcher::cancel(&key);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn closing_an_earlier_tab_after_wheel_scrub_clears_stale_scrub_focus(cx: &mut TestAppContext) {
    use gpui::{Modifiers, ScrollDelta, ScrollEvent, TouchPhase, point, px};

    let browser = Browser::open(cx);
    for idx in 0..10 {
        browser.new_tab(cx, &format!("https://scrub-close-{idx}.example/"));
    }
    browser.redraw(cx);

    crate::sidebar::motion_clock::step_by_hand();
    let key = browser.window.as_str().to_owned();
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_keystroke(gpui::Keystroke::parse("ctrl-tab").expect("keystroke"), cx);
    });
    crate::sidebar::motion_clock::advance(
        crate::sidebar::tab_switcher::SHOW_AFTER + std::time::Duration::from_millis(20),
    );
    browser.redraw(cx);

    let panel = browser.drawn(cx, "tab-switcher");
    let mut visual = browser.visual(cx);
    for _ in 0..4 {
        visual.simulate_event(ScrollEvent {
            position: panel.center(),
            delta: ScrollDelta::Pixels(point(px(-172.0), px(0.0))),
            modifiers: Modifiers::none(),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        visual.run_until_parked();
        browser.redraw(cx);
    }
    let before = crate::sidebar::tab_switcher::peek(&key).expect("open");
    assert!(before.scrub_focus.is_some());
    assert!(before.index >= 4);
    let earlier_tab = before.ids[0].clone();
    let chosen_tab = before.chosen().cloned().expect("chosen tab");

    browser.close_tabs(cx, vec![earlier_tab]);
    browser.redraw(cx);

    let after = crate::sidebar::tab_switcher::peek(&key).expect("open");
    assert_eq!(after.scrub_focus, None);
    assert_eq!(after.chosen(), Some(&chosen_tab));
    assert_eq!(after.index, before.index - 1);
    let drawn = crate::sidebar::tab_switcher::motion::track(&key)
        .expect("motion track")
        .focus
        .value;
    assert!(
        (drawn - after.index as f64).abs() < 0.01,
        "the drawn deck moves with the pick on the first frame after the close: {drawn} vs {}",
        after.index
    );

    let committed = crate::sidebar::tab_switcher::commit(&browser.state(), &key, None);
    assert_eq!(committed, Some(chosen_tab));
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn deck_cards_expose_pressable_button_nodes_in_accessibility_tree(cx: &mut TestAppContext) {
    use gpui::accesskit::{Action as A11yAction, Role};

    let browser = Browser::open(cx);
    for idx in 0..4 {
        browser.new_tab(cx, &format!("https://deck-a11y-{idx}.example/"));
    }
    browser.redraw(cx);

    crate::sidebar::motion_clock::step_by_hand();
    let key = browser.window.as_str().to_owned();
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.activate_a11y_for_tests();
        window.dispatch_keystroke(gpui::Keystroke::parse("ctrl-tab").expect("keystroke"), cx);
    });
    crate::sidebar::motion_clock::advance(
        crate::sidebar::tab_switcher::SHOW_AFTER + std::time::Duration::from_millis(20),
    );
    browser.redraw(cx);

    let tree = cx
        .in_window(browser.handle.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window.a11y_tree_for_tests()
        })
        .expect("a11y tree active");
    let chosen_id = crate::sidebar::tab_switcher::peek(&key)
        .and_then(|open| open.chosen().cloned())
        .expect("chosen tab");
    let state = browser.state();
    let expected_label =
        crate::window::chrome::display_title(state.tab(chosen_id.as_str()).expect("tab").as_ref());
    let found = tree.nodes.iter().any(|(_, data)| {
        data.role() == Role::Button
            && data.supports_action(A11yAction::Click)
            && data.label() == Some(expected_label.as_str())
    });
    assert!(
        found,
        "focused deck card should be exposed as a pressable a11y button with label {expected_label:?}"
    );

    crate::sidebar::tab_switcher::cancel(&key);
    crate::sidebar::motion_clock::run_freely();
}

#[test]
fn classic_all_black_theme_with_grain_preserves_black_theme_layer() {
    let custom = ardia_theme::CustomBackdrop {
        colors: vec![
            ardia_theme::RgbaColor::hex(0x000000),
            ardia_theme::RgbaColor::hex(0x000000),
        ],
        opacity: 0.9,
        base_alpha: 0.3,
        grain: 1.0,
        texture: ardia_theme::ThemeTexture::Grain,
        appearance: ardia_theme::ThemeMode::Dark,
        angle: 180.0,
    };
    let treatment = ardia_theme::WindowTreatment::custom(custom, true);
    let vibrancy = crate::primitives::theme_bridge::vibrancy_under(true);
    let with_mean =
        crate::primitives::theme_bridge::themed_fill(&treatment, [600.0, 240.0], vibrancy);
    let without_mean = crate::primitives::theme_bridge::themed_fill_without_grain(
        &treatment,
        [600.0, 240.0],
        vibrancy,
    );
    assert!(
        !without_mean.layers.is_empty(),
        "explicit black theme stop layer must be kept when omitting only mean grain"
    );
    assert_eq!(
        with_mean.layers.len(),
        without_mean.layers.len() + 1,
        "themed_fill_without_grain should drop only the synthetic mean-grain layer"
    );
}

#[gpui::test]
fn two_tab_deck_pill_aligns_with_selected_card(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://pair-second.example/");
    browser.redraw(cx);

    crate::sidebar::motion_clock::step_by_hand();
    let key = browser.window.as_str().to_owned();
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_keystroke(gpui::Keystroke::parse("ctrl-tab").expect("keystroke"), cx);
    });
    crate::sidebar::motion_clock::advance(
        crate::sidebar::tab_switcher::SHOW_AFTER + std::time::Duration::from_millis(20),
    );
    for _ in 0..30 {
        crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(16));
        browser.redraw(cx);
    }

    let chosen = crate::sidebar::tab_switcher::peek(&key)
        .and_then(|open| open.chosen().cloned())
        .expect("chosen tab");
    let card_selector: &'static str = Box::leak(format!("switcher-card:{chosen}").into_boxed_str());
    let card = browser.drawn(cx, card_selector);
    let pill = browser.drawn(cx, "switcher-pill");
    assert!(
        (f32::from(pill.origin.x) - f32::from(card.origin.x)).abs() < 0.5,
        "pair pill origin {:?} should align with selected card {:?}",
        pill.origin.x,
        card.origin.x
    );
    assert!(
        (f32::from(pill.size.width) - f32::from(card.size.width)).abs() < 0.5,
        "pair pill width {:?} should match selected card {:?}",
        pill.size.width,
        card.size.width
    );

    crate::sidebar::tab_switcher::cancel(&key);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn idle_pause_between_continuous_scrolls_discards_fractional_scrub(cx: &mut TestAppContext) {
    use gpui::{Modifiers, ScrollDelta, ScrollEvent, TouchPhase, point, px};

    let browser = Browser::open(cx);
    for idx in 0..7 {
        browser.new_tab(cx, &format!("https://wayland-scrub-{idx}.example/"));
    }
    browser.redraw(cx);

    crate::sidebar::motion_clock::step_by_hand();
    let key = browser.window.as_str().to_owned();
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_keystroke(gpui::Keystroke::parse("ctrl-tab").expect("keystroke"), cx);
    });
    crate::sidebar::motion_clock::advance(
        crate::sidebar::tab_switcher::SHOW_AFTER + std::time::Duration::from_millis(20),
    );
    browser.redraw(cx);

    let panel = browser.drawn(cx, "tab-switcher");
    let start_index = crate::sidebar::tab_switcher::peek(&key)
        .expect("open")
        .index;
    let mut visual = browser.visual(cx);
    visual.simulate_event(ScrollEvent {
        position: panel.center(),
        delta: ScrollDelta::Pixels(point(px(-69.0), px(0.0))),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    visual.run_until_parked();
    browser.redraw(cx);
    assert_eq!(
        crate::sidebar::tab_switcher::peek(&key)
            .expect("open")
            .index,
        start_index
    );

    crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(300));
    visual.simulate_event(ScrollEvent {
        position: panel.center(),
        delta: ScrollDelta::Pixels(point(px(-35.0), px(0.0))),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    visual.run_until_parked();
    browser.redraw(cx);
    assert_eq!(
        crate::sidebar::tab_switcher::peek(&key)
            .expect("open")
            .index,
        start_index,
        "a separate continuous gesture after idling must not carry over the old 0.4-card fractional scrub"
    );

    crate::sidebar::tab_switcher::cancel(&key);
    crate::sidebar::motion_clock::run_freely();
}
