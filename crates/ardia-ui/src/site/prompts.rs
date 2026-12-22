use std::rc::Rc;

use ardia_engine::{AutofillPromptAction, PasswordPromptAction, PermissionResult};
use ardia_state::TabId;
use ardia_state::tabs::Tab;
use ardia_theme::layout::panel;
use ardia_theme::tokens::{popover_width, space};
use gpui::{
    AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, prelude::*,
};

use crate::icon_picker::symbols::SymbolWeight;
use crate::msg::Msg;
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::controls::{ButtonKind, PushButton, spinner};
use crate::primitives::presence::Showing;
use crate::primitives::tokens::typography::TextRole;
use crate::primitives::tokens::{line_height, type_size};
use crate::scale::px;
use crate::site::model::{
    self, AutofillAsk, BlockedPopupItem, DeviceAsk, EngineOfferAsk, ExternalAppAsk, PasswordAsk,
    PermissionAsk, PopupsAnswer, SiteAnswer, SitePage, VerificationAsk,
};
use crate::site::parts::{
    self, BLOCKED_POPUPS_WIDTH, Click, DEVICE_CHOOSER_WIDTH, ENGINE_OFFER_WIDTH,
    EXTERNAL_APP_WIDTH, PERMISSION_WIDTH, PanelRow, PromptBody, UNAVAILABLE_OPACITY, check_row,
    panel_separator, pill, prompt_body, prompt_popover, sym, sym_weight, well,
};
use crate::site::{PageAnchor, PageSurface, SiteMsg, SiteUi, page_surface_left};
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;

mod stack;

pub use stack::page_prompts;
use stack::{PROMPT_RISE, shown};

pub struct PromptPlace {
    pub page: Rect,
    pub anchor: PageAnchor,
    pub toolbar_button: Option<(f32, f32)>,
    pub corner_plate: Option<Rect>,
    pub new_tab_shown: bool,
}

impl PromptPlace {
    fn top_for(&self, left: f32, width: f32) -> f32 {
        crate::window::caption_buttons::top_below_corner_plate(
            self.corner_plate,
            left,
            width,
            self.page.y,
        ) + panel::POPOVER_MARGIN
    }

    pub(crate) fn at(&self, surface: PageSurface, width: f32) -> (f32, f32) {
        if surface == PageSurface::SiteButton
            && let Some((x, y)) = self.toolbar_button
        {
            let left = self.page.x
                + crate::site::fit_left(x - self.page.x - width + 14.0, self.page.w, width);
            return (left, self.top_for(left, width).max(y));
        }
        let left = self.page.x + page_surface_left(self.anchor, surface, self.page.w, width);
        (left, self.top_for(left, width))
    }

    fn fit(&self, width: f32) -> f32 {
        width.min((self.page.w - 2.0 * crate::site::PAGE_MARGIN).max(0.0))
    }

    fn room_below(&self, top: f32) -> f32 {
        (self.page.bottom() - top - panel::POPOVER_MARGIN).max(0.0)
    }

    fn right(&self, width: f32) -> (f32, f32) {
        let left = self.page.right() - width - panel::POPOVER_MARGIN;
        (left, self.top_for(left, width))
    }
}

fn bounded(
    panel: crate::primitives::controls::PagePanel,
    place: &PromptPlace,
    top: f32,
) -> crate::primitives::controls::PagePanel {
    panel.flex().flex_col().max_h(px(place.room_below(top)))
}

fn guarded(c: &Chrome, key: &str, then: Vec<Msg>) -> Click {
    parts::emit_click(
        c,
        vec![Msg::Site(SiteMsg::Guarded {
            key: key.to_owned(),
            then,
        })],
    )
}

fn answer(tab: &TabId, answer: SiteAnswer) -> Msg {
    Msg::Site(SiteMsg::Answer(tab.clone(), answer))
}

fn placed(id: &'static str, at: (f32, f32), body: AnyElement) -> AnyElement {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .absolute()
        .left(px(at.0))
        .top(px(at.1))
        .child(body)
        .into_any_element()
}

pub fn permission_key(ask: &PermissionAsk) -> String {
    format!("permission:{}", ask.id)
}

