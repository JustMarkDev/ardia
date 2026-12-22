use std::rc::Rc;

use ardia_state::TabId;
use ardia_state::omnibox::url::display_host;
use ardia_state::tabs::Tab;
use ardia_theme::layout::panel;
use ardia_theme::tokens::{radius, space};
use gpui::{AnyElement, Hsla, IntoElement, ParentElement, Styled, div, prelude::*};

use crate::msg::{MenuTarget, Msg};
use crate::primitives::controls::{ButtonKind, IconButton, PushButton};
use crate::primitives::favicon::render_favicon;
use crate::primitives::icons::Icon;
use crate::primitives::tokens::type_size;
use crate::scale::px;
use crate::settings::SettingsDestination;
use crate::site::model::{
    self, CertificateView, SecurityLevel, SecurityView, SiteAnswer, SitePanel, SiteSound,
};
use crate::site::parts::{
    Chip, Click, ExtensionCell, HIDDEN_ELEMENTS_WIDTH, PanelRow, SECTION_GAP, SECTION_TOP,
    SETTING_BADGE, SETTING_HEIGHT, SITE_PANEL_WIDTH, ZOOM_BAR, ZOOM_WIDTH, action_tile, caution,
    chip_button, click, emit_click, extension_tile, grid_columns, more_button, panel_header,
    panel_separator, section_label, setting_row, tile_grid, tile_row,
};
use crate::site::prompts::PromptPlace;
use crate::site::spec::{PanelSpec, Run, panel_spec};
use crate::site::{PageSurface, SiteMsg, SiteUi};
use crate::window::chrome::Chrome;
use ardia_theme::tokens::{bar_button, icon_button};

pub struct ConnectionLook {
    pub chip: &'static str,
    pub icon: &'static str,
    pub color: Option<Hsla>,
}

pub fn connection_look(level: SecurityLevel, destructive: Hsla) -> ConnectionLook {
    match level {
        SecurityLevel::Secure => ConnectionLook {
            chip: "Secure",
            icon: "lock.fill",
            color: None,
        },
        SecurityLevel::Local | SecurityLevel::None => ConnectionLook {
            chip: "Local Page",
            icon: "info.circle",
            color: None,
        },
        SecurityLevel::Mixed => ConnectionLook {
            chip: "Not Fully Secure",
            icon: "lock.open.trianglebadge.exclamationmark.fill",
            color: Some(caution()),
        },
        SecurityLevel::Insecure | SecurityLevel::CertificateError => ConnectionLook {
            chip: "Not Secure",
            icon: "lock.open.trianglebadge.exclamationmark.fill",
            color: Some(destructive),
        },
    }
}

pub fn connection_copy(security: Option<&SecurityView>) -> (&'static str, Option<String>) {
    let level = security.map_or(SecurityLevel::None, |s| s.level);
    let secure = level == SecurityLevel::Secure;
    let local = matches!(level, SecurityLevel::Local | SecurityLevel::None);
    let title = if secure {
        "Connection is secure"
    } else if local {
        "This is a local or internal page"
    } else {
        "Connection is not secure"
    };
    let detail = match level {
        SecurityLevel::CertificateError => Some(
            "The site's certificate isn't valid. Don't enter passwords or payment details."
                .to_owned(),
        ),
        SecurityLevel::Mixed => {
            Some("Parts of this page aren't secure (such as images).".to_owned())
        }
        SecurityLevel::Insecure => {
            Some("Don't enter sensitive information on this site.".to_owned())
        }
        SecurityLevel::Secure => security.and_then(|s| s.certificate.as_ref()).map(|cert| {
            format!(
                "Certificate issued by {}",
                cert.issuer_organizations
                    .first()
                    .filter(|o| !o.is_empty())
                    .cloned()
                    .unwrap_or_else(|| cert.issuer_common_name.clone())
            )
        }),
        _ => None,
    };
    (title, detail)
}

pub fn certificate_date(ms: f64) -> String {
    use chrono::{DateTime, Local};
    let Some(at) = DateTime::from_timestamp_millis(ms as i64) else {
        return "—".to_owned();
    };
    at.with_timezone(&Local).format("%b %-d, %Y").to_string()
}

