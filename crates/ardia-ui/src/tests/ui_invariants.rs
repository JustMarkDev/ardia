use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ardia_state::TabId;
use ardia_state::actions::Action;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use gpui::{
    Context, Focusable, IntoElement, Modifiers, MouseButton, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div, prelude::*, px,
};

use super::support::{Browser, SteppedClock};
use crate::host::UiHost;
use crate::keybindings::{command_bindings, fixed_bindings};
use crate::look::{Look, Palette};
use crate::primitives::controls::{
    Checkbox, IconButton, PillButton, PopUp, PushButton, StepperButton, TextButton, Toggle,
};
use crate::primitives::icons::Icon;
use crate::settings::rows::Pane;
use crate::settings::subpages::Detail;
use crate::settings::{SettingsDestination, SettingsWindowView};
use crate::sidebar::dock_drag;
use crate::{BrowserWindowView, OpenWindowTarget, open_browser_window, open_settings_window};

fn dark_palette() -> Palette {
    let state = ardia_state::BrowserState::from_session(
        ardia_state::persistence::session::SessionData::fresh(
            ardia_state::persistence::session::LoadOptions::default(),
        ),
        0,
    );
    Look::new(&state, "missing", gpui::WindowAppearance::Dark).p
}

struct DisabledButtonsHost {
    parent_left: Arc<AtomicUsize>,
    parent_right: Arc<AtomicUsize>,
    parent_middle: Arc<AtomicUsize>,
    child_click: Arc<AtomicUsize>,
    child_right: Arc<AtomicUsize>,
}

impl Render for DisabledButtonsHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let p = dark_palette();
        let pl = Arc::clone(&self.parent_left);
        let pr = Arc::clone(&self.parent_right);
        let pm = Arc::clone(&self.parent_middle);
        let cc = Arc::clone(&self.child_click);
        let cr = Arc::clone(&self.child_right);

        div()
            .id("disabled-parent")
            .size_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .p(px(12.))
            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                pl.fetch_add(1, Ordering::SeqCst);
            })
            .on_mouse_down(MouseButton::Right, move |_, _, _| {
                pr.fetch_add(1, Ordering::SeqCst);
            })
            .on_mouse_down(MouseButton::Middle, move |_, _, _| {
                pm.fetch_add(1, Ordering::SeqCst);
            })
            .child(
                div().debug_selector(|| "disabled-icon-btn".into()).child(
                    IconButton::new("disabled-icon-btn", Icon::Reload, &p)
                        .disabled(true)
                        .on_click({
                            let cc = Arc::clone(&cc);
                            move |_, _, _| {
                                cc.fetch_add(1, Ordering::SeqCst);
                            }
                        })
                        .on_context_menu(move |_, _, _| {
                            cr.fetch_add(1, Ordering::SeqCst);
                        }),
                ),
            )
            .child(
                div().debug_selector(|| "disabled-text-btn".into()).child(
                    TextButton::new("disabled-text-btn", "Action", &p)
                        .disabled(true)
                        .on_click({
                            let cc = Arc::clone(&cc);
                            move |_, _, _| {
                                cc.fetch_add(1, Ordering::SeqCst);
                            }
                        }),
                ),
            )
            .child(
                div().debug_selector(|| "disabled-pill-btn".into()).child(
                    PillButton::new("disabled-pill-btn", "Pill", &p)
                        .disabled(true)
                        .on_click({
                            let cc = Arc::clone(&cc);
                            move |_, _, _| {
                                cc.fetch_add(1, Ordering::SeqCst);
                            }
                        }),
                ),
            )
            .child(
                div()
                    .debug_selector(|| "disabled-stepper-btn".into())
                    .child(
                        StepperButton::new("disabled-stepper-btn", Icon::Plus, "Add", &p)
                            .disabled(true)
                            .on_click({
                                let cc = Arc::clone(&cc);
                                move |_, _, _| {
                                    cc.fetch_add(1, Ordering::SeqCst);
                                }
                            }),
                    ),
            )
            .child(
                div().debug_selector(|| "disabled-push-btn".into()).child(
                    PushButton::new("disabled-push-btn", "Save", &p)
                        .disabled(true)
                        .on_click({
                            let cc = Arc::clone(&cc);
                            move |_, _, _| {
                                cc.fetch_add(1, Ordering::SeqCst);
                            }
                        }),
                ),
            )
            .child(
                div().debug_selector(|| "disabled-toggle-btn".into()).child(
                    Toggle::new("disabled-toggle-btn", false, &p)
                        .disabled(true)
                        .on_toggle({
                            let cc = Arc::clone(&cc);
                            move |_, _, _| {
                                cc.fetch_add(1, Ordering::SeqCst);
                            }
                        }),
                ),
            )
            .child(
                div().debug_selector(|| "disabled-check-btn".into()).child(
                    Checkbox::new("disabled-check-btn", false, "Disabled", &p)
                        .disabled(true)
                        .on_toggle({
                            let cc = Arc::clone(&cc);
                            move |_, _, _| {
                                cc.fetch_add(1, Ordering::SeqCst);
                            }
                        }),
                ),
            )
            .child(
                div().debug_selector(|| "disabled-popup-btn".into()).child(
                    PopUp::new("disabled-popup-btn", "Menu", &p)
                        .disabled(true)
                        .on_click(move |_, _, _| {
                            cc.fetch_add(1, Ordering::SeqCst);
                        }),
                ),
            )
    }
}