pub fn permission_prompt(
    c: &Chrome,
    ui: &SiteUi,
    place: &PromptPlace,
    ask: &PermissionAsk,
    showing: Showing,
) -> AnyElement {
    let key = permission_key(ask);
    ui.note_visible(&key);
    let copy = model::describe_permission(ask);
    let resolve = |result: PermissionResult| Msg::Permission {
        request: ask.id.clone(),
        result,
        remember: result != PermissionResult::Dismiss,
    };
    let body = prompt_body(
        c,
        PromptBody {
            icons: copy.icons,
            image: None,
            title: copy.question.into(),
            message: Some("Click the lock to change this any time".into()),
            detail: Vec::new(),
            buttons: vec![
                pill(
                    c,
                    "prompt-block",
                    "Don't Allow",
                    false,
                    guarded(c, &key, vec![resolve(PermissionResult::Deny)]),
                ),
                pill(
                    c,
                    "prompt-allow",
                    "Allow",
                    true,
                    guarded(c, &key, vec![resolve(PermissionResult::Accept)]),
                ),
            ],
        },
    );
    let width = place.fit(PERMISSION_WIDTH);
    let at = place.at(PageSurface::Prompt, width);
    let popover = bounded(
        prompt_popover(
            c,
            "permission-prompt",
            width,
            body,
            Some(guarded(c, &key, vec![resolve(PermissionResult::Dismiss)])),
        ),
        place,
        at.1,
    );
    shown(
        "site-permission-prompt",
        key,
        at,
        popover.into_any_element(),
        showing,
    )
}

pub fn password_prompt(
    c: &Chrome,
    ui: &SiteUi,
    place: &PromptPlace,
    tab: &TabId,
    ask: &PasswordAsk,
    showing: Showing,
) -> AnyElement {
    let p = c.p;
    let key = format!("password:{}", ask.key());
    ui.note_visible(&key);
    let username = ui
        .chosen_username(&ask.key())
        .map(str::to_owned)
        .unwrap_or_else(|| ask.username.clone());
    let resolve = |action: PasswordPromptAction| Msg::Password {
        tab: tab.clone(),
        generation: ask.generation,
        action,
        username: Some(username.clone()),
    };
    let choices = model::password_choices(ask);
    let detail = if !choices.is_empty() {
        well(
            c,
            true,
            0.0,
            None,
            choices
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    let selected = *name == username;
                    PanelRow::new(
                        format!("password-choice:{index}"),
                        if name.is_empty() {
                            "No username".to_owned()
                        } else {
                            name.clone()
                        },
                    )
                    .leading(if selected {
                        sym_weight(c, "checkmark", 10., 14., SymbolWeight::Semibold, p.text)
                    } else {
                        div().size(px(14.)).into_any_element()
                    })
                    .on_click(parts::emit_click(
                        c,
                        vec![Msg::Site(SiteMsg::ChooseUsername {
                            key: ask.key(),
                            name: name.clone(),
                        })],
                    ))
                    .render(c)
                })
                .collect(),
        )
    } else {
        let mut lines = vec![
            TextRole::SupportingEmphasis
                .apply(div())
                .truncate()
                .text_color(p.text)
                .child(model::password_username_line(ask, &username))
                .into_any_element(),
        ];
        if ask.password_length > 0 {
            lines.push(
                TextRole::Supporting
                    .apply(div())
                    .truncate()
                    .text_color(p.text_secondary)
                    .child(model::password_dots(ask.password_length))
                    .into_any_element(),
            );
        }
        well(c, false, space::XS, None, lines)
    };
    let mut buttons = Vec::new();
    if !ask.update {
        buttons.push(pill(
            c,
            "password-never",
            "Never on This Site",
            false,
            guarded(c, &key, vec![resolve(PasswordPromptAction::Never)]),
        ));
    }
    buttons.push(pill(
        c,
        "password-not-now",
        "Not Now",
        false,
        guarded(
            c,
            &key,
            vec![resolve(if ask.update {
                PasswordPromptAction::Nope
            } else {
                PasswordPromptAction::Dismiss
            })],
        ),
    ));
    buttons.push(pill(
        c,
        "password-save",
        if ask.update { "Update" } else { "Save" },
        true,
        guarded(
            c,
            &key,
            vec![resolve(if ask.update {
                PasswordPromptAction::Update
            } else {
                PasswordPromptAction::Save
            })],
        ),
    ));
    let width = place.fit(if ask.update {
        popover_width::S
    } else {
        popover_width::M
    });
    let body = prompt_body(
        c,
        PromptBody {
            icons: vec!["key.fill"],
            image: None,
            title: model::password_title(ask).into(),
            message: Some(model::password_message(ask).into()),
            detail: vec![detail],
            buttons,
        },
    );
    let at = place.right(width);
    let popover = bounded(
        prompt_popover(
            c,
            "password-prompt",
            width,
            body,
            Some(guarded(
                c,
                &key,
                vec![resolve(PasswordPromptAction::Dismiss)],
            )),
        ),
        place,
        at.1,
    );
    shown(
        "site-password-prompt",
        key,
        at,
        popover.into_any_element(),
        showing,
    )
}

