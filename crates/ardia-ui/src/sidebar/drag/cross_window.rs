use super::*;
use crate::sidebar::strip_drag::{self, Landing, Release};
use ardia_state::WindowId;

pub fn track_cross_window<E: InteractiveElement>(root: E, c: &Chrome) -> E {
    let source = c.window.id.clone();
    let store = c.host.store().clone();
    let emit = c.emit.clone();
    let release = {
        let window = source.clone();
        let store = store.clone();
        let emit = emit.clone();
        move |event: &gpui::MouseUpEvent, win: &mut Window, cx: &mut App| {
            if event.button == gpui::MouseButton::Left {
                land_cross(&window, &store, &emit, win, cx);
            }
        }
    };
    root.on_drag_move::<TabDrag>(move |event, win, cx| {
        note_cross_move(&source, &store, &emit, event, win, cx);
    })
    .capture_any_mouse_up(release.clone())
    .on_mouse_up_out(gpui::MouseButton::Left, release)
}

fn note_cross_move(
    window: &WindowId,
    store: &Arc<ardia_state::BrowserStore>,
    emit: &Emit,
    event: &DragMoveEvent<TabDrag>,
    win: &mut Window,
    cx: &mut App,
) {
    if split_row_id(&event.drag(cx).tab).is_some() {
        return;
    }
    if cx.compositor_name() == crate::window::WAYLAND_COMPOSITOR {
        let position = event.event.position;
        if Bounds::new(Point::default(), win.viewport_size()).contains(&position) {
            return;
        }
        let Some(target) = win.start_tab_drag() else {
            return;
        };
        let tab = event.drag(cx).tab.clone();
        let tabs = carried_tabs(window.as_str(), &tab);
        end(window.as_str());
        let at = crate::scale::logical_point(position);
        strip_drag::cancel_local(window);
        cx.stop_active_drag(win);
        let source = window.clone();
        let store = Arc::clone(store);
        let emit = emit.clone();
        win.spawn(cx, async move |cx| {
            let Ok(target) = target.await else { return };
            let Some(release) = surface_release(tab, at, target, cx) else {
                return;
            };
            let _ = cx.update(|win, cx| {
                let Some(message) = surface_drop(&source, &store.snapshot(), tabs, release) else {
                    return;
                };
                emit.send(message, win, cx);
                cx.refresh_windows();
            });
        })
        .detach();
        return;
    }
    let b = win.bounds();
    let at = (
        crate::scale::points(b.origin.x + event.event.position.x),
        crate::scale::points(b.origin.y + event.event.position.y),
    );
    let tab = event.drag(cx).tab.clone();
    if strip_drag::moved(window, &tab, at) {
        cx.refresh_windows();
    }
}

fn land_cross(
    window: &WindowId,
    store: &Arc<ardia_state::BrowserStore>,
    emit: &Emit,
    win: &mut Window,
    cx: &mut App,
) {
    let Some(release) = strip_drag::release(window, &store.snapshot().focus_order) else {
        return;
    };
    let tab = match &release {
        Release::Across(landing) => &landing.tab,
        Release::Outside { tab, .. } => tab,
    };
    let tabs = carried_tabs(window.as_str(), tab);
    end(window.as_str());
    emit.send(cross_message(&store.snapshot(), release, tabs), win, cx);
    cx.refresh_windows();
}

fn surface_release(
    tab: TabId,
    at: (f32, f32),
    target: Option<gpui::PointerTarget>,
    cx: &impl gpui::AppContext,
) -> Option<Release> {
    let Some((handle, position)) = target else {
        return Some(Release::Outside { tab, at });
    };
    handle
        .read::<crate::BrowserWindowView, _, _>(cx, |view, cx| {
            let view = view.read(cx);
            let window = view.window_id();
            let index = surface_index(view.state(), window, crate::scale::logical_point(position));
            Release::Across(Landing {
                tab,
                window: window.clone(),
                index,
            })
        })
        .ok()
}

fn surface_index(
    state: &ardia_state::BrowserState,
    window: &WindowId,
    at: (f32, f32),
) -> Option<usize> {
    let ids = &state.window(window.as_str())?.tab_ids;
    if state.effective_layout(window.as_str()) == ardia_state::model::EffectiveLayout::TopStrip {
        let before = strip_target(window, at, state)?;
        return ids.iter().position(|id| *id == before);
    }
    ids.iter().position(|id| {
        !state
            .tab(id.as_str())
            .and_then(|t| t.pin.as_ref())
            .is_some_and(TabPin::is_tile)
            && crate::sidebar::list_motion::row_top(window.as_str(), id).is_some_and(|top| {
                crate::scale::points(Pixels::from(top)) + sidebar::row_height() / 2.0 > at.1
            })
    })
}

fn surface_drop(
    source: &WindowId,
    state: &ardia_state::BrowserState,
    tabs: Vec<TabId>,
    release: Release,
) -> Option<Msg> {
    if let Release::Across(landing) = &release {
        let destination = state.window(landing.window.as_str())?;
        if &landing.window == source
            && landing
                .index
                .and_then(|i| destination.tab_ids.get(i))
                .is_some_and(|id| tabs.contains(id))
        {
            return None;
        }
    }
    tabs.iter()
        .all(|id| {
            state
                .tab(id.as_str())
                .is_some_and(|tab| &tab.window_id == source)
        })
        .then(|| cross_message(state, release, tabs))
}