#[gpui::test]
fn disabled_control_buttons_and_forms_block_left_right_and_middle_click_leaks(
    cx: &mut TestAppContext,
) {
    let parent_left = Arc::new(AtomicUsize::new(0));
    let parent_right = Arc::new(AtomicUsize::new(0));
    let parent_middle = Arc::new(AtomicUsize::new(0));
    let child_click = Arc::new(AtomicUsize::new(0));
    let child_right = Arc::new(AtomicUsize::new(0));

    let (handle, visual) = cx.add_window_view({
        let parent_left = Arc::clone(&parent_left);
        let parent_right = Arc::clone(&parent_right);
        let parent_middle = Arc::clone(&parent_middle);
        let child_click = Arc::clone(&child_click);
        let child_right = Arc::clone(&child_right);
        move |_, _| DisabledButtonsHost {
            parent_left,
            parent_right,
            parent_middle,
            child_click,
            child_right,
        }
    });
    visual.refresh().unwrap();

    for selector in [
        "disabled-icon-btn",
        "disabled-text-btn",
        "disabled-pill-btn",
        "disabled-stepper-btn",
        "disabled-push-btn",
        "disabled-toggle-btn",
        "disabled-check-btn",
        "disabled-popup-btn",
    ] {
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} must be rendered"));
        let center = bounds.center();
        for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            visual.simulate_mouse_down(center, button, Modifiers::none());
            visual.simulate_mouse_up(center, button, Modifiers::none());
            visual.run_until_parked();
        }
    }

    assert_eq!(
        parent_left.load(Ordering::SeqCst),
        0,
        "disabled controls must not leak left-clicks to parent container"
    );
    assert_eq!(
        parent_right.load(Ordering::SeqCst),
        0,
        "disabled controls must not leak right-clicks to parent container"
    );
    assert_eq!(
        parent_middle.load(Ordering::SeqCst),
        0,
        "disabled controls must not leak middle-clicks to parent container"
    );
    assert_eq!(
        child_click.load(Ordering::SeqCst),
        0,
        "disabled controls must not invoke on_click or on_toggle"
    );
    assert_eq!(
        child_right.load(Ordering::SeqCst),
        0,
        "disabled controls must not invoke on_context_menu"
    );
    let _ = handle;
}

struct BrowserMiddleClickObserver {
    child: gpui::Entity<crate::BrowserWindowView>,
    parent_middle: Arc<AtomicUsize>,
}

impl Render for BrowserMiddleClickObserver {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let parent_middle = Arc::clone(&self.parent_middle);
        div()
            .size_full()
            .on_mouse_down(MouseButton::Middle, move |_, _, _| {
                parent_middle.fetch_add(1, Ordering::SeqCst);
            })
            .child(self.child.clone())
    }
}

#[gpui::test]
fn disabled_arc_reload_and_history_buttons_do_not_leak_right_click_to_sidebar_header(
    cx: &mut TestAppContext,
) {
    cx.update(crate::bind_global_keybindings);
    let host = crate::mock::MockUiHost::fresh();
    let window_id = host
        .open_window(WindowKind::Main, Some(""))
        .expect("a window");
    let shared: Arc<dyn crate::UiHost> = host.clone();
    let parent_middle = Arc::new(AtomicUsize::new(0));
    let (handle, visual) = cx.add_window_view({
        let parent_middle = Arc::clone(&parent_middle);
        move |window, cx| {
            let child = cx.new(|cx| crate::BrowserWindowView::new(shared, window_id, window, cx));
            BrowserMiddleClickObserver {
                child,
                parent_middle,
            }
        }
    });
    visual.update(|window, _| window.activate_window());
    host.store()
        .dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("addressBar", "sidebar")
                .set("sidebarWidth", 240),
            from_sync: false,
        })
        .unwrap();
    visual.refresh().unwrap();
    visual.run_until_parked();

    for selector in ["arc-back", "arc-forward", "arc-reload"] {
        let at = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} must be visible in wide Arc sidebar"))
            .center();
        for button in [MouseButton::Right, MouseButton::Middle] {
            visual.simulate_mouse_down(at, button, Modifiers::none());
            visual.simulate_mouse_up(at, button, Modifiers::none());
            visual.run_until_parked();
        }
        visual.refresh().unwrap();
        let menu_open = visual.update(|_, cx| handle.read(cx).child.read(cx).ui.menu.is_some());
        assert!(
            !menu_open,
            "disabled {selector} must not leak right-click to sidebar-header context menu"
        );
        assert_eq!(
            parent_middle.load(Ordering::SeqCst),
            0,
            "disabled {selector} must not leak middle-click to parent container"
        );
    }

    let back_bounds = visual.debug_bounds("arc-back").expect("arc-back");
    let probe = gpui::point(back_bounds.origin.x - gpui::px(8.0), back_bounds.center().y);
    visual.simulate_mouse_down(probe, MouseButton::Middle, Modifiers::none());
    visual.simulate_mouse_up(probe, MouseButton::Middle, Modifiers::none());
    visual.run_until_parked();
    assert!(
        parent_middle.load(Ordering::SeqCst) > 0,
        "parent middle-click observer must observe unstopped middle clicks on the sidebar header"
    );
}

