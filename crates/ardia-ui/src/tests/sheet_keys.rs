use std::sync::Arc;

use ardia_state::ProfileId;
use ardia_state::windows::WindowKind;
use gpui::{AnyWindowHandle, TestAppContext, VisualTestContext, WindowHandle};

use super::support::Browser;
use crate::mock::MockUiHost;
use crate::msg::Msg;
use crate::profiles::layer::PeopleMsg;
use crate::settings::SettingsWindowView;
use crate::{UiHost, bind_global_keybindings, open_settings_window};

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, key: &'static str) {
    let keystroke = gpui::Keystroke::parse(key).expect("a key");
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    visual.simulate_event(gpui::KeyUpEvent { keystroke });
    visual.run_until_parked();
}

fn ring(cx: &mut TestAppContext, window: AnyWindowHandle) -> Option<gpui::Bounds<gpui::Pixels>> {
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.run_until_parked();
    visual.debug_bounds("focus-ring")
}

fn open_settings(
    cx: &mut TestAppContext,
    host: &Arc<MockUiHost>,
) -> WindowHandle<SettingsWindowView> {
    cx.update(bind_global_keybindings);
    host.open_window(WindowKind::Main, Some("https://example.com"));
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    cx.run_until_parked();
    handle
}

fn open_kept_site(
    cx: &mut TestAppContext,
    host: &Arc<MockUiHost>,
) -> WindowHandle<SettingsWindowView> {
    let handle = open_settings(cx, host);
    handle
        .update(cx, |view, window, cx| view.open_kept_site_sheet(window, cx))
        .expect("open");
    cx.run_until_parked();
    handle
}

fn site_sheet_open(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>) -> bool {
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    visual.debug_bounds("kept-site-field").is_some()
}

fn kept(host: &Arc<MockUiHost>) -> Vec<String> {
    host.store().snapshot().settings.keep_active_sites.clone()
}

#[gpui::test]
fn tab_reaches_a_settings_sheets_buttons_and_space_presses_the_focused_one(
    cx: &mut TestAppContext,
) {
    let host = MockUiHost::fresh();
    let handle = open_kept_site(cx, &host);
    let window: AnyWindowHandle = handle.into();
    cx.simulate_input(window, "youtube.com");
    assert!(
        ring(cx, window).is_none(),
        "the field has the keyboard, no button ring yet"
    );
    cx.simulate_keystrokes(window, "tab");
    let on_cancel = ring(cx, window).expect("Tab puts a focus ring on Cancel");
    cx.simulate_keystrokes(window, "tab");
    let on_add = ring(cx, window).expect("a second Tab moves the ring to Add");
    assert!(
        on_add.origin.x > on_cancel.origin.x,
        "Add sits right of Cancel"
    );
    cx.simulate_keystrokes(window, "shift-tab");
    assert_eq!(
        ring(cx, window),
        Some(on_cancel),
        "Shift-Tab goes back to Cancel"
    );
    cx.simulate_keystrokes(window, "tab");
    press(cx, window, "space");
    assert_eq!(
        kept(&host),
        vec!["youtube.com".to_owned()],
        "Space pressed Add"
    );
    assert!(!site_sheet_open(cx, handle));
}

#[gpui::test]
fn tab_stays_inside_a_settings_sheet_and_return_presses_the_focused_button(
    cx: &mut TestAppContext,
) {
    let host = MockUiHost::fresh();
    let handle = open_kept_site(cx, &host);
    let window: AnyWindowHandle = handle.into();
    cx.simulate_keystrokes(window, "tab tab");
    assert!(
        ring(cx, window).is_none(),
        "Add is off while the field is empty, so the second Tab wraps back to the field"
    );
    cx.simulate_input(window, "news.example");
    cx.simulate_keystrokes(window, "tab");
    assert!(ring(cx, window).is_some());
    press(cx, window, "enter");
    assert!(
        kept(&host).is_empty(),
        "Return pressed Cancel, not the sheet's Add"
    );
    assert!(!site_sheet_open(cx, handle));
}