pub fn certificate_rows(
    cert: &CertificateView,
    protocol: Option<&str>,
) -> Vec<(&'static str, String)> {
    let first = |a: &str, b: &str| {
        if a.is_empty() {
            b.to_owned()
        } else {
            a.to_owned()
        }
    };
    let mut rows = vec![
        (
            "Issued to",
            first(&cert.subject_common_name, &cert.subject_display_name),
        ),
        (
            "Organization",
            if cert.subject_organizations.is_empty() {
                "—".to_owned()
            } else {
                cert.subject_organizations.join(", ")
            },
        ),
        (
            "Issued by",
            first(&cert.issuer_common_name, &cert.issuer_display_name),
        ),
        ("Valid from", certificate_date(cert.valid_from)),
        ("Expires", certificate_date(cert.valid_until)),
    ];
    if let Some(protocol) = protocol.filter(|p| !p.is_empty()) {
        rows.push(("Protocol", protocol.to_owned()));
    }
    if let Some(sha) = cert.sha256.as_deref().filter(|s| !s.is_empty()) {
        rows.push(("SHA-256", model::certificate_fingerprint(sha)));
    }
    rows
}

fn close_then(c: &Chrome, msgs: Vec<Msg>) -> Click {
    let mut all = vec![Msg::CloseOverlays];
    all.extend(msgs);
    emit_click(c, all)
}

fn answer(tab: &TabId, answer: SiteAnswer) -> Msg {
    Msg::Site(SiteMsg::Answer(tab.clone(), answer))
}

pub fn video_state(c: &Chrome, tab: &Tab, data: &SitePanel) -> (bool, bool) {
    let pip = data.pip || c.host.media_pip_open(&tab.id);
    let video = data.video
        || pip
        || c.host
            .media_session(&tab.id)
            .is_some_and(|session| session.now.has_video);
    (pip, video)
}

pub fn site_sound(c: &Chrome, tab: &Tab, data: &SitePanel) -> SiteSound {
    SiteSound {
        site_muted: ardia_state::mute::site_muted(c.state, tab),
        sound_blocked: data
            .settings
            .as_ref()
            .and_then(|s| s.get("sound"))
            .is_some_and(|s| s.value == model::SettingValue::Block),
    }
}

fn live_featured(c: &Chrome, tab: &Tab, data: &SitePanel) -> Option<Vec<&'static str>> {
    let capture = c.host.media_access(&tab.id);
    data.settings.as_ref().map(|s| {
        model::featured_permissions(
            s,
            model::InUse {
                camera: capture.camera,
                microphone: capture.microphone,
                sound: ardia_state::mute::mute_state(c.state, tab).is_some() || tab.live.audible,
                autoplay: c.state.settings.block_autoplay_everywhere,
            },
        )
    })
}

pub fn featured_permissions(
    c: &Chrome,
    ui: &SiteUi,
    tab: &Tab,
    data: &SitePanel,
) -> Vec<&'static str> {
    ui.featured(&tab.id, || live_featured(c, tab, data))
}

pub fn menu_featured_permissions(c: &Chrome, tab: &Tab, data: &SitePanel) -> Vec<&'static str> {
    live_featured(c, tab, data).unwrap_or_default()
}

pub fn zoom_stepper(c: &Chrome, tab: &Tab) -> AnyElement {
    let p = c.p;
    let hint = |command: &str| crate::keybindings::hint(c.state, command);
    let with_hint = |title: &str, command: &str| match hint(command) {
        Some(keys) => format!("{title} ({keys})"),
        None => title.to_owned(),
    };
    let step = |step: i32| {
        c.emit.click(Msg::Zoom {
            tab: tab.id.clone(),
            step,
        })
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(space::XS))
        .child(
            div().debug_selector(|| "site-zoom-out".into()).child(
                IconButton::new("site-zoom-out", Icon::Minus, p)
                    .size(icon_button::L)
                    .glyph(bar_button::ICON_GLYPH)
                    .tooltip(with_hint("Zoom Out", "zoomOut"), p)
                    .on_click(step(-1)),
            ),
        )
        .child(
            div().debug_selector(|| "site-zoom-in".into()).child(
                IconButton::new("site-zoom-in", Icon::Plus, p)
                    .size(icon_button::L)
                    .glyph(bar_button::ICON_GLYPH)
                    .tooltip(with_hint("Zoom In", "zoomIn"), p)
                    .on_click(step(1)),
            ),
        )
        .into_any_element()
}

fn extensions_section(c: &Chrome, spec: &PanelSpec, columns: usize) -> Vec<AnyElement> {
    let cells: Vec<AnyElement> = spec
        .extensions
        .iter()
        .map(|item| {
            extension_tile(
                c,
                ExtensionCell {
                    id: item.id.clone().into(),
                    name: item.name.clone().into(),
                    icon: item.icon.clone(),
                    symbol: item.symbol,
                    dimmed: false,
                    menu: item.menu.clone(),
                },
                click({
                    let emit = c.emit.clone();
                    let msgs = item.msgs.clone();
                    move |event, window, cx| {
                        let anchor = crate::popovers::extensions::point_anchor(event.position());
                        for msg in msgs.iter().cloned() {
                            emit.send(msg.at_extension_anchor(anchor), window, cx);
                        }
                    }
                }),
            )
        })
        .collect();
    let manage = div()
        .debug_selector(|| "site-extensions-manage".into())
        .child(
            PushButton::new("site-extensions-manage", "Manage", c.p)
                .kind(ButtonKind::Link)
                .on_click({
                    let click = emit_click(c, spec.manage.clone());
                    move |event, window, cx| click(event, window, cx)
                }),
        )
        .into_any_element();
    vec![
        section_label(c, "Extensions", SECTION_TOP, SECTION_GAP, Some(manage)),
        tile_grid(columns, cells),
    ]
}