#[gpui::test]
fn incognito_profile_indicator_does_not_leak_right_click_to_sidebar_header(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let incognito = browser
        .host
        .store()
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: None,
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    let shared: Arc<dyn UiHost> = browser.host;
    let handle = cx
        .update(|cx| {
            open_browser_window(
                shared,
                OpenWindowTarget {
                    window_id: incognito,
                    host_window: None,
                    background: false,
                },
                cx,
            )
        })
        .expect("incognito window opens")
        .downcast::<BrowserWindowView>()
        .expect("browser view");
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.refresh().unwrap();

    let bounds = visual
        .debug_bounds("profile-indicator")
        .or_else(|| visual.debug_bounds("profile-indicator-icon"))
        .expect("incognito profile indicator rendered");
    visual.simulate_mouse_down(bounds.center(), MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(bounds.center(), MouseButton::Right, Modifiers::none());
    visual.run_until_parked();

    let menu_open = handle
        .read_with(cx, |view, _| view.ui.menu.is_some())
        .expect("open");
    assert!(
        !menu_open,
        "non-interactive incognito indicator must not leak right-click to sidebar-header"
    );
}

#[gpui::test]
fn settings_escape_from_focused_input_closes_dropdown_before_sheet_and_search(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let shared: Arc<dyn UiHost> = browser.host;
    let handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings opens")
        .downcast::<SettingsWindowView>()
        .expect("settings view");
    cx.run_until_parked();

    handle
        .update(cx, |view, window, cx| {
            view.open_clean_up_sheet(window, cx);
            view.menu = Some("cleanUpUnit".into());
            cx.notify();
        })
        .expect("open");
    cx.run_until_parked();

    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.refresh().unwrap();
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();

    let (menu_after_first, sheet_after_first) = handle
        .read_with(cx, |view, _| (view.menu.clone(), view.clean_up_sheet))
        .expect("open");
    assert_eq!(
        menu_after_first, None,
        "first Escape with sheet_amount focused closes open dropdown menu first"
    );
    assert!(
        sheet_after_first.is_some(),
        "clean_up_sheet stays open while its dropdown menu dismisses first"
    );

    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    let sheet_after_second = handle
        .read_with(cx, |view, _| view.clean_up_sheet)
        .expect("open");
    assert_eq!(sheet_after_second, None, "second Escape closes sheet");

    handle
        .update(cx, |view, window, cx| {
            view.search
                .update(cx, |input, cx| input.set_text("zoom", false, cx));
            view.query = "zoom".into();
            view.scale_menu = true;
            crate::primitives::text_input::focus_input(&view.search, window, cx);
            cx.notify();
        })
        .expect("open");
    cx.run_until_parked();

    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    let (scale_after_first, query_after_first) = handle
        .read_with(cx, |view, _| (view.scale_menu, view.query.clone()))
        .expect("open");
    assert!(
        !scale_after_first,
        "first Escape with search focused dismisses open interface size menu"
    );
    assert_eq!(
        query_after_first, "zoom",
        "search query stays intact until scale menu is dismissed"
    );

    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    let query_after_second = handle
        .read_with(cx, |view, _| view.query.clone())
        .expect("open");
    assert!(
        query_after_second.is_empty(),
        "second Escape clears focused search input"
    );

    handle
        .update(cx, |view, window, cx| {
            crate::settings::automations::run(view, "automations:addRule", window, cx);
            crate::settings::automations::run(view, "automations:ruleKind:site", window, cx);
            crate::primitives::text_input::focus_input(
                &view.automations.fields.rule_text,
                window,
                cx,
            );
            view.menu = Some("auto:ruleKind".into());
            cx.notify();
        })
        .expect("open");
    cx.run_until_parked();
    visual.refresh().unwrap();

    let rule_input_focused = handle
        .update(cx, |view, window, cx| {
            view.automations
                .fields
                .rule_text
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        })
        .expect("open");
    assert!(
        rule_input_focused,
        "Add Rule condition input must be focused before sending Escape"
    );

    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    let (rule_menu_after_first, rule_sheet_after_first) = handle
        .read_with(cx, |view, _| {
            (view.menu.clone(), view.automations.has_sheet())
        })
        .expect("open");
    assert_eq!(
        rule_menu_after_first, None,
        "first Escape with Add Rule input focused closes open dropdown menu first"
    );
    assert!(
        rule_sheet_after_first,
        "Add Rule sheet stays open until its dropdown menu dismisses first"
    );

    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    let rule_sheet_after_second = handle
        .read_with(cx, |view, _| view.automations.has_sheet())
        .expect("open");
    assert!(
        !rule_sheet_after_second,
        "second Escape closes Add Rule sheet"
    );

    handle
        .update(cx, |view, window, cx| {
            crate::settings::subpages::run(view, "settings:sub:card:new", window, cx);
            view.menu = Some("cardMonth".into());
            cx.notify();
        })
        .expect("open");
    cx.run_until_parked();
    visual.refresh().unwrap();

    let card_input_focused = handle
        .update(cx, |view, window, cx| {
            view.sub
                .fields
                .first()
                .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
        })
        .expect("open");
    assert!(
        card_input_focused,
        "Add Card field must be focused before sending Escape"
    );

    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    let (card_menu_after_first, card_sheet_after_first) = handle
        .read_with(cx, |view, _| (view.menu.clone(), view.sub.sheet_open()))
        .expect("open");
    assert_eq!(
        card_menu_after_first, None,
        "first Escape with Add Card input focused closes open Month dropdown first"
    );
    assert!(
        card_sheet_after_first,
        "Add Card sheet stays open until its dropdown menu dismisses first"
    );

    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    let card_sheet_after_second = handle
        .read_with(cx, |view, _| view.sub.sheet_open())
        .expect("open");
    assert!(
        !card_sheet_after_second,
        "second Escape closes Add Card sheet"
    );

    handle
        .update(cx, |view, window, cx| {
            view.open_clean_up_sheet(window, cx);
            view.scale_menu = true;
            cx.notify();
        })
        .expect("open");
    cx.run_until_parked();
    visual.refresh().unwrap();

    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    let (scale_after_sheet_esc, sheet_after_scale_esc) = handle
        .read_with(cx, |view, _| (view.scale_menu, view.clean_up_sheet))
        .expect("open");
    assert!(
        !scale_after_sheet_esc,
        "first Escape closes open interface-size menu before closing sheet"
    );
    assert!(
        sheet_after_scale_esc.is_some(),
        "clean_up_sheet stays open while interface-size menu dismisses first"
    );
}

#[gpui::test]
fn settings_sections_arrive_and_default_keybindings_build_cleanly(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let shared: Arc<dyn UiHost> = browser.host;
    let handle = cx
        .update(|cx| open_settings_window(Arc::clone(&shared), cx))
        .expect("settings opens")
        .downcast::<SettingsWindowView>()
        .expect("settings view");
    cx.run_until_parked();

    for (section, expected_pane, expected_detail) in [
        ("filterlists", Pane::General, Some(Detail::FilterLists)),
        ("crashdetails", Pane::Advanced, Some(Detail::CrashDetails)),
        ("otherengines", Pane::Profiles, Some(Detail::OtherEngines)),
    ] {
        let dest = SettingsDestination::from_section(section, None)
            .unwrap_or_else(|| panic!("{section} must resolve"));
        assert_eq!(dest.pane, expected_pane);
        assert_eq!(dest.detail, expected_detail);
        cx.update(|cx| crate::settings::request(dest, cx));
        cx.run_until_parked();
        let (pane, detail) = handle
            .read_with(cx, |view, _| (view.pane, view.sub.detail.clone()))
            .expect("open");
        assert_eq!(pane, expected_pane, "arriving at {section}");
        assert_eq!(detail, expected_detail, "arriving detail for {section}");
    }

    for spec in ardia_state::commands::COMMANDS {
        for raw in spec.keys {
            let parsed = ardia_state::shortcuts::Shortcut::parse_glyphs(raw).unwrap_or_else(|| {
                panic!(
                    "command {} default key {raw:?} must parse",
                    spec.command.id()
                )
            });
            assert!(
                crate::keybindings::keystroke(&parsed).is_some(),
                "command {} default key {raw:?} must convert to a GPUI keystroke",
                spec.command.id()
            );
        }
    }

    let state = shared.store().snapshot();
    let platform = ardia_state::shortcuts::Platform::current();
    let sources = ardia_state::shortcuts::default_sources(platform, &state.profile_order);
    let map = crate::keybindings::resolve_bindings(&sources, &state.settings.shortcuts);
    let bindings = cx.read(|cx| command_bindings(&sources, &map, cx));
    assert!(
        !bindings.is_empty(),
        "default GPUI command keybindings must be non-empty"
    );
    for source in &sources {
        for shortcut in map.bindings(&source.id) {
            let keys = crate::keybindings::keystroke(shortcut).unwrap_or_else(|| {
                panic!(
                    "default shortcut {:?} for {} must map to a valid GPUI keystroke",
                    shortcut, source.id
                )
            });
            cx.read(|cx| {
                gpui::KeyBinding::load(
                    &keys,
                    crate::keybindings::action_for(&source.id),
                    None,
                    false,
                    None,
                    cx,
                )
                .unwrap_or_else(|error| {
                    panic!(
                        "default shortcut {keys} for {} failed to load in GPUI: {error}",
                        source.id
                    )
                });
            });
        }
    }
    assert!(
        !fixed_bindings().is_empty(),
        "fixed GPUI keybindings must be non-empty"
    );
}

#[test]
fn multi_window_dock_drag_keeps_overlapping_windows_isolated() {
    let w1 = "overlap-w1";
    let w2 = "overlap-w2";
    let t1 = TabId::new("t1");
    let t2 = TabId::new("t2");
    let t3 = TabId::new("t3");
    let t4 = TabId::new("t4");

    dock_drag::begin(w1, 0, vec![vec![t1], vec![t2]], true, 10.0);
    dock_drag::begin(w2, 1, vec![vec![t3], vec![t4]], true, 50.0);

    dock_drag::forget_window(w1);
    assert!(
        dock_drag::kept_for(w1).iter().all(|(_, count)| *count == 0),
        "forgetting w1 clears w1 dock drag state"
    );
    assert!(
        dock_drag::kept_for(w2).iter().any(|(_, count)| *count > 0),
        "forgetting w1 leaves overlapping window w2 dock drag intact"
    );
    dock_drag::forget_window(w2);
}

#[test]
fn strip_drag_routes_overlapping_windows_to_the_source_first() {
    use crate::sidebar::strip_drag;

    for (first_id, second_id) in [("overlap-a", "overlap-b"), ("overlap-b", "overlap-a")] {
        let front = ardia_state::WindowId::new(first_id);
        let behind = ardia_state::WindowId::new(second_id);
        let tab = TabId::new("drag-tab");
        strip_drag::note_bounds(
            &front,
            strip_drag::ScreenRect {
                x: 0.0,
                y: 0.0,
                w: 400.0,
                h: 400.0,
            },
        );
        strip_drag::note_bounds(
            &behind,
            strip_drag::ScreenRect {
                x: 100.0,
                y: 0.0,
                w: 500.0,
                h: 400.0,
            },
        );
        strip_drag::moved(&front, &tab, (200.0, 50.0));
        assert!(
            strip_drag::incoming(&behind, &[]).is_none(),
            "point inside overlapping source window ({first_id}) must not route to behind window ({second_id})"
        );
        strip_drag::moved(&front, &tab, (500.0, 50.0));
        assert_eq!(
            strip_drag::incoming(&behind, &[]),
            Some((400.0, 50.0)),
            "point outside source window ({first_id}) must fall back to behind window ({second_id})"
        );
        let _ = strip_drag::release(&front, &[]);
        strip_drag::forget_window(&front);
        strip_drag::forget_window(&behind);
    }
}

#[gpui::test]
fn incognito_cue_renders_once_across_all_layouts_and_modes(cx: &mut TestAppContext) {
    use crate::content::auto_hide::{GLIDE, with_motion};
    use crate::sidebar::motion_clock;
    use ardia_state::model::Orientation;
    use gpui::accesskit::Role;

    struct LookGuard;
    impl Drop for LookGuard {
        fn drop(&mut self) {
            ardia_theme::theme_look::set_thread_look(ardia_theme::theme_look::ThreadLook::Inherit);
        }
    }
    let wear = |doc: serde_json::Value| -> LookGuard {
        let mut problems = Vec::new();
        let look = ardia_theme::theme_look::parse_look(
            "incognito-test.json",
            doc.as_object().expect("json object"),
            &mut problems,
        );
        assert!(problems.is_empty(), "{problems:?}");
        ardia_theme::theme_look::set_thread_look(
            ardia_theme::theme_look::ThreadLook::from_override(look),
        );
        LookGuard
    };

    let _clock = SteppedClock::start();

    let browser = Browser::open_kind(cx, WindowKind::Incognito, |host| {
        host.enable_page_slots();
    });
    cx.update(|cx| cx.set_reduce_motion(true));
    let first = browser.new_tab(cx, "https://one.example/");
    let second = browser.new_tab(cx, "https://two.example/");
    browser.act(cx, Action::ActivateTab { tab: first.clone() });
    let window: gpui::AnyWindowHandle = browser.handle.into();
    window
        .update(cx, |_, window, _| window.activate_a11y_for_tests())
        .expect("open");
    cx.run_until_parked();
    browser.redraw(cx);

    let cues = |cx: &mut TestAppContext| -> (Vec<&'static str>, usize) {
        browser.redraw(cx);
        window
            .update(cx, |_, window, _| {
                let mut selectors = Vec::new();
                for sel in [
                    "profile-indicator",
                    "profile-indicator-icon",
                    "arc-address-incognito",
                    "url-incognito",
                    "auto-hide-incognito",
                    "arc-hidden-incognito",
                ] {
                    for _ in 0..window.debug_bounds_count(sel) {
                        selectors.push(sel);
                    }
                }
                let ax_count = window
                    .a11y_tree_for_tests()
                    .expect("a11y tree")
                    .nodes
                    .iter()
                    .filter(|(_, node)| {
                        node.role() == Role::Group && node.label() == Some("Incognito")
                    })
                    .count();
                (selectors, ax_count)
            })
            .expect("open")
    };

    let (selectors, ax_count) = cues(cx);
    assert_eq!(selectors.len(), 1, "vertical sidebar docked: {selectors:?}");
    assert!(
        matches!(selectors[0], "profile-indicator" | "profile-indicator-icon"),
        "vertical sidebar docked should show header indicator: {selectors:?}"
    );
    assert_eq!(ax_count, 1, "vertical sidebar docked AX count");

    browser.act(
        cx,
        Action::ToggleSidebar {
            window: browser.window.clone(),
        },
    );
    let (selectors, ax_count) = cues(cx);
    assert_eq!(
        selectors,
        vec!["url-incognito"],
        "vertical sidebar collapsed should show url-incognito"
    );
    assert_eq!(ax_count, 1, "vertical sidebar collapsed AX count");

    browser.act(
        cx,
        Action::SplitTabs {
            tabs: vec![first.clone(), second.clone()],
            orientation: Orientation::Horizontal,
        },
    );
    browser.act(cx, Action::ActivateTab { tab: first.clone() });
    let (selectors, ax_count) = cues(cx);
    assert_eq!(
        selectors,
        vec!["url-incognito"],
        "split view leading active should show url-incognito"
    );
    assert_eq!(
        ax_count, 1,
        "split view leading active must not duplicate cue"
    );

    browser.act(
        cx,
        Action::ActivateTab {
            tab: second.clone(),
        },
    );
    let (selectors, ax_count) = cues(cx);
    assert_eq!(
        selectors,
        vec!["url-incognito"],
        "split view trailing active should show url-incognito once"
    );
    assert_eq!(
        ax_count, 1,
        "split view trailing active must not duplicate cue"
    );

    browser.act(
        cx,
        Action::CloseTabs {
            tabs: vec![first, second],
            last_closes_window: false,
        },
    );
    let empty_leading = browser.new_tab(cx, "");
    let loaded_trailing = browser.new_tab(cx, "https://trailing.example/");
    browser.act(
        cx,
        Action::SplitTabs {
            tabs: vec![empty_leading.clone(), loaded_trailing.clone()],
            orientation: Orientation::Horizontal,
        },
    );
    browser.act(
        cx,
        Action::ActivateTab {
            tab: loaded_trailing.clone(),
        },
    );
    let (selectors, ax_count) = cues(cx);
    assert_eq!(
        selectors,
        vec!["url-incognito"],
        "hidden sidebar split with empty leading pane must show url-incognito on trailing pane"
    );
    assert_eq!(ax_count, 1, "empty leading split AX count");

    browser.act(
        cx,
        Action::CloseTabs {
            tabs: vec![empty_leading],
            last_closes_window: false,
        },
    );
    browser.host.set_native_views(
        loaded_trailing.clone(),
        Some(ardia_engine::NativeViewHandle(
            0x4200_0200 as *mut std::ffi::c_void,
        )),
        None,
    );
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("hideToolbarWhileScrolling", true),
            from_sync: false,
        },
    );
    browser.host.scroll_toolbar_down(&loaded_trailing);
    browser.redraw(cx);
    let start = motion_clock::now();
    with_motion(&browser.window, |motion| {
        assert!(motion.collapsed);
        motion.from = 0.0;
        motion.start = Some(start);
    });
    motion_clock::advance(GLIDE / 10);
    let (selectors, ax_count) = cues(cx);
    assert_eq!(
        selectors,
        vec!["url-incognito"],
        "mid-collapse auto-hide toolbar owns single cue"
    );
    assert_eq!(ax_count, 1, "mid-collapse AX count");

    motion_clock::advance(GLIDE);
    let (selectors, ax_count) = cues(cx);
    assert_eq!(
        selectors,
        vec!["auto-hide-incognito"],
        "collapsed auto-hide toolbar should show auto-hide-incognito"
    );
    assert_eq!(ax_count, 1, "collapsed auto-hide AX count");

    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("hideToolbarWhileScrolling", false)
                .set("tabLayout", "top"),
            from_sync: false,
        },
    );
    if !browser.state().sidebar_shown(browser.window.as_str()) {
        browser.act(
            cx,
            Action::ToggleSidebar {
                window: browser.window.clone(),
            },
        );
    }
    let (selectors, ax_count) = cues(cx);
    assert_eq!(selectors.len(), 1, "top strip: {selectors:?}");
    assert!(
        matches!(selectors[0], "profile-indicator" | "profile-indicator-icon"),
        "top strip should show strip profile indicator: {selectors:?}"
    );
    assert_eq!(ax_count, 1, "top strip AX count");

    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("tabLayout", "sidebar")
                .set("addressBar", "sidebar")
                .set("minimalismMode", false),
            from_sync: false,
        },
    );
    let (selectors, ax_count) = cues(cx);
    assert_eq!(
        selectors,
        vec!["arc-address-incognito"],
        "arc sidebar without minimalism should show arc-address-incognito"
    );
    assert_eq!(ax_count, 1, "arc sidebar AX count");

    {
        let _look = wear(serde_json::json!({"layout": {"addressField": "bottom"}}));
        let (selectors, ax_count) = cues(cx);
        assert_eq!(
            selectors,
            vec!["arc-address-incognito"],
            "arc footer address field should own arc-address-incognito"
        );
        assert_eq!(ax_count, 1, "arc footer address field AX count");
    }

    {
        let _look = wear(serde_json::json!({"layout": {"hide": ["addressField"]}}));
        for side in ["left", "right"] {
            browser.act(
                cx,
                Action::UpdateSettings {
                    patch: SettingsPatch::new().set("sidebarSide", side),
                    from_sync: false,
                },
            );
            let (selectors, ax_count) = cues(cx);
            assert_eq!(
                selectors.len(),
                1,
                "arc hidden address field ({side}): {selectors:?}"
            );
            assert!(
                matches!(selectors[0], "profile-indicator" | "profile-indicator-icon"),
                "arc hidden address field ({side}) falls back to header indicator: {selectors:?}"
            );
            assert_eq!(ax_count, 1, "arc hidden address field ({side}) AX count");
            let toggle = browser
                .bounds(cx, "arc-sidebar-toggle")
                .expect("arc-sidebar-toggle should render");
            let indicator = browser
                .bounds(cx, selectors[0])
                .expect("header indicator should render");
            assert!(
                indicator.left() >= toggle.right(),
                "header indicator ({side}) {indicator:?} must not overlap sidebar toggle {toggle:?}"
            );
            for nav in ["arc-back", "arc-forward", "arc-reload"] {
                if let Some(button) = browser.bounds(cx, nav) {
                    assert!(
                        indicator.right() <= button.left(),
                        "header indicator ({side}) {indicator:?} must not overlap {nav} {button:?}"
                    );
                }
            }
        }
        browser.act(
            cx,
            Action::UpdateSettings {
                patch: SettingsPatch::new().set("sidebarSide", "left"),
                from_sync: false,
            },
        );
    }

    {
        browser.act(
            cx,
            Action::UpdateSettings {
                patch: SettingsPatch::new()
                    .set("addressBar", "toolbar")
                    .set("minimalismMode", false),
                from_sync: false,
            },
        );
        let _look = wear(serde_json::json!({"layout": {"hide": ["profile"]}}));
        let (selectors, ax_count) = cues(cx);
        assert_eq!(
            selectors,
            vec!["url-incognito"],
            "docked sidebar with profile hidden by theme must fall back to toolbar cue"
        );
        assert_eq!(ax_count, 1, "hidden profile fallback AX count");
        browser.act(
            cx,
            Action::UpdateSettings {
                patch: SettingsPatch::new().set("addressBar", "sidebar"),
                from_sync: false,
            },
        );
    }

    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("minimalismMode", true),
            from_sync: false,
        },
    );
    let (selectors, ax_count) = cues(cx);
    assert_eq!(selectors.len(), 1, "arc minimalism: {selectors:?}");
    assert!(
        matches!(selectors[0], "profile-indicator" | "profile-indicator-icon"),
        "arc sidebar with minimalism should fall back to header indicator: {selectors:?}"
    );
    assert_eq!(ax_count, 1, "arc minimalism AX count");

    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("minimalismMode", false),
            from_sync: false,
        },
    );
    browser.act(
        cx,
        Action::ToggleSidebar {
            window: browser.window.clone(),
        },
    );
    let (selectors, ax_count) = cues(cx);
    assert_eq!(
        selectors,
        vec!["arc-hidden-incognito"],
        "hidden arc sidebar with peek closed must still show incognito cue"
    );
    assert_eq!(ax_count, 1, "hidden arc sidebar AX count");
    cx.run_until_parked();
    assert!(
        !browser.host.measured_page_holes().is_empty(),
        "floating incognito overlay must cut a page hole for native webviews"
    );

    for side in ["left", "right"] {
        browser.act(
            cx,
            Action::UpdateSettings {
                patch: SettingsPatch::new().set("sidebarSide", side),
                from_sync: false,
            },
        );
        browser
            .handle
            .update(cx, |view, _, _| view.dock.snap(0.75))
            .expect("open");
        let (selectors, ax_count) = cues(cx);
        assert_eq!(
            selectors,
            vec!["arc-hidden-incognito"],
            "intermediate {side} Arc dock slide must keep floating incognito cue on screen while sidebar edge is offscreen"
        );
        assert_eq!(ax_count, 1, "intermediate {side} Arc dock slide AX count");
        browser
            .handle
            .update(cx, |view, _, _| view.dock.snap(1.0))
            .expect("open");
        let (selectors, ax_count) = cues(cx);
        assert_eq!(
            selectors,
            vec!["arc-address-incognito"],
            "fully docked {side} Arc sidebar hands incognito cue to sidebar address field"
        );
        assert_eq!(ax_count, 1, "full {side} Arc dock AX count");
        browser
            .handle
            .update(cx, |view, _, _| view.dock.snap(0.0))
            .expect("open");
    }
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("sidebarSide", "left"),
            from_sync: false,
        },
    );

    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(crate::msg::Msg::EdgeHover(true), window, cx);
            view.peek.snap(0.75);
        })
        .expect("open");
    let (selectors, ax_count) = cues(cx);
    assert_eq!(
        selectors,
        vec!["arc-hidden-incognito"],
        "intermediate left Arc peek must keep floating incognito cue on screen while sidebar edge is offscreen"
    );
    assert_eq!(ax_count, 1, "intermediate left Arc peek AX count");
    browser
        .handle
        .update(cx, |view, _, _| view.peek.snap(1.0))
        .expect("open");
    let (selectors, ax_count) = cues(cx);
    assert_eq!(
        selectors,
        vec!["arc-address-incognito"],
        "fully open left Arc peek hands incognito cue to sidebar address field"
    );
    assert_eq!(ax_count, 1, "full left Arc peek AX count");
    let peek_badge = browser
        .bounds(cx, "arc-address-incognito")
        .expect("arc-address-incognito bounds");
    assert!(
        f32::from(peek_badge.left()) >= 0.0,
        "handed-off arc-address-incognito {peek_badge:?} must be fully on screen"
    );
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(crate::msg::Msg::EdgeHover(false), window, cx);
            view.peek.snap(0.0);
        })
        .expect("open");

    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("bookmarksBar", "always"),
            from_sync: false,
        },
    );
    let (selectors, ax_count) = cues(cx);
    assert_eq!(
        selectors,
        vec!["arc-hidden-incognito"],
        "hidden arc sidebar with bookmarks bar must still show incognito cue"
    );
    assert_eq!(ax_count, 1, "hidden arc sidebar + bookmarks bar AX count");
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("bookmarksBar", "never"),
            from_sync: false,
        },
    );

    let custom_tab = browser.new_tab(cx, "https://one.example/");
    browser.act(
        cx,
        Action::ActivateTab {
            tab: custom_tab.clone(),
        },
    );

    browser.act(
        cx,
        Action::UpdatePage {
            tab: custom_tab,
            update: ardia_state::PageUpdate {
                fullscreen: Some(true),
                ..ardia_state::PageUpdate::default()
            },
        },
    );
    for _ in 0..3 {
        browser.redraw(cx);
        cx.executor()
            .advance_clock(crate::window::page_full_screen::DRAW_WAIT);
    }
    cx.run_until_parked();
    let (selectors, ax_count) = cues(cx);
    assert!(
        selectors.is_empty(),
        "page fullscreen must suppress floating incognito cue: {selectors:?}"
    );
    assert_eq!(ax_count, 0, "page fullscreen AX count");
}