fn cross_message(state: &ardia_state::BrowserState, release: Release, tabs: Vec<TabId>) -> Msg {
    match release {
        Release::Across(landing) => {
            let last = tabs.last().cloned().unwrap_or_else(|| landing.tab.clone());
            let before = landing.index.and_then(|i| {
                state
                    .window(landing.window.as_str())
                    .and_then(|w| w.tab_ids.get(i).cloned())
            });
            let stays = state
                .tab(last.as_str())
                .is_some_and(|t| t.window_id == landing.window);
            let moved = Action::MoveTabs {
                tabs,
                window: landing.window,
                before,
            };
            let shown = stays.then_some(Action::ActivateTab { tab: last });
            Msg::Stores(std::iter::once(moved).chain(shown).collect())
        }
        Release::Outside { at, .. } => Msg::TearOff { tabs, at },
    }
}

fn strip_target(
    window: &WindowId,
    (x, y): (f32, f32),
    state: &ardia_state::BrowserState,
) -> Option<TabId> {
    let snapshot = strip_drag::take_snapshot(window)?;
    if y > snapshot.strip_bottom + strip_drag::INCOMING_REACH {
        return None;
    }
    snapshot
        .slots
        .iter()
        .filter(|slot| slot.left + slot.width / 2.0 >= x - snapshot.origin_x)
        .filter_map(|slot| slot.tabs.first())
        .find(|id| !state.in_pinned_container(id.as_str()))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn returning_to_a_carried_tab_preserves_the_source_order(cx: &mut gpui::TestAppContext) {
        use crate::tests::support::Browser;

        let source = Browser::open(cx);
        let first = source.active();
        let second = source.new_tab(cx, "https://second.test/");
        source.new_tab(cx, "https://third.test/");
        for index in 0..3 {
            let release = Release::Across(Landing {
                window: source.window.clone(),
                tab: first.clone(),
                index: Some(index),
            });
            let message = surface_drop(
                &source.window,
                &source.state(),
                vec![first.clone(), second.clone()],
                release,
            );
            assert_eq!(message.is_some(), index == 2);
        }
    }

    #[gpui::test]
    fn only_a_drop_in_its_own_window_asks_to_show_the_tab(cx: &mut gpui::TestAppContext) {
        use crate::tests::support::Browser;
        use ardia_state::windows::WindowKind;

        let source = Browser::open(cx);
        let tab = source.active();
        let other = source.host.open_window(WindowKind::Main, None).unwrap();
        for (window, asks) in [(source.window.clone(), true), (other, false)] {
            let release = Release::Across(Landing {
                window,
                tab: tab.clone(),
                index: None,
            });
            let Msg::Stores(actions) = cross_message(&source.state(), release, vec![tab.clone()])
            else {
                panic!("the drop moved nothing")
            };
            let shows = |a: &Action| matches!(a, Action::ActivateTab { .. });
            assert_eq!(actions.iter().any(shows), asks);
        }
    }

    #[gpui::test]
    fn wayland_drop_cancels_when_a_carried_tab_changes_windows(cx: &mut gpui::TestAppContext) {
        use crate::tests::support::Browser;
        use ardia_state::windows::WindowKind;

        let source = Browser::open(cx);
        let first = source.active();
        let tab = source.new_tab(cx, "https://moved.test/");
        let other = source.host.open_window(WindowKind::Main, None).unwrap();
        let drop = |tabs| {
            let release = Release::Outside {
                tab: tab.clone(),
                at: (1800., 100.),
            };
            surface_drop(&source.window, &source.state(), tabs, release)
        };
        assert!(drop(vec![tab.clone()]).is_some());
        source.act(
            cx,
            Action::MoveTab {
                tab: tab.clone(),
                window: other,
                index: 0,
            },
        );
        assert!(drop(vec![tab.clone()]).is_none());
        assert!(drop(vec![first, tab.clone()]).is_none());
    }

    #[gpui::test]
    fn wayland_drop_uses_the_entered_window_and_its_local_gap(cx: &mut gpui::TestAppContext) {
        use crate::tests::support::{Browser, tab_selector};
        use ardia_state::model::TabLayout;

        let target = Browser::open(cx);
        let second = target.new_tab(cx, "https://second.test/");
        let source = WindowId::new("source");
        let tab = TabId::new("dragged");
        let outside = (1800., 100.);
        for (layout, selector) in [
            (TabLayout::Sidebar, "tab-row"),
            (TabLayout::Top, "strip-tab"),
        ] {
            target.set_tab_layout(cx, layout);
            target.redraw(cx);
            target.settle_rows(cx);
            let row = target.drawn(cx, tab_selector(selector, &second));
            let position = row.origin + point(px(4.), px(4.));
            let rect = strip_drag::with(|c| c.windows[&target.window]);
            strip_drag::note_bounds(&source, rect);
            assert!(strip_drag::incoming(&target.window, &[]).is_none());
            let release = cx.update(|cx| {
                surface_release(
                    tab.clone(),
                    outside,
                    Some((target.handle.into(), position)),
                    cx,
                )
            });
            let Some(Release::Across(landing)) = release else {
                panic!("the drop tore off")
            };
            assert_eq!(landing.window, target.window);
            assert_eq!(landing.index, Some(1));
        }
        assert!(
            matches!(cx.update(|cx| surface_release(tab, outside, None, cx)), Some(Release::Outside { at, .. }) if at == outside)
        );
        strip_drag::forget_window(&source);
    }
}
