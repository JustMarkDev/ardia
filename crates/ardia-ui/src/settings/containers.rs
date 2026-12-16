use std::sync::Arc;

use ardia_state::profiles::{ColorChoice, Container};
use ardia_state::{Action, ProfileId};
use ardia_theme::ProfileColor;
use gpui::{
    AnyElement, Context, Entity, IntoElement, MouseButton, ParentElement, SharedString, Styled,
    Subscription, Window, div, prelude::*,
};

use crate::host::UiHost;
use crate::icon_picker::symbols::{SymbolWeight, icon_symbol, symbol};
use crate::icon_picker::tokens;
use crate::icon_picker::{IconPickerEvent, IconPickerView, PickerSetup, Room, near_anchor};
use crate::msg::Msg;
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::controls::{ButtonKind, IconButton, PushButton, profile_swatch, text_field};
use crate::primitives::icons::Icon;
use crate::primitives::sheets::{Dialog, dialog_actions, dialog_title, sheet_label, sheet_note};
use crate::primitives::text_input::{InputEvent, TextInput};
use crate::primitives::theme_bridge::hsla;
use crate::primitives::tokens::space;
use crate::primitives::tokens::{SheetSize, swatch, type_size};
use crate::profiles::PROFILE_SYMBOLS;
use crate::profiles::layer::{ProfilePlace, picker_actions};
use crate::scale::px;
use crate::settings::SettingsWindowView;
use crate::settings::panes::{self, ROW_MIN_HEIGHT, ROW_PAD_X, ROW_PAD_Y};
use crate::settings::rows::Row;
use crate::settings::subpages;

const CLOSE: &str = "settings:sheetClose";
const ADD: &str = "settings:containerAdd";
const ICON: &str = "settings:containerIcon";
const ICON_CLOSE: &str = "settings:containerIconClose";
const SAVE: &str = "settings:containerSave";
const EDIT: &str = "settings:containerEdit:";
const COLOR: &str = "settings:containerColor:";
const CLEAR: &str = "settings:containerClear:";
const REMOVE: &str = "settings:containerRemove:";
pub const COMMAND_PREFIX: &str = "settings:container";

pub struct ContainerSheet {
    pub(crate) profile: ProfileId,
    pub(crate) container: Option<ardia_state::ContainerId>,
    pub(crate) color: ColorChoice,
    pub(crate) icon: Option<String>,
    pub(crate) unnamed: bool,
    pub(crate) picker: Option<IconPicker>,
}

pub struct IconPicker {
    pub(crate) view: Entity<IconPickerView>,
    _events: Subscription,
}

pub fn section(view: &SettingsWindowView, row: &'static Row) -> AnyElement {
    let p = view.look.p;
    let Some(profile) = panes::selected_profile(view) else {
        return div().into_any_element();
    };
    let Some(found) = view.state.profile(profile.as_str()) else {
        return div().into_any_element();
    };
    let supported = crate::popovers::tab_menu_extras::TAB_CONTAINERS;
    let mut rows: Vec<AnyElement> = found
        .containers
        .iter()
        .map(|container| container_row(view, container, supported))
        .collect();
    if supported {
        rows.push(add_row(view, rows.is_empty()));
    } else {
        rows.push(
            subpages::row("container-unsupported", &p)
                .title("Tab containers aren\u{2019}t available on this system yet.")
                .into_any_element(),
        );
    }
    div()
        .id(SharedString::from(format!("setting:{}", row.id)))
        .debug_selector(move || format!("setting:{}", row.id))
        .child(crate::primitives::list::group(&p, rows).into_any_element())
        .into_any_element()
}

fn add_row(view: &SettingsWindowView, empty: bool) -> AnyElement {
    let p = view.look.p;
    let add = PushButton::new("container-add", "Add Container…", &p)
        .on_click(view.emit.click(Msg::Command(SharedString::new_static(ADD))));
    if empty {
        return subpages::row("container-none", &p)
            .title("No containers yet")
            .description("Add one to keep its site data apart.")
            .child(add)
            .into_any_element();
    }
    div()
        .flex()
        .justify_end()
        .px(px(ROW_PAD_X))
        .py(px(ROW_PAD_Y))
        .child(add)
        .into_any_element()
}

fn row_button(key: String, button: impl IntoElement) -> AnyElement {
    div()
        .debug_selector(move || key)
        .child(button)
        .into_any_element()
}