#[gpui::test]
fn omnibox_tab_to_search_hint_stays_visible_beside_remove_button(cx: &mut TestAppContext) {
    use gpui::accesskit::Role;

    let browser = Browser::open(cx);
    let profile = browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .profile_id
        .clone();
    browser.act(
        cx,
        Action::RecordVisit {
            profile,
            url: "https://github.com/".into(),
            title: "GitHub".into(),
            favicon: None,
        },
    );
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "github");
    let window: gpui::AnyWindowHandle = browser.handle.into();
    window
        .update(cx, |_, window, _| window.activate_a11y_for_tests())
        .expect("open");
    cx.run_until_parked();
    browser.redraw(cx);

    let hint = browser
        .bounds(cx, "suggestion-hint-0")
        .expect("Tab-to-Search hint should remain rendered");
    let remove = browser
        .bounds(cx, "suggestion-remove-0")
        .expect("Remove from History button should remain rendered");
    assert!(
        hint.size.width > gpui::px(0.0) && remove.size.width > gpui::px(0.0),
        "hint {hint:?} and remove {remove:?} must both have non-zero width"
    );
    assert!(
        hint.right() <= remove.left(),
        "hint {hint:?} must sit beside remove {remove:?} without overlapping"
    );
    let hint_painted = |cx: &mut TestAppContext| {
        let _ = crate::primitives::fade_label::take_painted_labels();
        cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .expect("open");
        crate::primitives::fade_label::take_painted_labels()
            .into_iter()
            .any(|(bounds, color)| hint.contains(&bounds.center()) && color.a > 0.0)
    };
    assert!(
        hint_painted(cx),
        "selected row Tab-to-Search hint glyphs must paint with non-zero opacity"
    );
    let hover_at = gpui::point(
        remove.origin.x + remove.size.width * 0.5,
        remove.origin.y + remove.size.height * 0.5,
    );
    let mut visual = gpui::VisualTestContext::from_window(window, cx);
    visual.simulate_mouse_move(hover_at, None, gpui::Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        hint_painted(cx),
        "hovered row Tab-to-Search hint glyphs must remain painted with non-zero opacity"
    );
    let has_press_tab = window
        .update(cx, |_, window, _| {
            window
                .a11y_tree_for_tests()
                .expect("a11y tree")
                .nodes
                .iter()
                .any(|(_, node)| {
                    node.role() == Role::ListBoxOption
                        && node.label().is_some_and(|l| l.contains("Press Tab"))
                })
        })
        .expect("open");
    assert!(
        has_press_tab,
        "selected row AX label should announce Press Tab"
    );
}