pub fn autofill_prompt(
    c: &Chrome,
    ui: &SiteUi,
    place: &PromptPlace,
    tab: &TabId,
    ask: &AutofillAsk,
    showing: Showing,
) -> AnyElement {
    let p = c.p;
    let key = format!("autofill:{}", ask.id);
    ui.note_visible(&key);
    let resolve = |action: AutofillPromptAction| Msg::Autofill {
        tab: tab.clone(),
        prompt: ask.id,
        action,
    };
    let sections: Vec<AnyElement> = model::autofill_sections(ask)
        .into_iter()
        .map(|section| {
            let labelled = section.label.is_some();
            div()
                .flex()
                .flex_col()
                .gap(px(space::XS))
                .when_some(section.label, |this, label| {
                    this.child(
                        TextRole::Caption
                            .apply(div())
                            .text_color(p.text_secondary)
                            .child(label),
                    )
                })
                .children(section.lines.into_iter().enumerate().map(|(index, line)| {
                    let first = index == 0;
                    div()
                        .line_clamp(2)
                        .text_size(px(type_size::small()))
                        .line_height(px(line_height::small()))
                        .font_weight(if first && !labelled {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if first || labelled {
                            p.text
                        } else {
                            p.text_secondary
                        })
                        .child(line)
                }))
                .into_any_element()
        })
        .collect();
    let mut detail = vec![well(c, false, space::M, None, sections)];
    if let Some(footer) = ask.footer.clone().filter(|f| !f.is_empty()) {
        detail.push(
            TextRole::Caption
                .apply(div())
                .text_color(p.text_secondary)
                .child(footer)
                .into_any_element(),
        );
    }
    let body = prompt_body(
        c,
        PromptBody {
            icons: vec![model::autofill_icon(ask)],
            image: None,
            title: ask.title.clone().into(),
            message: (!ask.message.is_empty()).then(|| ask.message.clone().into()),
            detail,
            buttons: vec![
                pill(
                    c,
                    "autofill-skip",
                    ask.decline.clone(),
                    false,
                    guarded(c, &key, vec![resolve(AutofillPromptAction::Decline)]),
                ),
                pill(
                    c,
                    "autofill-fill",
                    ask.accept.clone(),
                    true,
                    guarded(c, &key, vec![resolve(AutofillPromptAction::Accept)]),
                ),
            ],
        },
    );
    let width = place.fit(popover_width::M);
    let at = place.right(width);
    let popover = bounded(
        prompt_popover(
            c,
            "autofill-prompt",
            width,
            body,
            Some(guarded(
                c,
                &key,
                vec![resolve(AutofillPromptAction::Dismiss)],
            )),
        ),
        place,
        at.1,
    );
    shown(
        "site-autofill-prompt",
        key,
        at,
        popover.into_any_element(),
        showing,
    )
}

pub fn verification_prompt(
    c: &Chrome,
    ui: &SiteUi,
    place: &PromptPlace,
    tab: &TabId,
    ask: &VerificationAsk,
    showing: Showing,
) -> AnyElement {
    let key = format!("verification:{}", ask.token);
    ui.note_visible(&key);
    let (title, message) = model::verification_copy(&ask.app, &ask.host);
    let close = guarded(
        c,
        &key,
        vec![answer(tab, SiteAnswer::Verification { accept: false })],
    );
    let body = prompt_body(
        c,
        PromptBody {
            icons: vec!["key.fill"],
            image: None,
            title: title.into(),
            message: Some(message.into()),
            detail: Vec::new(),
            buttons: vec![
                pill(c, "verification-not-now", "Not Now", false, close.clone()),
                pill(
                    c,
                    "verification-set-up",
                    "Set Up",
                    true,
                    guarded(
                        c,
                        &key,
                        vec![answer(tab, SiteAnswer::Verification { accept: true })],
                    ),
                ),
            ],
        },
    );
    let width = place.fit(popover_width::S);
    let at = place.right(width);
    let popover = bounded(
        prompt_popover(c, "verification-prompt", width, body, Some(close)),
        place,
        at.1,
    );
    shown(
        "site-verification-prompt",
        key,
        at,
        popover.into_any_element(),
        showing,
    )
}

pub fn external_app_prompt(
    c: &Chrome,
    ui: &SiteUi,
    place: &PromptPlace,
    tab: &TabId,
    ask: &ExternalAppAsk,
    showing: Showing,
) -> AnyElement {
    let key = format!("external:{}", ask.id);
    ui.note_visible(&key);
    let always = ui.external_always(&ask.id);
    let resolve = |open: bool| {
        answer(
            tab,
            SiteAnswer::ExternalApp {
                id: ask.id.clone(),
                open,
                remember: open && always,
            },
        )
    };
    let detail = ask
        .remember
        .clone()
        .map(|label| {
            let emit = c.emit.clone();
            let id = ask.id.clone();
            check_row(
                c,
                "external-app-remember",
                always,
                label,
                Rc::new(move |on, window, cx| {
                    emit.send(
                        Msg::Site(SiteMsg::ExternalAlways { id: id.clone(), on }),
                        window,
                        cx,
                    )
                }),
            )
        })
        .into_iter()
        .collect();
    let body = prompt_body(
        c,
        PromptBody {
            icons: if ask.icon.is_some() {
                Vec::new()
            } else {
                vec!["app"]
            },
            image: ask.icon.clone(),
            title: ask.title.clone().into(),
            message: ask.message.clone().map(SharedString::from),
            detail,
            buttons: vec![
                pill(
                    c,
                    "external-app-cancel",
                    "Cancel",
                    false,
                    guarded(c, &key, vec![resolve(false)]),
                ),
                pill(
                    c,
                    "external-app-open",
                    "Open",
                    true,
                    guarded(c, &key, vec![resolve(true)]),
                ),
            ],
        },
    );
    let width = place.fit(EXTERNAL_APP_WIDTH);
    let at = place.at(PageSurface::Prompt, width);
    let popover = bounded(
        prompt_popover(
            c,
            "external-app-prompt",
            width,
            body,
            Some(guarded(c, &key, vec![resolve(false)])),
        ),
        place,
        at.1,
    );
    shown(
        "site-external-app-prompt",
        key,
        at,
        popover.into_any_element(),
        showing,
    )
}

pub fn engine_offer_prompt(
    c: &Chrome,
    ui: &SiteUi,
    place: &PromptPlace,
    tab: &TabId,
    offer: &EngineOfferAsk,
    showing: Showing,
) -> AnyElement {
    let key = format!("engine:{}", offer.site);
    let remember = ui.offer_remember;
    let detail = offer
        .can_remember
        .then(|| {
            let emit = c.emit.clone();
            check_row(
                c,
                "engine-offer-remember",
                remember,
                "Don't ask again for this site",
                Rc::new(move |on, window, cx| {
                    emit.send(Msg::Site(SiteMsg::OfferRemember(on)), window, cx)
                }),
            )
        })
        .into_iter()
        .collect();
    let body = prompt_body(
        c,
        PromptBody {
            icons: vec!["play.circle.fill", "safari"],
            image: None,
            title: format!("Play {} in WebKit?", offer.host).into(),
            message: Some(
                "This site's protected video doesn't play in Chromium. It plays in WebKit.".into(),
            ),
            detail,
            buttons: vec![
                pill(
                    c,
                    "engine-offer-stay",
                    "Stay on Page",
                    false,
                    parts::emit_click(
                        c,
                        vec![answer(
                            tab,
                            SiteAnswer::EngineOffer {
                                accept: false,
                                remember,
                            },
                        )],
                    ),
                ),
                pill(
                    c,
                    "engine-offer-open",
                    "Open in WebKit",
                    true,
                    parts::emit_click(
                        c,
                        vec![answer(
                            tab,
                            SiteAnswer::EngineOffer {
                                accept: true,
                                remember: false,
                            },
                        )],
                    ),
                ),
            ],
        },
    );
    let width = place.fit(ENGINE_OFFER_WIDTH);
    let at = place.at(PageSurface::Prompt, width);
    let popover = bounded(
        prompt_popover(
            c,
            "engine-offer-prompt",
            width,
            body,
            Some(parts::emit_click(
                c,
                vec![answer(
                    tab,
                    SiteAnswer::EngineOffer {
                        accept: false,
                        remember: false,
                    },
                )],
            )),
        ),
        place,
        at.1,
    );
    shown(
        "site-engine-offer-prompt",
        key,
        at,
        popover.into_any_element(),
        showing,
    )
}

pub fn blocked_popups_prompt(
    c: &Chrome,
    place: &PromptPlace,
    tab: &TabId,
    popups: &[BlockedPopupItem],
) -> Option<AnyElement> {
    let first = popups.first()?;
    let p = c.p;
    let site = model::host_or_origin(&first.origin);
    let popup =
        |which: PopupsAnswer| parts::emit_click(c, vec![answer(tab, SiteAnswer::Popups(which))]);
    let body = prompt_body(
        c,
        PromptBody {
            icons: vec!["macwindow.badge.plus"],
            image: None,
            title: format!("Always allow pop-ups from {site}?").into(),
            message: Some(
                format!(
                    "Allow {site} to always open pop-up windows, choose every time, or always deny pop-ups."
                )
                .into(),
            ),
            detail: Vec::new(),
            buttons: vec![
                pill(c, "popups-deny", "Always Deny", false, popup(PopupsAnswer::AlwaysDeny)),
                pill(c, "popups-once", "Only Once", false, popup(PopupsAnswer::OnlyOnce)),
                pill(c, "popups-allow", "Always Allow", true, popup(PopupsAnswer::AlwaysAllow)),
            ],
        },
    );
    let start = popups.len().saturating_sub(5);
    let rows: Vec<AnyElement> = popups[start..]
        .iter()
        .map(|item| {
            PanelRow::new(format!("popup:{}", item.id), model::popup_title(&item.url))
                .icon("arrow.up.forward.app")
                .on_click(parts::emit_click(
                    c,
                    vec![answer(tab, SiteAnswer::OpenPopup(item.id.clone()))],
                ))
                .render(c)
        })
        .collect();
    let more = (popups.len() > 5).then(|| {
        TextRole::Caption
            .apply(div())
            .pl(px(panel::TEXT_COLUMN))
            .pt(px(space::XXS))
            .text_color(p.text_secondary)
            .child(format!("and {} more", popups.len() - 5))
            .into_any_element()
    });
    let content = div()
        .pb(px(panel::LIST_PADDING))
        .child(body)
        .child(panel_separator(c))
        .children(rows)
        .children(more)
        .into_any_element();
    let popover = prompt_popover(c, "blocked-popups", BLOCKED_POPUPS_WIDTH, content, None);
    Some(placed(
        "site-blocked-popups",
        place.at(PageSurface::SiteButton, BLOCKED_POPUPS_WIDTH),
        crate::primitives::appear::rise(
            gpui::ElementId::Name(format!("popups:{}", first.id).into()),
            popover,
            PROMPT_RISE,
        ),
    ))
}

fn signal(c: &Chrome, level: i32) -> AnyElement {
    let bar = 2.5;
    div()
        .h(px(11.))
        .flex()
        .flex_row()
        .items_end()
        .gap(px(space::XXS))
        .children((0..4).map(|i| {
            div()
                .w(px(bar))
                .h(px(3.0 + i as f32 * bar))
                .rounded(px(bar / 2.0))
                .bg(c.p.icon)
                .opacity(if i < level {
                    1.0
                } else {
                    crate::primitives::tokens::opacity::MARKER
                })
        }))
        .into_any_element()
}

fn notice(
    c: &Chrome,
    icon: &'static str,
    text: &'static str,
    link: Option<(&'static str, Msg)>,
) -> AnyElement {
    let p = c.p;
    div()
        .flex()
        .flex_row()
        .gap(px(space::M))
        .py(px(space::S))
        .child(sym(c, icon, 13., 18., p.text_secondary))
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(space::XS))
                .child(
                    TextRole::Supporting
                        .apply(div())
                        .text_color(p.text_secondary)
                        .child(text),
                )
                .when_some(link, |this, (title, msg)| {
                    this.child(
                        PushButton::new("device-notice-link", title, p)
                            .kind(ButtonKind::Link)
                            .on_click(c.emit.click(msg)),
                    )
                }),
        )
        .into_any_element()
}