fn run_click(c: &Chrome, run: &Run) -> Click {
    match run {
        Run::Msgs(msgs) => emit_click(c, msgs.clone()),
        Run::Menu(target) => menu_click(c, target.clone()),
    }
}

pub struct PanelPlace {
    pub left: f32,
    pub top: f32,
    pub from_right: bool,
}

pub fn site_controls_panel(
    c: &Chrome,
    ui: &SiteUi,
    tab: &Tab,
    data: &SitePanel,
    max_height: f32,
) -> AnyElement {
    let p = c.p;
    let spec = panel_spec(c, ui, tab, data);
    let tiles: Vec<AnyElement> = spec
        .actions
        .iter()
        .map(|action| {
            action_tile(
                c,
                action.id,
                action.symbol,
                action.title,
                action.on,
                emit_click(c, action.msgs.clone()),
            )
        })
        .collect();
    let columns = grid_columns(tiles.len());
    let customize = div()
        .pt(px(space::XS))
        .child(setting_row(
            c,
            "site-customize-address-bar",
            "pencil",
            crate::i18n::t("Customize address bar"),
            crate::i18n::t(crate::settings::rows::address_bar_choice(&c.state.settings).1),
            false,
            Some(emit_click(
                c,
                vec![
                    Msg::CloseOverlays,
                    Msg::SettingsTo(SettingsDestination::address_bar_action()),
                ],
            )),
        ))
        .into_any_element();
    let mut body: Vec<AnyElement> = vec![tile_row(tiles), customize];
    body.extend(extensions_section(c, &spec, columns));
    if let Some(rows) = &spec.rows {
        body.push(section_label(
            c,
            "Settings",
            SECTION_TOP,
            SECTION_GAP - (SETTING_HEIGHT - SETTING_BADGE) / 2.0,
            None,
        ));
        body.extend(rows.iter().map(|row| {
            setting_row(
                c,
                row.id.clone(),
                row.symbol,
                row.title.clone(),
                row.value.clone(),
                row.on,
                row.run.as_ref().map(|run| run_click(c, run)),
            )
        }));
    }
    let look = connection_look(spec.level, p.destructive);
    body.push(
        crate::primitives::list::divider(p, false, panel::INSET)
            .mt(px(if spec.rows.is_some() {
                space::M
            } else {
                space::XL
            }))
            .into_any_element(),
    );
    body.push(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px(px(panel::INSET))
            .pt(px(space::ML))
            .pb(px(space::L))
            .child(chip_button(
                c,
                Chip {
                    id: "site-connection",
                    icon: look.icon,
                    title: look.chip.into(),
                    color: look.color,
                    open: false,
                    tooltip: Some("Connection Details".into()),
                },
                Some(menu_click(c, spec.connection.clone())),
            ))
            .child(more_button(c, menu_click(c, spec.more.clone())))
            .into_any_element(),
    );
    let content = div().flex().flex_col().pt(px(panel::INSET)).children(body);
    p.popover_panel("site-controls", radius::card())
        .debug_selector(|| "site-controls".into())
        .when(c.look.glass, |panel| {
            panel.p(px(crate::primitives::controls::POPOVER_BORDER))
        })
        .w(px(SITE_PANEL_WIDTH))
        .max_w_full()
        .max_h(px(max_height))
        .flex()
        .flex_col()
        .text_color(p.text)
        .child(
            div()
                .id("site-controls-scroll")
                .min_h(px(0.))
                .overflow_y_scroll()
                .track_scroll(&ui.controls_scroll)
                .child(content),
        )
        .into_any_element()
}

pub(crate) fn permission_value_title(
    kind: &str,
    data: &SitePanel,
    sound: SiteSound,
    everywhere: bool,
) -> &'static str {
    if data.settings.is_none() && kind != "sound" {
        return "…";
    }
    model::choice_title(
        kind,
        model::permission_value(kind, data.settings.as_ref(), sound, everywhere)
            .unwrap_or(model::SettingValue::Ask),
    )
}

fn menu_click(c: &Chrome, target: MenuTarget) -> Click {
    let emit = c.emit.clone();
    Rc::new(move |event, window, cx| {
        emit.send(
            Msg::Menu(Some((target.clone(), event.position()))),
            window,
            cx,
        )
    })
}

