use gpui::{AnyElement, Context, ParentElement, SharedString, Styled, Window, div, prelude::*};

use super::{advanced_menu_items, button, cmd, more_menu_items, no_icloud};
use crate::host::NativeMenuItem;
use crate::msg::Msg;
use crate::primitives::controls::ButtonKind;
use crate::settings::SettingsWindowView;
use crate::settings::panes::{FittedItem, ItemState, fitted_menu, menu_trigger};
use crate::sync_api::FolderInfo;

pub(super) const MORE_MENU: &str = "sync-more-menu";
pub(super) const ADVANCED_MENU: &str = "sync-advanced-menu";
pub(super) const KIT_MENU: &str = "sync-kit-more-menu";
const IN_WINDOW_MENU_WIDTH: f32 = 280.;

pub(super) fn more_items(info: Option<&FolderInfo>) -> Vec<NativeMenuItem> {
    more_menu_items(info.is_some_and(|i| i.has_sync_data), no_icloud(info))
}

pub(super) fn advanced_items(locked: bool, info: Option<&FolderInfo>) -> Vec<NativeMenuItem> {
    advanced_menu_items(
        locked,
        info.is_some_and(|i| i.exists && crate::sync_api::google_drive_account(&i.path).is_none()),
    )
}

fn in_window_items(items: Vec<NativeMenuItem>) -> Vec<FittedItem> {
    let mut separated = false;
    let mut fitted = Vec::new();
    for item in items {
        if item.separator {
            separated = true;
            continue;
        }
        fitted.push(FittedItem {
            id: SharedString::from(format!("sync-menu:{}", item.id)),
            label: item.title.into(),
            checked: item.checked,
            msgs: vec![Msg::Command(SharedString::from(cmd(&format!(
                "menu:{}",
                item.id
            ))))],
            separated: std::mem::take(&mut separated),
            state: ItemState {
                disabled: !item.enabled,
                ..Default::default()
            },
            ..Default::default()
        });
    }
    fitted
}

pub(super) fn menu_button(
    view: &SettingsWindowView,
    id: &'static str,
    title: &'static str,
    command: &str,
    menu: &'static str,
    items: impl FnOnce() -> Vec<NativeMenuItem>,
) -> AnyElement {
    let open = view.menu.as_deref() == Some(menu);
    let anchor = SharedString::new_static(menu);
    div()
        .relative()
        .child(button(
            view,
            id,
            title,
            ButtonKind::Plain,
            false,
            cmd(command),
        ))
        .child(menu_trigger(view, anchor.clone(), open))
        .when(open, |this| {
            this.child(fitted_menu(
                view,
                anchor,
                IN_WINDOW_MENU_WIDTH,
                in_window_items(items()),
            ))
        })
        .into_any_element()
}

pub fn close_menu(
    view: &mut SettingsWindowView,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) -> bool {
    let open = view
        .menu
        .as_deref()
        .is_some_and(|menu| [MORE_MENU, ADVANCED_MENU, KIT_MENU].contains(&menu));
    if open {
        view.handle(Msg::CloseOverlays, window, cx);
    }
    open
}