#[gpui::test]
fn reload_stays_in_a_180pt_sidebar_with_the_sidebar_button_hidden(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("tabLayout", "sidebar")
                .set("addressBar", "sidebar")
                .set("sidebarWidth", 180)
                .set("showSidebarButton", false),
            from_sync: false,
        },
    );
    assert!(browser.bounds(cx, "arc-sidebar-toggle").is_none());
    for selector in ["arc-back", "arc-forward", "arc-reload"] {
        assert!(
            browser.bounds(cx, selector).is_some(),
            "{selector} must stay in a 180pt sidebar without the sidebar button"
        );
    }
}

#[gpui::test]
fn the_sidebar_button_keeps_a_full_plate_clear_of_back_at_190pt(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("tabLayout", "sidebar")
                .set("addressBar", "sidebar")
                .set("sidebarWidth", 190),
            from_sync: false,
        },
    );
    let toggle = browser
        .bounds(cx, "arc-sidebar-toggle")
        .expect("the sidebar button renders");
    let back = browser.bounds(cx, "arc-back").expect("back renders");
    assert_eq!(
        toggle.size.width,
        px(crate::sidebar::header::TOOLS_PLATE),
        "{toggle:?}"
    );
    assert!(
        back.left() >= toggle.right() - px(0.01),
        "back {back:?} overlaps the sidebar button {toggle:?}"
    );
}