pub fn device_chooser(
    c: &Chrome,
    ui: &SiteUi,
    place: &PromptPlace,
    tab: &TabId,
    chooser: &DeviceAsk,
    showing: Showing,
) -> AnyElement {
    let p = c.p;
    let key = format!("device:{}", chooser.id);
    ui.note_visible(&key);
    let selected = ui.device_selected(chooser.id);
    let scanning = chooser.both_buttons_enabled;
    let blocked = chooser.adapter_off || chooser.unauthorized;
    let valid = scanning || selected.is_some_and(|i| i < chooser.options.len());
    let choose = |index: Option<usize>| -> Vec<Msg> {
        if scanning {
            return vec![answer(
                tab,
                SiteAnswer::ChooseDevice {
                    chooser: chooser.id,
                    index: -1,
                },
            )];
        }
        index
            .map(|index| {
                vec![answer(
                    tab,
                    SiteAnswer::ChooseDevice {
                        chooser: chooser.id,
                        index: index as i32,
                    },
                )]
            })
            .unwrap_or_default()
    };
    let cancel = answer(tab, SiteAnswer::CancelDevice(chooser.id));
    let detail: Vec<AnyElement> = if chooser.unauthorized {
        vec![notice(
            c,
            "lock",
            "Ardia needs access to Bluetooth to find devices.",
            Some((
                "Open Bluetooth Settings",
                answer(tab, SiteAnswer::BluetoothSettings(chooser.id)),
            )),
        )]
    } else if chooser.adapter_off {
        vec![notice(
            c,
            "antenna.radiowaves.left.and.right.slash",
            "Bluetooth is turned off. Turn it on to find devices.",
            None,
        )]
    } else if scanning {
        Vec::new()
    } else {
        let rows: Vec<AnyElement> = chooser
            .options
            .iter()
            .enumerate()
            .map(|(index, option)| {
                let is_selected = selected == Some(index);
                let detail = if option.connected {
                    Some("Connected")
                } else if option.paired {
                    Some("Paired")
                } else {
                    None
                };
                let mut row = PanelRow::new(format!("device:{index}"), option.name.clone())
                    .selected(is_selected)
                    .on_click(parts::emit_click(
                        c,
                        vec![Msg::Site(SiteMsg::SelectDevice {
                            chooser: chooser.id,
                            index,
                        })],
                    ))
                    .on_double_click(guarded(c, &key, choose(Some(index))));
                if chooser.show_signal {
                    row = row.leading(signal(c, option.signal));
                }
                if let Some(detail) = detail {
                    row = row
                        .accessible_name(format!("{}, {detail}", option.name))
                        .accessory(
                            div()
                                .text_size(px(type_size::caption()))
                                .text_color(p.text_secondary)
                                .child(detail)
                                .into_any_element(),
                        );
                }
                if is_selected {
                    row = row.accessory(sym_weight(
                        c,
                        "checkmark",
                        11.,
                        16.,
                        SymbolWeight::Semibold,
                        p.accent,
                    ));
                }
                row.render(c)
            })
            .collect();
        let status = if chooser.refreshing {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(space::M))
                .min_h(px(22.))
                .child(spinner(14., p.text_secondary))
                .child(
                    div()
                        .text_size(px(type_size::small()))
                        .text_color(p.text_secondary)
                        .child(chooser.scanning_text.clone()),
                )
        } else {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(space::M))
                .min_h(px(22.))
                .when(chooser.options.is_empty(), |this| {
                    this.child(
                        div()
                            .text_size(px(type_size::small()))
                            .text_color(p.text_secondary)
                            .child(chooser.no_options_text.clone()),
                    )
                })
                .when(chooser.can_refresh, |this| {
                    this.child(
                        div().debug_selector(|| "device-rescan".into()).child(
                            PushButton::new("device-rescan", "Scan Again", p)
                                .kind(ButtonKind::Link)
                                .on_click(
                                    c.emit
                                        .click(answer(tab, SiteAnswer::RescanDevices(chooser.id))),
                                ),
                        ),
                    )
                })
        };
        vec![
            div()
                .id("device-options")
                .a11y(Role::ListBox, "Devices")
                .max_h(px(200.))
                .min_h(px(0.))
                .mx(px(-panel::INSET))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(space::XXS))
                .children(rows)
                .into_any_element(),
            status.into_any_element(),
        ]
    };
    let enabled = valid && !blocked;
    let connect = div()
        .when(!enabled, |this| this.opacity(UNAVAILABLE_OPACITY))
        .child(pill(
            c,
            "device-connect",
            if chooser.ok_label.is_empty() {
                "Connect".to_owned()
            } else {
                chooser.ok_label.clone()
            },
            true,
            if enabled {
                guarded(c, &key, choose(selected))
            } else {
                parts::click(|_, _, _| {})
            },
        ))
        .into_any_element();
    let body = prompt_body(
        c,
        PromptBody {
            icons: vec![if chooser.show_signal || scanning {
                "dot.radiowaves.left.and.right"
            } else {
                "cable.connector"
            }],
            image: None,
            title: chooser.title.clone().into(),
            message: None,
            detail,
            buttons: vec![
                pill(
                    c,
                    "device-cancel",
                    if chooser.cancel_label.is_empty() {
                        "Cancel".to_owned()
                    } else {
                        chooser.cancel_label.clone()
                    },
                    false,
                    parts::emit_click(c, vec![cancel.clone()]),
                ),
                connect,
            ],
        },
    );
    let escape = c.emit.clone();
    let enter = c.emit.clone();
    let enter_msgs = if enabled {
        vec![Msg::Site(SiteMsg::Guarded {
            key: key.clone(),
            then: choose(selected),
        })]
    } else {
        Vec::new()
    };
    let width = place.fit(DEVICE_CHOOSER_WIDTH);
    let at = place.at(PageSurface::Prompt, width);
    let popover = bounded(
        prompt_popover(c, "device-chooser", width, body, None),
        place,
        at.1,
    )
    .on_key_down(
        move |event, window, cx| match event.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                escape.send(cancel.clone(), window, cx)
            }
            "enter" => {
                cx.stop_propagation();
                for msg in enter_msgs.iter().cloned() {
                    enter.send(msg, window, cx)
                }
            }
            _ => {}
        },
    );
    shown(
        "site-device-chooser",
        key,
        at,
        popover.into_any_element(),
        showing,
    )
}

pub fn asks_to_open_an_app(tab: &Tab) -> bool {
    tab.live.prompts.iter().any(|prompt| {
        matches!(
            prompt,
            ardia_state::tabs::SitePrompt::Permission {
                kind: ardia_state::tabs::PermissionKind::ExternalApp,
                ..
            }
        )
    })
}

pub fn page_ask_waits_on_screen(
    page: &SitePage,
    tab: &Tab,
    new_tab_shown: impl FnOnce() -> bool,
) -> bool {
    let new_tab_page = crate::content::toolbar::is_new_tab_page(Some(tab));
    let new_tab_over_page = new_tab_page && page.external_app.is_some() && new_tab_shown();
    page.on_screen(new_tab_page, new_tab_over_page)
        .waits_for_answer()
}