#[gpui::test]
fn escape_dismisses_a_dialog_when_its_focus_is_lost(cx: &mut TestAppContext) {
    use std::{cell::Cell, rc::Rc};

    use crate::look::Look;
    use crate::primitives::{sheets::Dialog, tokens::SheetSize};

    struct OpenDialog(Rc<Cell<bool>>);

    impl gpui::Render for OpenDialog {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let look = Look::new(
                &crate::mock::fresh_state(),
                "w",
                gpui::WindowAppearance::Light,
            );
            let dismissed = self.0.clone();
            Dialog::new("escape-without-focus", SheetSize::M, &look.p)
                .on_dismiss(move |_, _| dismissed.set(true))
        }
    }

    let dismissed = Rc::new(Cell::new(false));
    let (_, cx) = cx.add_window_view(|_, _| OpenDialog(dismissed.clone()));
    cx.run_until_parked();
    cx.update(|window, cx| {
        assert!(window.focused(cx).is_some());
        window.blur(cx);
        assert!(window.focused(cx).is_none());
    });
    cx.simulate_keystrokes("escape");
    assert!(dismissed.get());
}

#[gpui::test]
fn shift_tab_from_a_profile_sheets_field_wraps_to_its_last_button(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let id = ProfileId::default_profile();
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::People(PeopleMsg::Rename(id.clone())), window, cx)
        })
        .expect("the window is open");
    cx.run_until_parked();
    let window: AnyWindowHandle = browser.handle.into();
    browser.typed(cx, "Home");
    browser.keys(cx, "shift-tab");
    assert!(ring(cx, window).is_some(), "Shift-Tab lands on Rename");
    press(cx, window, "space");
    assert_eq!(
        browser.state().profile(id.as_str()).map(|p| p.name.clone()),
        Some("Home".to_owned())
    );
}

#[gpui::test]
fn tab_then_space_cancels_a_profile_sheet(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let id = ProfileId::default_profile();
    let before = browser.state().profile(id.as_str()).map(|p| p.name.clone());
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::People(PeopleMsg::Rename(id.clone())), window, cx)
        })
        .expect("the window is open");
    cx.run_until_parked();
    let window: AnyWindowHandle = browser.handle.into();
    browser.typed(cx, "Work");
    browser.keys(cx, "tab");
    assert!(ring(cx, window).is_some(), "Tab lands on Cancel");
    press(cx, window, "space");
    let layer = browser.view(cx, |view| view.people.clone());
    assert!(!layer.read_with(cx, |layer, _| layer.is_open()));
    assert_eq!(
        browser.state().profile(id.as_str()).map(|p| p.name.clone()),
        before
    );
}

#[gpui::test]
fn escape_closes_a_profile_sheet_while_one_of_its_buttons_has_the_keyboard(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let id = ProfileId::default_profile();
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::People(PeopleMsg::Rename(id.clone())), window, cx)
        })
        .expect("the window is open");
    cx.run_until_parked();
    let window: AnyWindowHandle = browser.handle.into();
    browser.keys(cx, "tab");
    assert!(ring(cx, window).is_some(), "Tab lands on Cancel");
    browser.keys(cx, "escape");
    let layer = browser.view(cx, |view| view.people.clone());
    assert!(
        !layer.read_with(cx, |layer, _| layer.is_open()),
        "Escape closes the sheet even though the field no longer has the keyboard"
    );
}

#[gpui::test]
fn shift_space_on_a_focused_button_presses_nothing(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let id = ProfileId::default_profile();
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::People(PeopleMsg::Rename(id.clone())), window, cx)
        })
        .expect("the window is open");
    cx.run_until_parked();
    let window: AnyWindowHandle = browser.handle.into();
    browser.keys(cx, "tab");
    press(cx, window, "shift-space");
    let layer = browser.view(cx, |view| view.people.clone());
    assert!(
        layer.read_with(cx, |layer, _| layer.is_open()),
        "Shift-Space isn't a press"
    );
}