pub fn zoom_panel(c: &Chrome, ui: &SiteUi, tab: &Tab, place: PanelPlace) -> AnyElement {
    let p = c.p;
    let bar = ZOOM_BAR;
    let emit_in = c.emit.clone();
    let row = div()
        .id("site-zoom-panel-row")
        .h(px(bar))
        .pl(px(panel::INSET))
        .pr(px((bar - 28.0) / 2.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(space::M))
        .on_hover(move |over, window, cx| {
            emit_in.send(Msg::Site(SiteMsg::ZoomHover(*over)), window, cx)
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(type_size::body()))
                .text_color(p.text)
                .child(format!("Zoom: {}", model::zoom_percent(tab.zoom))),
        )
        .child(zoom_stepper(c, tab))
        .child(
            div()
                .debug_selector(|| "site-zoom-panel-reset".into())
                .child(
                    PushButton::new("site-zoom-panel-reset", "Reset", p).on_click(c.emit.click(
                        Msg::Zoom {
                            tab: tab.id.clone(),
                            step: 0,
                        },
                    )),
                ),
        );
    let panel = p
        .command_panel("site-zoom-panel", radius::card())
        .debug_selector(|| "site-zoom-panel".into())
        .w(px(ZOOM_WIDTH))
        .text_color(p.text)
        .child(row);
    let _ = ui;
    div()
        .absolute()
        .left(px(place.left))
        .top(px(place.top))
        .child(panel)
        .into_any_element()
}

pub fn hidden_elements_panel(
    c: &Chrome,
    tab: &Tab,
    data: &SitePanel,
    place: PanelPlace,
) -> AnyElement {
    let p = c.p;
    let list = data.hidden.as_ref();
    let host = list.map(|l| l.host.clone()).unwrap_or_default();
    let elements = list.map(|l| l.elements.clone()).unwrap_or_default();
    let count = elements.len();
    let rows: Vec<AnyElement> = elements
        .iter()
        .map(|element| {
            let tip = if element.session {
                format!("{} (this private session only)", element.selector)
            } else {
                element.selector.clone()
            };
            PanelRow::new(
                format!("hidden:{}", element.filter),
                model::hidden_element_title(&element.selector),
            )
            .icon("eye.slash")
            .tooltip(tip)
            .accessory(
                PushButton::new(
                    gpui::ElementId::Name(format!("hidden-show:{}", element.filter).into()),
                    "Show",
                    p,
                )
                .on_click(c.emit.click(answer(
                    &tab.id,
                    SiteAnswer::RestoreHidden(vec![element.filter.clone()]),
                )))
                .into_any_element(),
            )
            .render(c)
        })
        .collect();
    let all: Vec<String> = elements.iter().map(|e| e.filter.clone()).collect();
    let panel = p
        .popover_panel("site-hidden-elements", radius::card())
        .debug_selector(|| "site-hidden-elements".into())
        .w(px(HIDDEN_ELEMENTS_WIDTH))
        .flex()
        .flex_col()
        .pt(px(panel::INSET))
        .pb(px(panel::ROW_INSET))
        .text_color(p.text)
        .child(panel_header(
            c,
            render_favicon(&c.favicon(tab), panel::ICON_SLOT, p),
            if host.is_empty() {
                "Hidden Elements".to_owned()
            } else {
                format!("Hidden on {}", display_host(&host))
            },
            Some(model::hidden_subtitle(list).into()),
        ))
        .when(count > 0, |this| {
            this.child(
                div()
                    .id("hidden-elements-list")
                    .max_h(px(300.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(rows),
            )
        })
        .child(panel_separator(c))
        .child(
            PanelRow::new(
                "hidden-hide-another",
                if count > 0 {
                    "Hide Another Element…"
                } else {
                    "Hide an Element…"
                },
            )
            .icon("eye.slash")
            .on_click(close_then(
                c,
                vec![answer(&tab.id, SiteAnswer::HideElement)],
            ))
            .render(c),
        )
        .when(count > 1, |this| {
            this.child(
                PanelRow::new("hidden-show-all", "Show All Again")
                    .icon("eye")
                    .on_click(emit_click(
                        c,
                        vec![answer(&tab.id, SiteAnswer::RestoreHidden(all))],
                    ))
                    .render(c),
            )
        });
    div()
        .absolute()
        .left(px(place.left))
        .top(px(place.top))
        .child(panel)
        .into_any_element()
}

pub fn site_button_place(place: &PromptPlace, width: f32) -> PanelPlace {
    let (left, top) = place.at(PageSurface::SiteButton, width);
    PanelPlace {
        left,
        top,
        from_right: place.anchor.url_left.is_some() || place.anchor.sidebar_right,
    }
}
