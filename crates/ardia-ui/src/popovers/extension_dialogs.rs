use ardia_theme::tokens::{TypeSize, radius, space};
use gpui::{
    AnyElement, IntoElement, ObjectFit, ParentElement, SharedString, Styled, div, img, prelude::*,
};

use crate::host_data::{ExtensionInstallView, ExtensionList};
use crate::msg::Msg;
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::controls::{ButtonKind, Checkbox, PushButton};
use crate::primitives::list::ListRowState;
use crate::primitives::sheets::{dialog_actions, dialog_title, panel_surface};
use crate::primitives::tokens::shadow;
use crate::scale::px;
use crate::window::chrome::Chrome;

pub const DIALOG_WIDTH: f32 = 420.0;
pub const EXTENSION_ICON: f32 = 36.0;
pub const PERMISSIONS_MAX_HEIGHT: f32 = 180.0;
pub const PIN_LIST_MAX_HEIGHT: f32 = 300.0;
pub const NO_PERMISSIONS: &str = "This extension requires no special permissions.";
pub const PIN_SUBTITLE: &str = "Pinned extensions appear in the toolbar, next to the address.";

fn dialog(
    c: &Chrome,
    id: &'static str,
    dismiss: Msg,
    body: Vec<AnyElement>,
    actions: Vec<AnyElement>,
) -> AnyElement {
    let p = c.p;

    div()
        .id(id)
        .debug_selector(move || id.into())
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .child(
            crate::primitives::sheets::Dialog::backdrop("dialog-scrim", p.scrim)
                .on_click(c.emit.click(dismiss)),
        )
        .child(
            panel_surface(p, radius::sheet(), shadow::DIALOG)
                .id("dialog-surface")
                .occlude()
                .on_mouse_down(gpui::MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .w(px(DIALOG_WIDTH))
                .p(px(space::XXL))
                .text_color(p.text)
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .flex()
                .flex_col()
                .children(body)
                .child(dialog_actions(None, None, actions, p)),
        )
        .into_any_element()
}

fn send(
    c: &Chrome,
    msg: Msg,
) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    let emit = c.emit.clone();
    move |_, window, cx| emit.send(msg.clone(), window, cx)
}

pub fn install_dialog(c: &Chrome, install: &ExtensionInstallView) -> AnyElement {
    let p = c.p;
    let cancel = Msg::ResolveInstall {
        request: install.request_id.clone(),
        accepted: false,
    };
    let accept = Msg::ResolveInstall {
        request: install.request_id.clone(),
        accepted: true,
    };
    let glyph = install.icon.clone().map(|icon| {
        img(icon)
            .size(px(EXTENSION_ICON))
            .flex_none()
            .object_fit(ObjectFit::Contain)
            .into_any_element()
    });
    let mut body = vec![dialog_title(install.title(), None, glyph, p).into_any_element()];
    if install.permissions.is_empty() {
        body.push(
            div()
                .mt(px(space::XL))
                .text_size(px(TypeSize::Body.points()))
                .text_color(p.text_secondary)
                .child(NO_PERMISSIONS)
                .into_any_element(),
        );
    } else {
        body.push(
            div()
                .mt(px(space::XL))
                .mb(px(space::S))
                .text_size(px(TypeSize::Body.points()))
                .child(crate::i18n::t("It can:"))
                .into_any_element(),
        );
        body.push(
            div()
                .id("install-permissions")
                .max_h(px(PERMISSIONS_MAX_HEIGHT))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(install.permissions.iter().map(|warning| {
                    div()
                        .mb(px(space::XS))
                        .flex()
                        .gap(px(space::M))
                        .text_size(px(TypeSize::Body.points()))
                        .text_color(p.text_secondary)
                        .child("•")
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(SharedString::from(warning.clone())),
                        )
                }))
                .into_any_element(),
        );
    }
    dialog(
        c,
        "extension-install",
        cancel.clone(),
        body,
        vec![
            PushButton::new("install-cancel", "Cancel", p)
                .on_click(send(c, cancel))
                .into_any_element(),
            PushButton::new("install-accept", install.action(), p)
                .kind(ButtonKind::Primary)
                .on_click(send(c, accept))
                .into_any_element(),
        ],
    )
}

pub fn pin_dialog(c: &Chrome, list: &ExtensionList) -> AnyElement {
    let p = c.p;
    let enabled = list.menu();
    let mut body =
        vec![dialog_title("Pin Extensions", Some(PIN_SUBTITLE.into()), None, p).into_any_element()];
    if enabled.is_empty() {
        body.push(
            div()
                .mt(px(space::L))
                .text_size(px(TypeSize::Body.points()))
                .text_color(p.text_tertiary)
                .child(crate::i18n::t("No extensions are turned on."))
                .into_any_element(),
        );
    } else {
        let count = enabled.len();
        body.push(
            div()
                .id("pin-list")
                .mt(px(space::L))
                .max_h(px(PIN_LIST_MAX_HEIGHT))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(enabled.into_iter().enumerate().map(|(index, item)| {
                    let toggle = Msg::PinExtension {
                        extension: item.id.clone(),
                        pinned: !item.pinned,
                    };
                    let key = item.id.clone();
                    let hover = p.row_hover;
                    ListRowState::default()
                        .in_sheet(p, index == 0, index + 1 == count)
                        .id(SharedString::from(format!("pin-row:{}", item.id)))
                        .a11y_raw(Role::CheckBox, SharedString::from(item.name.clone()))
                        .a11y_toggled(item.pinned)
                        .debug_selector(move || format!("pin-row:{key}"))
                        .py(px(space::M))
                        .px(px(space::L))
                        .flex_none()
                        .gap(px(space::ML))
                        .cursor_pointer()
                        .hover(move |row| row.bg(hover))
                        .on_click(send(c, toggle.clone()))
                        .child(
                            Checkbox::new(
                                SharedString::from(format!("pin-box:{}", item.id)),
                                item.pinned,
                                "",
                                p,
                            )
                            .on_toggle({
                                let emit = c.emit.clone();
                                move |_, window, cx| {
                                    cx.stop_propagation();
                                    emit.send(toggle.clone(), window, cx)
                                }
                            }),
                        )
                        .children(item.icon.clone().map(|icon| {
                            img(icon)
                                .size(px(16.))
                                .flex_none()
                                .object_fit(ObjectFit::Contain)
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(TypeSize::Body.points()))
                                .child(SharedString::from(item.name.clone())),
                        )
                }))
                .into_any_element(),
        );
    }
    dialog(
        c,
        "pin-extensions",
        Msg::PinDialog(false),
        body,
        vec![
            PushButton::new("pin-done", "Done", p)
                .kind(ButtonKind::Primary)
                .on_click(send(c, Msg::PinDialog(false)))
                .into_any_element(),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_prompts_use_the_old_titles() {
        let mut install = ExtensionInstallView {
            request_id: "r".into(),
            name: "Dark Reader".into(),
            kind: String::new(),
            icon: None,
            permissions: Vec::new(),
        };
        assert_eq!(install.title(), "Add “Dark Reader”?");
        assert_eq!(install.action(), "Add Extension");
        install.kind = "re-enable".into();
        assert_eq!(install.title(), "Turn “Dark Reader” back on?");
        assert_eq!(install.action(), "Turn On");
        install.kind = "permissions".into();
        assert_eq!(install.title(), "“Dark Reader” needs new permissions");
        assert_eq!(install.action(), "Allow");
    }
}