#[gpui::test]
fn tab_reaches_every_control_in_historys_clear_dialog(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.open_history_by_keyboard(cx);
    browser.redraw(cx);
    browser.click(cx, "history-clear-data");
    assert!(browser.bounds(cx, "clear-data-dialog").is_some());
    let window: AnyWindowHandle = browser.handle.into();
    let mut stops: Vec<(i32, i32)> = Vec::new();
    for _ in 0..8 {
        browser.keys(cx, "tab");
        if let Some(b) = ring(cx, window) {
            let at = (f32::from(b.origin.x) as i32, f32::from(b.origin.y) as i32);
            if !stops.contains(&at) {
                stops.push(at);
            }
        }
    }
    assert_eq!(
        stops.len(),
        5,
        "the range menu, both checkboxes, Cancel and Clear Data each take the keyboard: {stops:?}"
    );
}

#[gpui::test]
fn escape_closes_historys_clear_dialog_while_it_has_the_keyboard(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.open_history_by_keyboard(cx);
    browser.redraw(cx);
    let window: AnyWindowHandle = browser.handle.into();
    for tabs in [0, 1] {
        browser.click(cx, "history-clear-data");
        assert!(browser.bounds(cx, "clear-data-dialog").is_some());
        for _ in 0..tabs {
            browser.keys(cx, "tab");
        }
        if tabs > 0 {
            assert!(ring(cx, window).is_some(), "Tab lands inside the dialog");
        }
        browser.keys(cx, "escape");
        browser.redraw(cx);
        assert!(
            browser.bounds(cx, "clear-data-dialog").is_none(),
            "Escape closes the dialog after {tabs} Tab presses"
        );
        assert!(
            browser.bounds(cx, "history-clear-data").is_some(),
            "History itself stays open"
        );
    }
}

