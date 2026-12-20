use super::*;

pub fn link_left_rows(
    c: &Chrome,
) -> impl Fn(&DragMoveEvent<gpui::ExternalItems>, &mut Window, &mut App) + use<> {
    let key = c.window.id.as_str().to_owned();
    move |event, window, _| {
        if event.bounds.contains(&event.event.position) {
            external_left_rows(&key, window)
        }
    }
}

pub fn items_drop(
    window: &ardia_state::WindowId,
    index: Option<usize>,
    items: &gpui::ExternalItems,
) -> Option<Msg> {
    urls_drop(
        window,
        dropped_item_urls(items),
        ardia_state::NewTab {
            background: true,
            index,
            ..ardia_state::NewTab::default()
        },
    )
}

fn strip_items_drop(
    window: &ardia_state::WindowId,
    state: &ardia_state::BrowserState,
    index: Option<usize>,
    items: &gpui::ExternalItems,
) -> Option<Msg> {
    let index = index.or_else(|| next_to_current_index(state, window.as_str()));
    items_drop(window, index, items)
}

fn next_to_current_index(state: &ardia_state::BrowserState, window: &str) -> Option<usize> {
    if ardia_state::strip_mode::new_tab_position_in(state, window)
        != ardia_state::settings::NewTabPosition::NextToCurrent
    {
        return None;
    }
    let w = state.window(window)?;
    let regular = |id: &TabId| {
        !state.in_pinned_container(id.as_str())
            && state
                .tab(id.as_str())
                .is_some_and(|t| t.profile_id == w.profile_id)
    };
    match w.active_tab_ids.get(&w.profile_id).filter(|a| regular(a)) {
        Some(active) => {
            let panes = state
                .split_of(active.as_str())
                .map_or_else(|| vec![active.clone()], |s| s.tab_ids());
            panes
                .iter()
                .filter_map(|p| w.tab_ids.iter().position(|t| t == p))
                .max()
                .map(|i| i + 1)
        }
        None => Some(
            w.tab_ids
                .iter()
                .position(regular)
                .unwrap_or(w.tab_ids.len()),
        ),
    }
}

pub fn row_items_drop(
    window: &ardia_state::WindowId,
    state: &ardia_state::BrowserState,
    spot: Option<(usize, TabId)>,
    items: &gpui::ExternalItems,
) -> Option<Msg> {
    let (index, target) = spot.unzip();
    let target = target.as_ref();
    let group = target
        .and_then(|t| state.group_of(t.as_str()))
        .map(|g| g.id.clone());
    let pin = target
        .and_then(|t| state.tab(t.as_str()))
        .and_then(|t| t.pin.clone())
        .filter(TabPin::is_row);
    urls_drop(
        window,
        dropped_item_urls(items),
        ardia_state::NewTab {
            background: true,
            index,
            pin,
            group,
            ..ardia_state::NewTab::default()
        },
    )
}

fn folder_items_drop(
    window: &ardia_state::WindowId,
    group: GroupId,
    items: &gpui::ExternalItems,
) -> Option<Msg> {
    urls_drop(
        window,
        dropped_item_urls(items),
        ardia_state::NewTab {
            background: true,
            group: Some(group),
            ..ardia_state::NewTab::default()
        },
    )
}

fn pinned_items_drop(
    window: &ardia_state::WindowId,
    index: Option<usize>,
    items: &gpui::ExternalItems,
    pin: TabPin,
) -> Option<Msg> {
    urls_drop(
        window,
        dropped_item_urls(items),
        ardia_state::NewTab {
            background: true,
            index,
            pin: Some(pin),
            ..ardia_state::NewTab::default()
        },
    )
}

pub(super) fn urls_drop(
    window: &ardia_state::WindowId,
    urls: Vec<String>,
    place: ardia_state::NewTab,
) -> Option<Msg> {
    let urls = distinct_urls(urls);
    if urls.is_empty() {
        return None;
    }
    Some(Msg::Stores(
        urls.into_iter()
            .enumerate()
            .map(|(i, url)| Action::NewTab {
                window: window.clone(),
                tab: ardia_state::NewTab {
                    url: Some(url),
                    background: place.background || i > 0,
                    index: place.index.map(|at| at + i),
                    ..place.clone()
                },
            })
            .collect(),
    ))
}

pub fn sidebar_link_drop(
    c: &Chrome,
) -> impl Fn(&gpui::ExternalItems, &mut Window, &mut App) + use<> {
    let emit = c.emit.clone();
    let window_id = c.window.id.clone();
    let store = c.host.store().clone();
    move |items, window, cx| {
        let state = store.snapshot();
        let Some(w) = state.window(window_id.as_str()) else {
            return;
        };
        let spot = external_spot(window_id.as_str(), &w.tab_ids);
        let msg = match spot {
            Some(spot) => row_items_drop(&window_id, &state, Some(spot), items),
            None => items_drop(&window_id, Some(w.tab_ids.len()), items),
        };
        if let Some(msg) = msg {
            emit.send(msg, window, cx);
        }
        window.refresh();
    }
}

pub fn tile_link_drop(c: &Chrome) -> impl Fn(&gpui::ExternalItems, &mut Window, &mut App) + use<> {
    let emit = c.emit.clone();
    let window_id = c.window.id.clone();
    move |items, window, cx| {
        external_index(window_id.as_str(), &[]);
        if let Some(msg) = pinned_items_drop(&window_id, None, items, TabPin::TILE) {
            emit.send(msg, window, cx);
        }
        window.refresh();
    }
}

pub fn strip_link_drop(c: &Chrome) -> impl Fn(&gpui::ExternalItems, &mut Window, &mut App) + use<> {
    let emit = c.emit.clone();
    let window = c.window.id.clone();
    let store = c.host.store().clone();
    move |items, w, cx| {
        let index = crate::sidebar::strip_drag::external_dropped(&window);
        if let Some(msg) = strip_items_drop(&window, &store.snapshot(), index, items) {
            emit.send(msg, w, cx);
        }
    }
}

pub fn folder_link_drop(
    c: &Chrome,
    group: &GroupId,
) -> impl Fn(&gpui::ExternalItems, &mut Window, &mut App) + use<> {
    let emit = c.emit.clone();
    let window_id = c.window.id.clone();
    let group = group.clone();
    move |items, window, cx| {
        external_index(window_id.as_str(), &[]);
        if let Some(msg) = folder_items_drop(&window_id, group.clone(), items) {
            emit.send(msg, window, cx);
        }
        window.refresh();
    }
}
