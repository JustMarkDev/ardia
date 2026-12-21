use ardia_state::TabId;
use gpui::AppContext as _;
use gpui::{
    InputEvent as _, Modifiers, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    TestAppContext, point, px,
};

use super::support::{Browser, InWindow, tab_selector as selector};

fn drag_row_and_release_unframed(
    browser: &Browser,
    cx: &mut TestAppContext,
    tab: &TabId,
    over: Point<Pixels>,
    release_at: Point<Pixels>,
) {
    let row = browser.drawn(cx, selector("tab-row", tab));
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(row.center(), MouseButton::Left, Modifiers::none());
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(
            MouseMoveEvent {
                position: over,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
        assert!(cx.has_active_drag(), "the move starts the drag");
        window.dispatch_event(
            MouseUpEvent {
                position: release_at,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        assert!(!cx.has_active_drag(), "the release ends the drag");
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_tab_released_on_the_page_before_its_first_drag_frame_still_splits(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let other = browser.new_tab(cx, "https://other.test/");
    browser.act(cx, ardia_state::Action::ActivateTab { tab: first });
    let page = browser.drawn(cx, "page");
    let edge = point(page.origin.x + px(24.), page.center().y);
    drag_row_and_release_unframed(&browser, cx, &other, edge, edge);
    assert!(
        browser.state().split_of(other.as_str()).is_some(),
        "the release lands on the pane under the pointer"
    );
}

#[gpui::test]
fn a_tab_dropped_before_the_first_drag_frame_lands_where_it_is_released(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let other = browser.new_tab(cx, "https://other.test/");
    browser.act(cx, ardia_state::Action::ActivateTab { tab: first.clone() });
    let page = browser.drawn(cx, "page");
    let over = point(page.origin.x + px(24.), page.center().y);
    let release_at = point(page.origin.x + page.size.width - px(24.), page.center().y);
    drag_row_and_release_unframed(&browser, cx, &other, over, release_at);
    let split = browser
        .state()
        .split_of(other.as_str())
        .cloned()
        .expect("the tab splits the page");
    assert_eq!(
        split.tab_ids(),
        vec![first, other],
        "the tab docks on the side under the release, not where the drag started"
    );
}

#[gpui::test]
fn a_tab_released_outside_every_target_before_its_first_drag_frame_is_cancelled(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let other = browser.new_tab(cx, "https://other.test/");
    browser.act(cx, ardia_state::Action::ActivateTab { tab: first.clone() });
    let tabs_before = browser.tab_count();
    let page = browser.drawn(cx, "page");
    let over = point(page.origin.x + px(24.), page.center().y);
    let outside = point(page.origin.x + page.size.width + px(400.), page.center().y);
    drag_row_and_release_unframed(&browser, cx, &other, over, outside);
    let state = browser.state();
    assert!(state.split_of(other.as_str()).is_none());
    assert!(state.split_of(first.as_str()).is_none());
    assert_eq!(browser.tab_count(), tabs_before, "no tab tears off");
}

#[gpui::test]
fn release_on_page_after_hovering_bookmarks_splits_at_release(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let other = browser.new_tab(cx, "https://other.test/");
    browser.act(cx, ardia_state::Action::ActivateTab { tab: first.clone() });
    let profile = browser
        .state()
        .tab(first.as_str())
        .unwrap()
        .profile_id
        .clone();
    crate::pages::bookmarks::edits::add_url_to_bar(
        crate::UiHost::store(&*browser.host),
        &profile,
        "Alpha",
        "https://alpha.example/",
    )
    .unwrap();
    browser.act(
        cx,
        ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("bookmarksBar", "always"),
            from_sync: false,
        },
    );
    let row = browser.bounds(cx, selector("tab-row", &other)).unwrap();
    let bar = browser.bounds(cx, "bookmarks-bar").unwrap();
    let page = browser.bounds(cx, "page").unwrap();
    let edge = point(page.origin.x + px(24.), page.center().y);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(row.center(), MouseButton::Left, Modifiers::none());
    cx.update_window(browser.handle.into(), |_, window, cx| {
        for position in [edge, bar.center()] {
            window.dispatch_event(
                MouseMoveEvent {
                    position,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::none(),
                }
                .to_platform_input(),
                cx,
            );
            assert!(cx.has_active_drag());
        }
        window.dispatch_event(
            MouseUpEvent {
                position: edge,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        assert!(!cx.has_active_drag());
    })
    .unwrap();
    cx.run_until_parked();
    let state = browser.state();
    let tree = state.bookmarks_of(&profile).unwrap();
    assert_eq!(
        tree.children(tree.bar().as_str()).len(),
        1,
        "a release on the page must not land in the bookmarks bar"
    );
    assert!(state.split_of(other.as_str()).is_some());
}

#[gpui::test]
fn external_drag_is_not_a_tab_after_an_unframed_strip_drag(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let other = browser.new_tab(cx, "https://other.test/");
    browser.act(cx, ardia_state::Action::ActivateTab { tab: first });
    browser.keys(cx, "shift-cmd-s");
    let tab = browser.bounds(cx, selector("strip-tab", &other)).unwrap();
    let page = browser.bounds(cx, "page").unwrap();
    let edge = point(page.origin.x + px(24.), page.center().y);
    let outside = point(page.right() + px(400.), page.center().y);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(tab.center(), MouseButton::Left, Modifiers::none());
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(
            MouseMoveEvent {
                position: edge,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
        assert!(cx.has_active_drag(), "a first move starts the strip drag");
        window.dispatch_event(
            MouseUpEvent {
                position: outside,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        assert!(!cx.has_active_drag());
        window.dispatch_event(
            gpui::FileDropEvent::ItemsEntered {
                position: edge,
                items: gpui::ExternalItems {
                    urls: vec!["https://external.example/".into()],
                    ..Default::default()
                },
            }
            .to_platform_input(),
            cx,
        );
        assert!(cx.has_active_drag(), "the new drag carries external items");
        window.dispatch_event(
            gpui::FileDropEvent::Submit { position: edge }.to_platform_input(),
            cx,
        );
        assert!(!cx.has_active_drag());
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        browser.state().split_of(other.as_str()).is_none(),
        "an external drag cannot land a tab from the previous drag"
    );
}

fn release_on_toast(browser: &Browser, cx: &mut TestAppContext) -> Point<Pixels> {
    let now = ardia_state::store::now_ms();
    browser.act(
        cx,
        ardia_state::Action::PushToast {
            window: browser.window.clone(),
            toast: ardia_state::windows::Toast {
                id: 7001,
                kind: ardia_state::windows::ToastKind::Info,
                message: "Copied".into(),
                action: None,
                icon: None,
                created_at: now,
                expires_at: Some(now + 600_000),
            },
        },
    );
    browser.redraw(cx);
    let page = browser.drawn(cx, "page");
    let toast = browser.drawn(cx, "toast");
    let release = toast.center();
    assert!(toast.contains(&release) && page.contains(&release));
    release
}

#[gpui::test]
fn quick_drop_on_occluding_overlay_does_not_split_the_page_underneath(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let other = browser.new_tab(cx, "https://other.test/");
    browser.act(cx, ardia_state::Action::ActivateTab { tab: first });
    let release = release_on_toast(&browser, cx);
    drag_row_and_release_unframed(&browser, cx, &other, release, release);
    assert!(
        browser.state().split_of(other.as_str()).is_none(),
        "the overlay covers the drop point"
    );
}

#[gpui::test]
fn framed_drop_on_occluding_overlay_does_not_split_the_page_underneath(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let other = browser.new_tab(cx, "https://other.test/");
    browser.act(cx, ardia_state::Action::ActivateTab { tab: first });
    let release = release_on_toast(&browser, cx);
    let row = browser.bounds(cx, selector("tab-row", &other)).unwrap();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(row.center(), MouseButton::Left, Modifiers::none());
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(
            MouseMoveEvent {
                position: release,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
        assert!(cx.has_active_drag());
        window.draw(cx).clear(cx);
        assert!(cx.has_active_drag());
    })
    .unwrap();
    assert!(
        browser
            .bounds(cx, "toast")
            .expect("the toast")
            .contains(&release),
        "the overlay stays under the release after the drag frame"
    );
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(
            MouseUpEvent {
                position: release,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        browser.state().split_of(other.as_str()).is_none(),
        "the overlay covers the drop point"
    );
}

#[gpui::test]
fn quick_drop_on_floating_sidebar_does_not_split_the_page_underneath(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let other = browser.new_tab(cx, "https://other.test/");
    browser.act(cx, ardia_state::Action::ActivateTab { tab: first });
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::EdgeHover(true), window, cx);
        view.handle(crate::msg::Msg::EdgeHover(false), window, cx);
        view.handle(crate::msg::Msg::EdgeHover(true), window, cx);
        view.peek.snap(1.0);
    });
    browser.redraw(cx);
    let page = browser.bounds(cx, "page").unwrap();
    let sidebar = browser.bounds(cx, "peek-sidebar").unwrap();
    let over = point(page.right() - px(24.), page.center().y);
    let release = point(page.origin.x + px(25.), sidebar.center().y);
    assert!(sidebar.contains(&release));
    assert!(page.contains(&release));
    drag_row_and_release_unframed(&browser, cx, &other, over, release);
    assert!(
        browser.state().split_of(other.as_str()).is_none(),
        "releasing on the floating sidebar must not drop into the hidden page"
    );
}

#[gpui::test]
fn quick_drop_on_a_live_page_splits_and_idle_clicks_still_reach_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let other = browser.new_tab(cx, "https://other.test/");
    browser.act(cx, ardia_state::Action::ActivateTab { tab: first.clone() });
    let raw = std::ptr::NonNull::<u16>::dangling().as_ptr() as usize;
    browser.host.set_native_views(
        first,
        Some(ardia_engine::NativeViewHandle(raw as *mut std::ffi::c_void)),
        None,
    );
    browser.redraw(cx);
    let page = browser.drawn(cx, "page");
    let edge = point(page.origin.x + px(24.), page.center().y);
    assert!(
        cx.hit_test_native_view(browser.handle.into(), edge)
            .is_some(),
        "an idle press on the page goes to its web view"
    );
    drag_row_and_release_unframed(&browser, cx, &other, edge, edge);
    assert!(
        browser.state().split_of(other.as_str()).is_some(),
        "a release on the web view lands on its pane"
    );
}

#[gpui::test]
fn an_unframed_drop_at_the_excluded_right_edge_does_not_split(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let other = browser.new_tab(cx, "https://other.test/");
    browser.act(cx, ardia_state::Action::ActivateTab { tab: first });
    let page = browser.drawn(cx, "page");
    let inside = point(page.right() - px(24.), page.center().y);
    let outside = point(page.right(), page.center().y);
    assert!(!page.contains(&outside));
    let row = browser.bounds(cx, selector("tab-row", &other)).unwrap();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(row.center(), MouseButton::Left, Modifiers::none());
    cx.update_window(browser.handle.into(), |_, window, cx| {
        assert!(
            outside.x < window.viewport_size().width,
            "the point is in the window gutter"
        );
        window.dispatch_event(
            MouseMoveEvent {
                position: inside,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
        assert!(cx.has_active_drag());
        window.draw(cx).clear(cx);
        window.dispatch_event(
            MouseUpEvent {
                position: outside,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        assert!(!cx.has_active_drag());
    })
    .unwrap();
    cx.run_until_parked();
    assert!(
        browser.state().split_of(other.as_str()).is_none(),
        "framed drop rejects the gutter"
    );
    browser.redraw(cx);

    drag_row_and_release_unframed(&browser, cx, &other, inside, outside);
    assert!(browser.state().split_of(other.as_str()).is_none());
}

fn abandon_left_then_drop_right(
    browser: &Browser,
    cx: &mut TestAppContext,
    abandoned: &TabId,
    fresh: &TabId,
) {
    let page = browser.bounds(cx, "page").unwrap();
    let left = point(page.origin.x + px(24.), page.center().y);
    let right = point(page.right() - px(24.), page.center().y);
    let outside = point(page.right() + px(400.), page.center().y);
    let abandoned_row = browser
        .bounds(cx, selector("tab-row", abandoned))
        .unwrap()
        .center();
    let fresh_row = browser
        .bounds(cx, selector("tab-row", fresh))
        .unwrap()
        .center();
    let press = |at| {
        gpui::MouseDownEvent {
            position: at,
            button: MouseButton::Left,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input()
    };
    let drag = |at| {
        MouseMoveEvent {
            position: at,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
        }
        .to_platform_input()
    };
    let release = |at| {
        MouseUpEvent {
            position: at,
            button: MouseButton::Left,
            modifiers: Modifiers::none(),
            click_count: 1,
        }
        .to_platform_input()
    };
    let dragged = |cx: &gpui::App| {
        cx.active_drag_value::<crate::window::chrome::TabDrag>()
            .map(|drag| drag.tab.clone())
    };
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(press(abandoned_row), cx);
        window.dispatch_event(drag(left), cx);
        assert_eq!(dragged(cx).as_ref(), Some(abandoned));
        window.draw(cx).clear(cx);
        window.dispatch_event(release(outside), cx);
        assert!(!cx.has_active_drag());

        window.dispatch_event(press(fresh_row), cx);
        window.dispatch_event(drag(right), cx);
        assert_eq!(dragged(cx).as_ref(), Some(fresh));
        window.dispatch_event(release(right), cx);
        assert!(!cx.has_active_drag());
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
fn a_second_quick_drag_does_not_reuse_the_previous_drag_aim(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let anchor = browser.active();
    let abandoned = browser.new_tab(cx, "https://abandoned.test/");
    let fresh = browser.new_tab(cx, "https://fresh.test/");
    browser.act(
        cx,
        ardia_state::Action::ActivateTab {
            tab: anchor.clone(),
        },
    );
    abandon_left_then_drop_right(&browser, cx, &abandoned, &fresh);
    let state = browser.state();
    assert!(state.split_of(anchor.as_str()).is_none());
    assert_eq!(
        state.split_of(fresh.as_str()).expect("a split").tab_ids(),
        vec![abandoned, fresh],
        "the second drag docks right of the page under its release, not on the first drag's aim"
    );
}

#[gpui::test]
fn a_second_quick_drag_of_the_same_tab_does_not_reuse_the_previous_drag_aim(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let anchor = browser.active();
    let dragged = browser.new_tab(cx, "https://dragged.test/");
    browser.act(
        cx,
        ardia_state::Action::ActivateTab {
            tab: anchor.clone(),
        },
    );
    abandon_left_then_drop_right(&browser, cx, &dragged, &dragged);
    assert_eq!(
        browser
            .state()
            .split_of(dragged.as_str())
            .expect("a split")
            .tab_ids(),
        vec![anchor, dragged],
        "the second drag docks right of the last used tab, not on the first drag's left aim"
    );
}

mod cached_hitbox_layer {
    use gpui::{
        AppContext as _, Context, DispatchPhase, Entity, IntoElement, Modifiers, MouseButton,
        MouseUpEvent, ParentElement, PlatformInput, Render, StyleRefinement, Styled,
        TestAppContext, Window, canvas, div, point, px,
    };
    use std::{cell::Cell, rc::Rc};

    struct Listener {
        accepted: Rc<Cell<bool>>,
        renders: Rc<Cell<usize>>,
    }

    impl Render for Listener {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.renders.set(self.renders.get() + 1);
            let accepted = self.accepted.clone();
            canvas(
                |_, window, _| window.hitbox_layer(),
                move |_, layer, window, _| {
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, _| {
                        if phase == DispatchPhase::Bubble {
                            accepted.set(layer.is_hovered_at(event.position, window));
                        }
                    });
                },
            )
            .size_0()
        }
    }

    struct Root {
        child: Entity<Listener>,
    }

    impl Render for Root {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            use gpui::InteractiveElement;
            div()
                .size_full()
                .child(
                    div()
                        .absolute()
                        .size(px(20.))
                        .on_mouse_down(MouseButton::Left, |_, _, _| {}),
                )
                .child(
                    self.child
                        .clone()
                        .cached(StyleRefinement::default().size(px(100.))),
                )
        }
    }

    #[gpui::test]
    fn cached_hitbox_layer_survives_preceding_sibling_redraw(cx: &mut TestAppContext) {
        let accepted = Rc::new(Cell::new(false));
        let renders = Rc::new(Cell::new(0));
        let child = cx.new(|_| Listener {
            accepted: accepted.clone(),
            renders: renders.clone(),
        });
        let handle = cx.add_window(|_, _| Root { child });
        let poll = |cx: &mut TestAppContext| {
            cx.update_window(handle.into(), |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        position: point(px(50.), px(50.)),
                        button: MouseButton::Left,
                        modifiers: Modifiers::default(),
                        click_count: 1,
                    }),
                    cx,
                );
            })
            .unwrap();
            accepted.replace(false)
        };

        cx.update_window(handle.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        assert!(poll(cx), "the freshly drawn layer accepts a clear point");
        let renders_before = renders.get();

        handle.update(cx, |_, _, cx| cx.notify()).unwrap();
        cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        assert_eq!(
            renders.get(),
            renders_before,
            "the child was replayed from cache"
        );
        assert!(
            poll(cx),
            "the clear point should still be accepted after cache replay"
        );
    }
}

#[gpui::test]
fn quick_drop_on_bookmarks_bar_does_not_split(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let other = browser.new_tab(cx, "https://other.test/");
    browser.act(cx, ardia_state::Action::ActivateTab { tab: first.clone() });
    let profile = browser
        .state()
        .tab(first.as_str())
        .unwrap()
        .profile_id
        .clone();
    crate::pages::bookmarks::edits::add_url_to_bar(
        crate::UiHost::store(&*browser.host),
        &profile,
        "Alpha",
        "https://alpha.example/",
    )
    .unwrap();
    browser.act(
        cx,
        ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("bookmarksBar", "always"),
            from_sync: false,
        },
    );
    let row = browser.bounds(cx, selector("tab-row", &other)).unwrap();
    let bar = browser.bounds(cx, "bookmarks-bar").unwrap();
    let page = browser.bounds(cx, "page").unwrap();
    let edge = point(page.origin.x + px(24.), page.center().y);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(row.center(), MouseButton::Left, Modifiers::none());
    cx.update_window(browser.handle.into(), |_, window, cx| {
        for position in [edge, bar.center()] {
            window.dispatch_event(
                MouseMoveEvent {
                    position,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::none(),
                }
                .to_platform_input(),
                cx,
            );
            assert!(cx.has_active_drag());
        }
        window.dispatch_event(
            MouseUpEvent {
                position: bar.center(),
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        assert!(!cx.has_active_drag());
    })
    .unwrap();
    cx.run_until_parked();
    let state = browser.state();
    assert!(
        state.split_of(other.as_str()).is_none(),
        "the bookmarks bar must not split a pane"
    );
    let tree = state.bookmarks_of(&profile).unwrap();
    assert_eq!(
        tree.children(tree.bar().as_str()).len(),
        2,
        "the release on the bookmarks bar adds the link"
    );
}

fn floating_sidebar(cx: &mut TestAppContext) -> (Browser, TabId, TabId) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let other = browser.new_tab(cx, "https://other.test/");
    browser.act(cx, ardia_state::Action::ActivateTab { tab: first.clone() });
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::EdgeHover(true), window, cx);
        view.handle(crate::msg::Msg::EdgeHover(false), window, cx);
        view.handle(crate::msg::Msg::EdgeHover(true), window, cx);
        view.peek.snap(1.0);
    });
    browser.redraw(cx);
    (browser, first, other)
}

#[gpui::test]
fn floating_sidebar_split_keeps_the_current_tab_until_a_click_or_drop(cx: &mut TestAppContext) {
    let (browser, first, other) = floating_sidebar(cx);
    let row = browser.bounds(cx, selector("tab-row", &other)).unwrap();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(row.center(), MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        browser.active(),
        first,
        "the press leaves the visible page in place"
    );
    super::support::release(&mut visual, row.center());
    assert_eq!(browser.active(), other, "a click still switches to the tab");

    browser.act(cx, ardia_state::Action::ActivateTab { tab: first.clone() });
    browser.redraw(cx);
    let page = browser.bounds(cx, "page").unwrap();
    let edge = point(page.right() - px(24.), page.center().y);
    let row = browser.bounds(cx, selector("tab-row", &other)).unwrap();
    visual.simulate_mouse_down(row.center(), MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(edge, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        browser.active(),
        first,
        "starting a drag leaves the visible page in place"
    );
    super::support::release(&mut visual, edge);
    let state = browser.state();
    let split = state
        .split_of(first.as_str())
        .expect("split with the visible tab");
    assert_eq!(split.tab_ids(), vec![first, other]);
}

#[gpui::test]
fn floating_sidebar_split_aim_and_preview_begin_at_the_exposed_page_edge(cx: &mut TestAppContext) {
    let (browser, first, other) = floating_sidebar(cx);
    let page = browser.bounds(cx, "page").unwrap();
    let sidebar = browser.bounds(cx, "peek-sidebar").unwrap();
    let near = point(sidebar.right() + px(20.), page.center().y);
    let row = browser.bounds(cx, selector("tab-row", &other)).unwrap();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(row.center(), MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        row.center() + point(px(0.), px(16.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    visual.simulate_mouse_move(near, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        near + point(px(1.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let preview = browser.drawn(cx, "pane-drop-preview");
    assert!(preview.left() >= sidebar.right(), "{preview:?} {sidebar:?}");
    super::support::release(&mut visual, near);
    let state = browser.state();
    let split = state
        .split_of(first.as_str())
        .expect("split with the visible tab");
    assert_eq!(split.tab_ids(), vec![other, first]);
}

fn show_floating_sidebar(browser: &Browser, cx: &mut TestAppContext, shown: bool) {
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::EdgeHover(shown), window, cx);
        view.peek.snap(if shown { 1.0 } else { 0.0 });
    });
    browser.redraw(cx);
}

#[gpui::test]
fn a_floating_sidebar_sliding_over_a_still_pointer_takes_the_split_zone_away(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (browser, first, other) = floating_sidebar(cx);
    let window = browser.window.as_str().to_owned();
    let page = browser.bounds(cx, "page").unwrap();
    let sidebar = browser.bounds(cx, "peek-sidebar").unwrap();
    let row = browser.bounds(cx, selector("tab-row", &other)).unwrap();
    let under = point(sidebar.center().x, page.center().y);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(row.center(), MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        row.center() + point(px(0.), px(16.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    visual.simulate_mouse_move(
        point(page.right() - px(40.), page.center().y),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    show_floating_sidebar(&browser, cx, false);
    let mut visual = browser.visual(cx);
    for _ in 0..2 {
        visual.simulate_mouse_move(under, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
    assert_eq!(
        crate::sidebar::drag::with_drag(&window, |s| s.page_hover),
        crate::sidebar::drag::PageHover::Target,
        "with the sidebar away the page under the pointer offers a split"
    );
    show_floating_sidebar(&browser, cx, true);
    let mut visual = browser.visual(cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("peek-sidebar").is_some());
    assert_eq!(
        crate::sidebar::drag::with_drag(&window, |s| s.page_hover),
        crate::sidebar::drag::PageHover::Off,
        "the sidebar slid over the still pointer, so the page under it offers no split"
    );
    super::support::release(&mut visual, under);
    assert!(browser.state().split_of(first.as_str()).is_none());
}

#[gpui::test]
fn a_release_at_the_window_edge_over_a_flush_floating_sidebar_neither_splits_nor_tears_off(
    cx: &mut TestAppContext,
) {
    let (browser, first, other) = floating_sidebar(cx);
    browser.act(
        cx,
        ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("pageFrame", 0u8),
            from_sync: false,
        },
    );
    browser.redraw(cx);
    let page = browser.bounds(cx, "page").unwrap();
    let sidebar = browser.bounds(cx, "peek-sidebar").unwrap();
    let column = point(page.left() + px(0.5), page.center().y);
    assert_eq!(
        sidebar.left(),
        page.left(),
        "at a 0 pt frame the sidebar sits flush with the window edge, leaving no page column beside it"
    );
    assert!(
        page.contains(&column) && sidebar.contains(&column),
        "{page:?} {sidebar:?}"
    );
    let tabs_before = browser.tab_count();
    drag_row_and_release_unframed(&browser, cx, &other, column, column);
    assert!(browser.state().split_of(first.as_str()).is_none());
    assert_eq!(browser.tab_count(), tabs_before, "no tab tears off");
}