#[gpui::test]
fn closing_a_profile_sheet_gives_the_keyboard_back_to_the_window(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    cx.run_until_parked();
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(
                Msg::People(PeopleMsg::Rename(ProfileId::default_profile())),
                window,
                cx,
            )
        })
        .expect("the window is open");
    cx.run_until_parked();
    browser.keys(cx, "escape");
    browser.redraw(cx);
    let back = browser
        .handle
        .update(cx, |view, window, _| view.focus.is_focused(window))
        .expect("the window is open");
    assert!(back, "focus returns to the window that opened the sheet");
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn delete_profile_starts_on_cancel_and_escape_cancels_even_after_tab(cx: &mut TestAppContext) {
    cx.update(crate::alert::install_prompt_builder);
    let handle = open_settings(cx, &MockUiHost::fresh());
    let window = handle.into();
    for (tab, key, deleted) in [
        (false, "enter", false),
        (true, "escape", false),
        (true, "enter", true),
    ] {
        let mut answer = handle
            .update(cx, |_, window, cx| {
                crate::prompt_confirmation(
                    window,
                    cx,
                    &crate::settings::delete_profile_question("Debug"),
                )
            })
            .expect("settings open");
        let cancel = ring(cx, window).expect("Cancel starts focused");
        if tab {
            cx.simulate_keystrokes(window, "tab");
            assert!(ring(cx, window).expect("Delete is focused").left() > cancel.left());
        }
        press(cx, window, key);
        assert_eq!(answer.try_recv(), Ok(Some(deleted)));
    }
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn cancelling_delete_profile_does_not_click_the_settings_behind_it(cx: &mut TestAppContext) {
    cx.update(crate::alert::install_prompt_builder);
    let handle = open_settings(cx, &MockUiHost::fresh());
    let mut answer = handle
        .update(cx, |_, window, cx| {
            crate::prompt_confirmation(
                window,
                cx,
                &crate::settings::delete_profile_question("Debug"),
            )
        })
        .expect("settings open");
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let tabs = visual.debug_bounds("settings-pane:Tabs").expect("Tabs");
    visual.simulate_click(tabs.center(), gpui::Modifiers::none());
    visual.run_until_parked();
    assert_eq!(answer.try_recv(), Ok(Some(false)));
    assert_eq!(
        handle
            .read_with(cx, |view, _| view.pane())
            .expect("settings open"),
        crate::settings::rows::Pane::General
    );
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn the_browser_delete_profile_prompt_preserves_the_cancel_index(cx: &mut TestAppContext) {
    cx.update(crate::alert::install_prompt_builder);
    let browser = Browser::open(cx);
    let mut answer = browser
        .handle
        .update(cx, |_, window, cx| {
            let question = crate::settings::delete_profile_question("Debug");
            crate::host::confirmation_prompt(
                question.destructive,
                &question.message,
                &question.confirm,
                "Cancel",
            )
            .show(window, cx, &question.title)
        })
        .expect("browser open");
    cx.run_until_parked();
    assert!(browser.bounds(cx, "prompt-detail").is_some());
    press(cx, browser.handle.into(), "escape");
    assert_eq!(answer.try_recv(), Ok(Some(1)));
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn delete_profile_translates_the_question_around_the_profile_name(cx: &mut TestAppContext) {
    cx.update(crate::alert::install_prompt_builder);
    use crate::i18n::{Locale, with_locale};

    let handle = open_settings(cx, &MockUiHost::fresh());
    with_locale(Locale::SimplifiedChinese, || {
        let question = crate::settings::delete_profile_question("Debug {name}");
        assert_eq!(question.title, "要删除“Debug {name}”吗？");
        let mut answer = handle
            .update(cx, |_, window, cx| {
                crate::prompt_confirmation(window, cx, &question)
            })
            .expect("settings open");
        let mut visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        assert!(visual.debug_bounds("prompt-detail").is_some());
        press(cx, handle.into(), "enter");
        assert_eq!(answer.try_recv(), Ok(Some(false)));
    });
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn linux_prompts_keep_the_callers_indices_and_actions_above_long_text(cx: &mut TestAppContext) {
    use gpui::{PromptButton, PromptLevel};

    cx.update(crate::alert::install_prompt_builder);
    let browser = Browser::open(cx);
    let window = browser.handle.into();
    let mut visual = VisualTestContext::from_window(window, cx);
    let mut answer = visual.update(|window, cx| {
        window.prompt(
            PromptLevel::Warning,
            "Allow this app to control Ardia?",
            Some(&"A long description of the application.\n".repeat(80)),
            &[
                PromptButton::new("Allow Once"),
                PromptButton::new("Allow for 30 Minutes"),
                PromptButton::new("Always Allow"),
                PromptButton::cancel("Don't Allow"),
            ],
            cx,
        )
    });
    visual.run_until_parked();
    let title = visual.debug_bounds("prompt-title").expect("title");
    let detail = visual
        .debug_bounds("prompt-detail")
        .expect("scrolling detail");
    let first = visual.debug_bounds("prompt-action-3").expect("Don't Allow");
    let last = visual
        .debug_bounds("prompt-action-2")
        .expect("Always Allow");
    let line = crate::scale::px(crate::primitives::tokens::line_height::title());
    assert!(
        title.size.height >= line && title.bottom() < detail.top(),
        "{title:?} {line:?}"
    );
    assert!(detail.bottom() < first.top() && first.bottom() < last.top());
    visual.update(|window, _| assert!(last.bottom() < window.viewport_size().height));
    press(cx, window, "enter");
    assert_eq!(answer.try_recv(), Ok(Some(3)));

    let mut answer = browser
        .handle
        .update(cx, |_, window, cx| {
            window.prompt(
                PromptLevel::Critical,
                "Couldn’t clear data",
                None,
                &["OK"],
                cx,
            )
        })
        .expect("browser open");
    cx.run_until_parked();
    press(cx, window, "escape");
    assert_eq!(answer.try_recv(), Ok(Some(0)));
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn enter_keeps_both_profiles_on_an_import_conflict(cx: &mut TestAppContext) {
    cx.update(crate::alert::install_prompt_builder);
    let browser = Browser::open(cx);
    let window = browser.handle.into();
    let mut visual = VisualTestContext::from_window(window, cx);
    let mut reply = visual.update(|window, cx| {
        crate::host::confirmation_prompt(
            true,
            "Import this data as a new profile to avoid data loss.",
            "Replace this profile",
            "Import as new profile",
        )
        .show(window, cx, "Import as new profile?")
    });
    visual.run_until_parked();
    let new = visual.debug_bounds("prompt-action-1").expect("new");
    let replace = visual.debug_bounds("prompt-action-0").expect("replace");
    assert!(new.right() < replace.left() && new.top() == replace.top());
    press(cx, window, "enter");
    assert_eq!(reply.try_recv(), Ok(Some(1)));
}
