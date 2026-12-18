use gpui::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*};

use crate::look::Palette;
use crate::msg::Msg;
use crate::primitives::controls::PopUp;
use crate::scale::px;
use crate::settings::SettingsWindowView;
use crate::settings::panes::{
    FittedItem, ItemState, fitted_menu, fitted_menu_command, menu_trigger,
};

use super::COMMAND;

pub fn command(verb: &str, argument: &str) -> Msg {
    Msg::Command(SharedString::from(if argument.is_empty() {
        format!("{COMMAND}{verb}")
    } else {
        format!("{COMMAND}{verb}:{argument}")
    }))
}

pub fn section_header(
    view: &SettingsWindowView,
    anchor: Option<&'static str>,
    title: &'static str,
    description: Option<&'static str>,
) -> AnyElement {
    section_header_with(view, anchor, title, description, None)
}

pub fn section_header_with(
    view: &SettingsWindowView,
    anchor: Option<&'static str>,
    title: &'static str,
    description: Option<&'static str>,
    action: Option<AnyElement>,
) -> AnyElement {
    use crate::primitives::list::{group_header_gap, group_header_title};
    use crate::primitives::reveal_highlight::{RevealFit, reveal_highlight};
    let p = view.look.p;
    let glow = anchor.map_or(0.0, |id| view.flash_glow(id));
    let header = group_header_title(&p, title, description.map(Into::into))
        .when_some(anchor, |this, id| {
            this.debug_selector(move || format!("setting:{id}"))
        })
        .children(action);
    group_header_gap(div().child(reveal_highlight(
        header,
        RevealFit::Around {
            corner: crate::primitives::tokens::radius::card(),
        },
        glow,
        &p,
    )))
    .into_any_element()
}

pub struct RowSpec {
    pub id: SharedString,
    pub anchor: Option<&'static str>,
    pub icon: Option<AnyElement>,
    pub title: Option<AnyElement>,
    pub description: Option<SharedString>,
    pub controls: Vec<AnyElement>,
}

impl RowSpec {
    pub fn new(id: impl Into<SharedString>) -> RowSpec {
        RowSpec {
            id: id.into(),
            anchor: None,
            icon: None,
            title: None,
            description: None,
            controls: Vec::new(),
        }
    }

    pub fn anchor(mut self, anchor: &'static str) -> RowSpec {
        self.anchor = Some(anchor);
        self
    }

    pub fn icon(mut self, icon: impl IntoElement) -> RowSpec {
        self.icon = Some(icon.into_any_element());
        self
    }

    pub fn title(self, title: impl Into<SharedString>) -> RowSpec {
        self.title_verbatim(crate::i18n::shared(title.into()))
    }

    pub fn title_verbatim(mut self, title: impl Into<SharedString>) -> RowSpec {
        let title: SharedString = title.into();
        self.title = Some(
            crate::settings::panes::body_text()
                .child(title)
                .into_any_element(),
        );
        self
    }

    pub fn title_element(mut self, title: impl IntoElement) -> RowSpec {
        self.title = Some(title.into_any_element());
        self
    }

    pub fn description(mut self, description: Option<impl Into<SharedString>>) -> RowSpec {
        self.description = description.map(Into::into);
        self
    }

    pub fn control(mut self, control: impl IntoElement) -> RowSpec {
        self.controls.push(control.into_any_element());
        self
    }

    pub fn render(self, view: &SettingsWindowView) -> AnyElement {
        let p = view.look.p;
        let glow = self.anchor.map_or(0.0, |id| view.flash_glow(id));
        let selector = self.id.clone();
        let row = crate::primitives::list::Row::new(self.id, &p)
            .reveal(glow)
            .when_some(self.icon, |this, icon| this.icon(icon))
            .when_some(self.title, |this, title| this.title_element(title))
            .when_some(self.description, |this, text| this.description(text))
            .when(!self.controls.is_empty(), |this| {
                this.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(crate::primitives::tokens::space::M))
                        .children(self.controls),
                )
            });
        div()
            .debug_selector(move || selector.to_string())
            .child(row)
            .into_any_element()
    }
}

pub fn group(p: &Palette, rows: Vec<AnyElement>) -> AnyElement {
    crate::primitives::list::group(p, rows).into_any_element()
}

pub fn block(rows: Vec<&'static str>, element: AnyElement) -> crate::settings::panes::Block {
    crate::settings::panes::Block { rows, element }
}

#[derive(Clone)]
pub struct Choice {
    pub label: SharedString,
    pub checked: bool,
    pub separator_before: bool,
    pub enabled: bool,
    pub destructive: bool,
    pub verbatim: bool,
    pub icon: Option<crate::primitives::icons::Icon>,
    pub swatch: Option<ardia_theme::RgbaColor>,
    pub msg: Msg,
}

impl Choice {
    pub fn profile(
        row: &crate::primitives::pop_up_menu::ProfileMenuRow<'_>,
        checked: bool,
        verb: &'static str,
    ) -> Self {
        let mut choice = Self::new(
            row.title.to_owned(),
            checked,
            command(verb, row.id.as_str()),
        )
        .verbatim();
        choice.swatch = Some(row.accent);
        choice
    }

    pub fn new(label: impl Into<SharedString>, checked: bool, msg: Msg) -> Choice {
        Choice {
            label: label.into(),
            checked,
            separator_before: false,
            enabled: true,
            destructive: false,
            verbatim: false,
            icon: None,
            swatch: None,
            msg,
        }
    }