fn container_row(view: &SettingsWindowView, container: &Container, supported: bool) -> AnyElement {
    let p = view.look.p;
    let id = container.id.as_str().to_owned();
    let row_id = format!("container:{id}");
    let debug = row_id.clone();
    let remove = Msg::Command(SharedString::from(format!("{REMOVE}{id}")));
    div()
        .id(SharedString::from(row_id))
        .debug_selector(move || debug)
        .min_h(px(ROW_MIN_HEIGHT))
        .px(px(ROW_PAD_X))
        .py(px(ROW_PAD_Y))
        .flex()
        .items_center()
        .gap(px(space::ML))
        .child(
            div()
                .size(px(swatch::SIZE))
                .p(px(swatch::INSET + swatch::RING))
                .child(
                    div()
                        .size_full()
                        .rounded_full()
                        .bg(hsla(container.color.preset().spec().swatch)),
                ),
        )
        .child(icon_glyph(view, container.icon.as_deref()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(type_size::body()))
                .text_color(p.text)
                .child(SharedString::from(container.name.clone())),
        )
        .children(supported.then(|| {
            row_button(
                format!("container-clear:{id}"),
                PushButton::new(format!("container-clear:{id}"), "Clear Data\u{2026}", &p)
                    .on_click(
                        view.emit
                            .click(Msg::Command(SharedString::from(format!("{CLEAR}{id}")))),
                    ),
            )
        }))
        .children(supported.then(|| {
            row_button(
                format!("container-edit:{id}"),
                IconButton::new(
                    SharedString::from(format!("container-edit:{id}")),
                    Icon::Pencil,
                    &p,
                )
                .size(ardia_theme::tokens::icon_button::M)
                .tooltip("Edit", &p)
                .label(crate::i18n::tf("Edit {name}", &[("name", &container.name)]))
                .on_click(
                    view.emit
                        .click(Msg::Command(SharedString::from(format!("{EDIT}{id}")))),
                ),
            )
        }))
        .child(row_button(
            format!("container-remove:{id}"),
            IconButton::new(
                SharedString::from(format!("container-remove:{id}")),
                Icon::Trash,
                &p,
            )
            .size(ardia_theme::tokens::icon_button::M)
            .tooltip("Remove", &p)
            .label(crate::i18n::tf(
                "Remove {name}",
                &[("name", &container.name)],
            ))
            .on_click(view.emit.click(remove)),
        ))
        .into_any_element()
}

fn icon_glyph(view: &SettingsWindowView, icon: Option<&str>) -> AnyElement {
    match (icon_symbol(icon), icon) {
        (Some(name), _) => symbol(
            &*view.host,
            name,
            13.,
            18.,
            SymbolWeight::Semibold,
            view.look.p.text_secondary,
        ),
        (None, Some(text)) => div()
            .flex_none()
            .text_size(px(crate::primitives::tokens::type_size::body()))
            .child(SharedString::from(text.to_owned()))
            .into_any_element(),
        (None, None) => div().flex_none().w(px(18.)).into_any_element(),
    }
}