#[gpui::test]
fn the_incognito_icon_stays_in_a_160pt_sidebar_when_a_theme_hides_the_address_field(
    cx: &mut TestAppContext,
) {
    struct LookGuard;
    impl Drop for LookGuard {
        fn drop(&mut self) {
            ardia_theme::theme_look::set_thread_look(ardia_theme::theme_look::ThreadLook::Inherit);
        }
    }
    let mut problems = Vec::new();
    let look = ardia_theme::theme_look::parse_look(
        "incognito-narrow.json",
        serde_json::json!({"layout": {"hide": ["addressField"]}})
            .as_object()
            .expect("json object"),
        &mut problems,
    );
    assert!(problems.is_empty(), "{problems:?}");
    ardia_theme::theme_look::set_thread_look(ardia_theme::theme_look::ThreadLook::from_override(
        look,
    ));
    let _look = LookGuard;

    let browser = Browser::open_kind(cx, WindowKind::Incognito, |_| {});
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("tabLayout", "sidebar")
                .set("addressBar", "sidebar")
                .set("minimalismMode", false)
                .set(
                    "sidebarWidth",
                    f64::from(ardia_theme::layout::SIDEBAR_MIN_WIDTH),
                ),
            from_sync: false,
        },
    );
    browser.redraw(cx);
    let toggle = browser
        .bounds(cx, "arc-sidebar-toggle")
        .expect("the sidebar button renders");
    let sidebar = browser.bounds(cx, "sidebar").expect("the sidebar renders");
    let indicator = browser
        .bounds(cx, "profile-indicator-icon")
        .or_else(|| browser.bounds(cx, "profile-indicator"))
        .expect("the Incognito marker stays in a 160pt sidebar");
    assert!(
        indicator.left() >= toggle.right(),
        "Incognito {indicator:?} overlaps the sidebar button {toggle:?}"
    );
    assert!(
        indicator.right() <= sidebar.right() - px(crate::sidebar::header::HEADER_RIGHT) + px(0.01),
        "Incognito {indicator:?} crowds the sidebar edge {sidebar:?}"
    );
}