    pub fn verbatim(mut self) -> Choice {
        self.verbatim = true;
        self
    }

    pub fn after_separator(mut self, separated: bool) -> Choice {
        self.separator_before = separated;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Choice {
        self.enabled = enabled;
        self
    }

    pub fn icon(mut self, icon: crate::primitives::icons::Icon) -> Choice {
        self.icon = Some(icon);
        self
    }
}

pub fn menu_list(
    view: &SettingsWindowView,
    id: &str,
    width: f32,
    items: Vec<Choice>,
) -> AnyElement {
    let items = items
        .into_iter()
        .enumerate()
        .map(|(index, item)| FittedItem {
            id: SharedString::from(format!("popup-item:{id}:{index}")),
            label: item.label,
            checked: item.checked,
            verbatim: item.verbatim,
            msgs: vec![item.msg],
            icon: item.icon,
            swatch: item.swatch,
            separated: item.separator_before,
            state: ItemState {
                disabled: !item.enabled,
                destructive: item.destructive,
            },
            ..Default::default()
        })
        .collect();
    fitted_menu(view, menu_id(id), width, items)
}

fn menu_id(id: &str) -> SharedString {
    SharedString::from(format!("popup-menu:{id}"))
}

pub fn popup(
    view: &SettingsWindowView,
    id: &str,
    min_width: f32,
    disabled: bool,
    items: Vec<Choice>,
) -> AnyElement {
    popup_styled(view, id, min_width, disabled, items, true)
}

pub fn sheet_popup(
    view: &SettingsWindowView,
    id: &str,
    min_width: f32,
    items: Vec<Choice>,
) -> AnyElement {
    popup_styled(view, id, min_width, false, items, false)
}

pub fn popup_styled(
    view: &SettingsWindowView,
    id: &str,
    min_width: f32,
    disabled: bool,
    items: Vec<Choice>,
    native: bool,
) -> AnyElement {
    let p = view.look.p;
    let (label, verbatim) = items
        .iter()
        .find(|item| item.checked)
        .map(|item| (item.label.clone(), item.verbatim))
        .unwrap_or_default();
    let open = view.menu.as_deref() == Some(id) && !disabled;
    let selector = format!("popup:{id}");
    let popup_id = SharedString::from(format!("popup:{id}"));
    let trigger = if verbatim {
        PopUp::raw(popup_id, label, &p)
    } else {
        PopUp::new(popup_id, label, &p)
    };
    div()
        .relative()
        .child(
            div().debug_selector(move || selector).child(
                trigger
                    .label(match id {
                        "auto:meetingAlert" => "Meeting alert",
                        "auto:meetingAlertCondition" => "Show alerts",
                        "auto:countdown" => "Countdown to next meeting",
                        "auto:testApp" | "auto:ruleFrom" => "From",
                        "auto:ruleKind" => "Links",
                        "auto:ruleProfile" => "Open in",
                        "auto:ruleOpen" | "auto:fallbackOpen" => "As",
                        "auto:fallback" => "Links no rule catches",
                        "auto:fallbackGroup" | "auto:ruleGroup" => "Tab group",
                        "auto:appLinksProfile" => "Profile",
                        _ => "",
                    })
                    .min_width(min_width)
                    .native(native)
                    .disabled(disabled)
                    .on_popup(crate::primitives::pop_up_menu::popup_opener(
                        &view.host,
                        &view.emit,
                        items
                            .iter()
                            .map(|item| {
                                let mut choice = if item.verbatim {
                                    crate::primitives::pop_up_menu::PopUpChoice::raw(
                                        item.label.clone(),
                                        item.checked,
                                        vec![item.msg.clone()],
                                    )
                                } else {
                                    crate::primitives::pop_up_menu::PopUpChoice::new(
                                        item.label.clone(),
                                        item.checked,
                                        vec![item.msg.clone()],
                                    )
                                };
                                choice.swatch = item.swatch;
                                choice
                                    .separated(item.separator_before)
                                    .enabled(item.enabled)
                            })
                            .collect(),
                        Msg::Command(fitted_menu_command(id)),
                    )),
            ),
        )
        .child(menu_trigger(view, menu_id(id), open))
        .when(open, |this| {
            this.child(menu_list(view, id, min_width.max(160.), items))
        })
        .into_any_element()
}

pub fn anchored_menu(
    view: &SettingsWindowView,
    id: &str,
    trigger: AnyElement,
    width: f32,
    items: Vec<Choice>,
) -> AnyElement {
    let open = view.menu.as_deref() == Some(id);
    div()
        .relative()
        .child(trigger)
        .child(menu_trigger(view, menu_id(id), open))
        .when(open, |this| this.child(menu_list(view, id, width, items)))
        .into_any_element()
}

pub fn field(
    view: &SettingsWindowView,
    input: &gpui::Entity<crate::primitives::text_input::TextInput>,
    selector: &'static str,
) -> AnyElement {
    crate::primitives::controls::text_field(input, &view.look.p, false)
        .debug_selector(move || selector.into())
        .w_full()
        .into_any_element()
}

pub fn form_field(view: &SettingsWindowView, label: &'static str, body: AnyElement) -> AnyElement {
    let p = view.look.p;
    div()
        .child(crate::primitives::sheets::sheet_label(&p).child(crate::i18n::t(label)))
        .child(body)
        .into_any_element()
}