pub fn sheet(view: &SettingsWindowView) -> Vec<AnyElement> {
    let Some(sheet) = view.container_sheet.as_ref() else {
        return Vec::new();
    };
    let p = view.look.p;
    let (title, save) = if sheet.container.is_some() {
        ("Edit Container", "Save")
    } else {
        ("New Container", "Add")
    };
    let colors = ProfileColor::ALL.into_iter().map(|color| {
        let selected = sheet.color == ColorChoice::Preset(color);
        let key = color.key().to_owned();
        let debug = format!("container-color:{key}");
        profile_swatch(debug.clone(), color, selected)
            .debug_selector(move || debug)
            .on_click(
                view.emit
                    .click(Msg::Command(SharedString::from(format!("{COLOR}{key}")))),
            )
    });
    let dialog = Dialog::sheet("container-sheet", SheetSize::M, &p)
        .on_dismiss(
            view.emit
                .dismiss(Msg::Command(SharedString::new_static(CLOSE))),
        )
        .child(dialog_title(title, None, None, &p))
        .child(sheet_label(&p).child(crate::i18n::t("Name")))
        .child(
            text_field(&view.container_name, &p, sheet.unnamed)
                .debug_selector(|| "container-name-field".into()),
        )
        .when(sheet.unnamed, |this| {
            this.child(
                sheet_note(p.destructive)
                    .debug_selector(|| "container-error".into())
                    .child(crate::i18n::t("Enter a name.")),
            )
        })
        .child(sheet_label(&p).child(crate::i18n::t("Color")))
        .child(
            div()
                .id("container-colors")
                .a11y(Role::RadioGroup, "Container color")
                .flex()
                .flex_wrap()
                .gap(px(space::XS))
                .children(colors),
        )
        .child(
            div()
                .mt(px(space::L))
                .flex()
                .items_center()
                .gap(px(space::M))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(type_size::body()))
                        .text_color(p.text)
                        .child(crate::i18n::t("Icon")),
                )
                .child(icon_glyph(view, sheet.icon.as_deref()))
                .child(
                    PushButton::new(
                        "container-icon",
                        if sheet.icon.is_some() {
                            "Change…"
                        } else {
                            "Add…"
                        },
                        &p,
                    )
                    .on_click(
                        view.emit
                            .click(Msg::Command(SharedString::new_static(ICON))),
                    ),
                ),
        )
        .child(dialog_actions(
            None,
            None,
            [
                PushButton::new("container-cancel", "Cancel", &p)
                    .on_click(
                        view.emit
                            .click(Msg::Command(SharedString::new_static(CLOSE))),
                    )
                    .into_any_element(),
                PushButton::new("container-save", save, &p)
                    .kind(ButtonKind::Primary)
                    .on_click(
                        view.emit
                            .click(Msg::Command(SharedString::new_static(SAVE))),
                    )
                    .into_any_element(),
            ],
            &p,
        ))
        .into_any_element();
    let mut out = vec![dialog];
    if let Some(picker) = sheet.picker.as_ref() {
        let emit = view.emit.clone();
        out.push(
            div()
                .id("container-icon-layer")
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    emit.send(
                        Msg::Command(SharedString::new_static(ICON_CLOSE)),
                        window,
                        cx,
                    )
                })
                .child(picker.view.clone())
                .into_any_element(),
        );
    }
    out
}

impl SettingsWindowView {
    pub(crate) fn run_container_command(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if command == ADD {
            self.open_container_sheet(None, window, cx);
        } else if let Some(id) = command.strip_prefix(EDIT) {
            self.open_container_sheet(Some(id), window, cx);
        } else if let Some(id) = command.strip_prefix(CLEAR) {
            self.confirm_clear_container(id, window, cx);
        } else if let Some(id) = command.strip_prefix(REMOVE) {
            self.confirm_remove_container(id, window, cx);
        } else if let Some(key) = command.strip_prefix(COLOR) {
            self.pick_container_color(key, cx);
        } else if command == ICON {
            self.open_container_icon_picker(window, cx);
        } else if command == ICON_CLOSE {
            self.close_container_icon_picker(window, cx);
        } else if command == SAVE {
            self.save_container_sheet(window, cx);
        }
    }

    fn chosen_container(&self, id: &str) -> Option<(ProfileId, Container)> {
        let profile = panes::selected_profile(self)?;
        let container = self
            .state
            .profile(profile.as_str())?
            .containers
            .iter()
            .find(|c| c.id.as_str() == id)?
            .clone();
        Some((profile, container))
    }

    fn confirm_remove_container(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((profile, container)) = self.chosen_container(id) else {
            return;
        };
        let answer =
            self.host
                .confirm_attached(window, cx, remove_container_question(&container.name));
        let host = self.host.clone();
        cx.spawn(async move |_, _| {
            if answer.await.unwrap_or(false) {
                host.dispatch(Action::DeleteContainer {
                    profile,
                    container: container.id,
                });
            }
        })
        .detach();
    }

