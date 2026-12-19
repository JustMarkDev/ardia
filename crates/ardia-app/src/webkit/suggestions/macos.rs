use std::rc::Rc;

use ardia_state::TabId;

use crate::coordinator::AppCoordinator;
use crate::webkit::services;
use ardia_webkit::dropdown::{self, Handlers, Row};

pub(crate) use ardia_webkit::dropdown::close;

pub(crate) fn frame_secure(tab: &TabId, key: &str) -> bool {
    services::frame_is_secure(tab, key)
        && services::page_url(tab).is_some_and(|u| u.starts_with("https:"))
        && services::page_secure(tab)
}

pub(crate) fn state() -> (bool, bool) {
    (dropdown::is_shown(), dropdown::selected_row().is_some())
}

pub(crate) fn show(
    app: &AppCoordinator,
    tab: &TabId,
    rows: Vec<Row>,
    rect: (f64, f64, f64, f64),
    pick: fn(&AppCoordinator, &TabId, Row),
    sync: fn(&TabId),
    dismiss: fn(),
) -> Result<(), ()> {
    let (web, field) = services::web_rect(tab, rect.0, rect.1, rect.2, rect.3).ok_or(())?;
    let me = app.weak();
    let pick_tab = tab.clone();
    let select_tab = tab.clone();
    let dismiss_tab = tab.clone();
    let handlers = Handlers {
        on_pick: Rc::new(move |row| {
            if let Some(app) = me.upgrade() {
                pick(&app, &pick_tab, row);
            }
        }),
        on_select: Rc::new(move || sync(&select_tab)),
        on_dismiss: Rc::new(move || {
            sync(&dismiss_tab);
            dismiss();
        }),
    };
    if !dropdown::show(rows, field, &web, handlers) {
        return Err(());
    }
    sync(tab);
    Ok(())
}

pub(crate) fn key(key: &str, pick: impl FnOnce(Row), close: impl FnOnce()) {
    if !dropdown::is_shown() {
        return;
    }
    match key {
        "down" => dropdown::move_selection(1),
        "up" => dropdown::move_selection(-1),
        "enter" => match dropdown::selected_row() {
            Some(row) => pick(row),
            None => close(),
        },
        _ => close(),
    }
}