#[gpui::test]
fn reload_stays_visible_and_clickable_at_minimum_sidebar_width(cx: &mut TestAppContext) {
    use crate::mock::HostCall;
    use crate::window::caption_buttons::draw_as;
    use ardia_state::shortcuts::Platform;

    struct PlatformGuard;
    impl Drop for PlatformGuard {
        fn drop(&mut self) {
            draw_as(None);
        }
    }
    let _platform = PlatformGuard;

    let count_reloads = |browser: &Browser, tab: &TabId| {
        browser
            .host
            .calls()
            .iter()
            .filter(|call| matches!(call, HostCall::Reload { tab: t, hard: false } if t == tab))
            .count()
    };

    let assert_header_clear =
        |browser: &Browser, cx: &mut TestAppContext, container_sel: &'static str, case: &str| {
            let sidebar = browser
                .bounds(cx, container_sel)
                .unwrap_or_else(|| panic!("{case}: {container_sel} renders"));
            let reload = browser
                .bounds(cx, "arc-reload")
                .unwrap_or_else(|| panic!("{case}: arc-reload must remain visible"));
            assert!(
                reload.size.width >= px(28.0) && reload.size.height >= px(28.0),
                "{case}: arc-reload {reload:?} is too small to click"
            );
            assert!(
                reload.left() >= sidebar.left() && reload.right() <= sidebar.right(),
                "{case}: arc-reload {reload:?} stays inside {sidebar:?}"
            );
            for other_sel in [
                "arc-sidebar-toggle",
                "arc-back",
                "arc-forward",
                "app-menu",
                "caption-minimize",
                "caption-maximize",
                "caption-close",
                "traffic-light-close",
                "traffic-light-minimize",
                "traffic-light-zoom",
            ] {
                if let Some(other) = browser.bounds(cx, other_sel) {
                    let horizontal_apart = reload.right() <= other.left() + px(0.01)
                        || other.right() <= reload.left() + px(0.01);
                    let vertical_apart = reload.bottom() <= other.top() + px(0.01)
                        || other.bottom() <= reload.top() + px(0.01);
                    assert!(
                        horizontal_apart || vertical_apart,
                        "{case}: arc-reload {reload:?} overlaps {other_sel} {other:?}"
                    );
                }
            }
            reload
        };

    let browser = Browser::open(cx);
    let tab = browser.active();
    let min_w = ardia_theme::layout::SIDEBAR_MIN_WIDTH;
    let default_w = ardia_theme::layout::DEFAULT_SIDEBAR_WIDTH;

    for width in [min_w, default_w, 240.0] {
        for show_toggle in [true, false] {
            browser.act(
                cx,
                Action::UpdateSettings {
                    patch: SettingsPatch::new()
                        .set("tabLayout", "sidebar")
                        .set("addressBar", "sidebar")
                        .set("sidebarWidth", f64::from(width))
                        .set("showSidebarButton", show_toggle),
                    from_sync: false,
                },
            );
            browser.redraw(cx);
            let case = format!("docked {width}pt toggle={show_toggle}");
            let reload = assert_header_clear(&browser, cx, "sidebar", &case);
            let sidebar = browser.bounds(cx, "sidebar").expect("sidebar");
            assert!(
                reload.left() >= sidebar.left() + px(77.75),
                "{case}: arc-reload {reload:?} clears macOS traffic lights in {sidebar:?}"
            );
            if width == min_w && show_toggle {
                let before = count_reloads(&browser, &tab);
                browser.click(cx, "arc-reload");
                assert_eq!(
                    count_reloads(&browser, &tab),
                    before + 1,
                    "{case}: clicking arc-reload dispatches reload"
                );
            }
        }
    }

    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("tabLayout", "sidebar")
                .set("addressBar", "sidebar")
                .set("sidebarWidth", f64::from(min_w))
                .set("showSidebarButton", true)
                .set("sidebarVisible", false),
            from_sync: false,
        },
    );
    browser
        .handle
        .update(cx, |view, _, _| {
            view.dock.snap(0.0);
            view.peek.snap(1.0);
        })
        .expect("window is open");
    browser.redraw(cx);
    let _ = assert_header_clear(&browser, cx, "peek-sidebar", "floating 160pt");
    let before = count_reloads(&browser, &tab);
    browser.click(cx, "arc-reload");
    assert_eq!(
        count_reloads(&browser, &tab),
        before + 1,
        "floating 160pt: clicking arc-reload dispatches reload"
    );

    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("sidebarVisible", true)
                .set("sidebarWidth", f64::from(min_w))
                .set("showSidebarButton", true),
            from_sync: false,
        },
    );
    browser
        .handle
        .update(cx, |view, _, _| {
            view.dock.snap(1.0);
            view.peek.snap(0.0);
        })
        .expect("window is open");

    draw_as(Some(Platform::Windows));
    browser.redraw(cx);
    let _ = assert_header_clear(&browser, cx, "sidebar", "windows 160pt");

    draw_as(Some(Platform::Linux));
    for style in ["hidden", "native", "trafficLights"] {
        browser.act(
            cx,
            Action::UpdateSettings {
                patch: SettingsPatch::new().set("windowButtons", style),
                from_sync: false,
            },
        );
        browser.redraw(cx);
        let case = format!("linux 160pt windowButtons={style}");
        let _ = assert_header_clear(&browser, cx, "sidebar", &case);
    }
}