    fn confirm_clear_container(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((profile, container)) = self.chosen_container(id) else {
            return;
        };
        let answer =
            self.host
                .confirm_attached(window, cx, clear_container_question(&container.name));
        let host = self.host.clone();
        cx.spawn_in(window, async move |_, cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let cleared = host
                .clear_container_data(profile, container.id.clone())
                .await;
            if cleared == Ok(true) {
                return;
            }
            let shown = cx.update(|window, cx| {
                window.prompt(
                    gpui::PromptLevel::Critical,
                    &format!(
                        "\u{201c}{}\u{201d} couldn\u{2019}t be cleared",
                        container.name
                    ),
                    Some("Its site data is unchanged."),
                    &["OK"],
                    cx,
                )
            });
            if let Ok(shown) = shown {
                let _ = shown.await;
            }
        })
        .detach();
    }

    fn open_container_sheet(
        &mut self,
        container: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = panes::selected_profile(self) else {
            return;
        };
        let Some(found) = self.state.profile(profile.as_str()) else {
            return;
        };
        let (container_id, name, color, icon) = match container {
            Some(id) => {
                let Some(existing) = found.containers.iter().find(|c| c.id.as_str() == id) else {
                    return;
                };
                (
                    Some(existing.id.clone()),
                    existing.name.clone(),
                    existing.color.clone(),
                    existing.icon.clone(),
                )
            }
            None => (
                None,
                String::new(),
                ColorChoice::from(
                    ProfileColor::ALL[found.containers.len() % ProfileColor::ALL.len()],
                ),
                None,
            ),
        };
        self.container_name
            .update(cx, |input, cx| input.set_text(name, true, cx));
        self.container_sheet = Some(ContainerSheet {
            profile,
            container: container_id,
            color,
            icon,
            unnamed: false,
            picker: None,
        });
        cx.defer_in(window, |view, window, cx| {
            crate::primitives::text_input::focus_input(&view.container_name, window, cx);
        });
        cx.notify();
    }

    fn pick_container_color(&mut self, key: &str, cx: &mut Context<Self>) {
        if let (Some(sheet), Some(color)) =
            (self.container_sheet.as_mut(), ProfileColor::from_key(key))
        {
            sheet.color = ColorChoice::Preset(color);
        }
        cx.notify();
    }

    fn open_container_icon_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self
            .container_sheet
            .as_ref()
            .map(|sheet| sheet.icon.clone())
        else {
            return;
        };
        let viewport = window.viewport_size();
        let room = Room {
            width: crate::scale::points(viewport.width),
            height: crate::scale::points(viewport.height),
        };
        let setup = PickerSetup {
            current: current.clone(),
            symbols: PROFILE_SYMBOLS,
            actions: picker_actions(ProfilePlace::Settings, current.as_deref()),
            place: near_anchor(None, tokens::height(true), room),
            p: self.look.p,
        };
        let host: Arc<dyn UiHost> = Arc::clone(&self.host);
        let view = cx.new(|cx| IconPickerView::new(host, setup, window, cx));
        let events = cx.subscribe_in(&view, window, Self::on_container_icon);
        if let Some(sheet) = self.container_sheet.as_mut() {
            sheet.picker = Some(IconPicker {
                view,
                _events: events,
            });
        }
        cx.notify();
    }

    fn close_container_icon_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sheet) = self.container_sheet.as_mut() {
            sheet.picker = None;
        }
        crate::primitives::text_input::focus_input(&self.container_name, window, cx);
        cx.notify();
    }

    fn on_container_icon(
        &mut self,
        _: &Entity<IconPickerView>,
        event: &IconPickerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(sheet) = self.container_sheet.as_mut()
            && let IconPickerEvent::Choose(icon) = event
        {
            sheet.icon = icon.clone();
        }
        self.close_container_icon_picker(window, cx);
    }

    pub(crate) fn on_container_name(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Submit(_) => self.save_container_sheet(window, cx),
            InputEvent::Cancel => self.dismiss_top(window, cx),
            InputEvent::Changed { .. } => {
                if let Some(sheet) = self.container_sheet.as_mut() {
                    sheet.unnamed = false;
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    fn save_container_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.container_name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            if let Some(sheet) = self.container_sheet.as_mut() {
                sheet.unnamed = true;
                crate::primitives::text_input::focus_input(&self.container_name, window, cx);
                cx.notify();
            }
            return;
        }
        let Some(sheet) = self.container_sheet.take() else {
            return;
        };
        let action = match sheet.container {
            Some(container) => Action::UpdateContainer {
                profile: sheet.profile,
                container,
                name,
                color: sheet.color,
                icon: sheet.icon,
            },
            None => Action::CreateContainer {
                profile: sheet.profile,
                name,
                color: sheet.color,
                icon: sheet.icon,
            },
        };
        self.host.dispatch(action);
        self.close_sheets(window, cx);
    }
}

pub fn clear_container_question(name: &str) -> crate::host::Confirmation {
    crate::host::Confirmation {
        title: format!("Clear data for \u{201c}{name}\u{201d}?"),
        message: "Sites in this container will forget their cookies, storage, and cached files. Its tabs and your other containers stay as they are.".to_owned(),
        confirm: "Clear Data".to_owned(),
        destructive: true,
    }
}

pub fn remove_container_question(name: &str) -> crate::host::Confirmation {
    crate::host::Confirmation {
        title: format!("Remove \u{201c}{name}\u{201d}?"),
        message: "Its cookies, storage, and cached files are deleted. Its open tabs stay open with the profile\u{2019}s regular data.".to_owned(),
        confirm: "Remove Container".to_owned(),
        destructive: true,
    }
}
