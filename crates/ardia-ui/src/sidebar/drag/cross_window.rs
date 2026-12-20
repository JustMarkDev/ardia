use super::*;
use crate::sidebar::strip_drag::{self, Landing, Release};
use ardia_state::WindowId;

pub fn note_cross_move(
    window: &WindowId,
    event: &DragMoveEvent<TabDrag>,
    win: &mut Window,
    cx: &mut App,
) {
    if split_row_id(&event.drag(cx).tab).is_some() {
        return;
    }
    if cx.compositor_name() == crate::window::WAYLAND_COMPOSITOR {
        moved_on_surface(window, &event.drag(cx).tab);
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

pub fn land_cross(
    window: &WindowId,
    store: &Arc<ardia_state::BrowserStore>,
    emit: &Emit,
    win: &mut Window,
    cx: &mut App,
) {
    if let Some(tab) = take_surface_drag(window) {
        let position = win.mouse_position();
        if Bounds::new(Point::default(), win.viewport_size()).contains(&position) {
            return;
        }
        let tabs = carried_tabs(window.as_str(), &tab);
        end(window.as_str());
        let at = crate::scale::logical_point(position);
        let Some(target) = win.pointer_after_release() else {
            return;
        };
        let source = window.clone();
        let store = Arc::clone(store);
        let emit = emit.clone();
        win.spawn(cx, async move |cx| {
            let Ok(target) = target.await else { return };
            let _ = cx.update(|win, cx| {
                let release = surface_release(tab, at, target, cx);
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
    cx: &App,
) -> Release {
    let Some((view, position)) = target.and_then(|(handle, position)| {
        let view = handle
            .downcast::<crate::BrowserWindowView>()?
            .read(cx)
            .ok()?;
        Some((view, position))
    }) else {
        return Release::Outside { tab, at };
    };
    let window = view.window_id();
    let index = surface_index(view.state(), window, crate::scale::logical_point(position));
    Release::Across(Landing {
        tab,
        window: window.clone(),
        index,
    })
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
            Msg::Stores(vec![
                Action::MoveTabs {
                    tabs,
                    window: landing.window,
                    before,
                },
                Action::ActivateTab { tab: last },
            ])
        }
        Release::Outside { at, .. } => Msg::TearOff { tabs, at },
    }
}

fn moved_on_surface(window: &WindowId, tab: &TabId) {
    strip_drag::with(|c| {
        c.tab = Some(tab.clone());
        c.from = Some(window.clone());
        c.point = None;
    });
}

fn take_surface_drag(window: &WindowId) -> Option<TabId> {
    strip_drag::with(|c| {
        if c.from.as_ref() != Some(window) || c.point.is_some() {
            return None;
        }
        c.from = None;
        c.inserts.clear();
        c.tab.take()
    })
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
            moved_on_surface(&source, &tab);
            assert!(strip_drag::incoming(&target.window, &[]).is_none());
            let dragged = take_surface_drag(&source).unwrap();
            let release = cx.update(|cx| {
                surface_release(dragged, outside, Some((target.handle.into(), position)), cx)
            });
            let Release::Across(landing) = release else {
                panic!("the drop tore off")
            };
            assert_eq!(landing.window, target.window);
            assert_eq!(landing.index, Some(1));
            assert!(take_surface_drag(&source).is_none());
        }
        assert!(
            matches!(cx.update(|cx| surface_release(tab, outside, None, cx)), Release::Outside { at, .. } if at == outside)
        );
        strip_drag::forget_window(&source);
    }
}
