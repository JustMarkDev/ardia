mod layout;
mod slots;
mod suggestions;

use crate::chrome_slots;
use suggestions::suggestion_list;

use layout::{Footer, fit_toolbar, snap};
pub use layout::{field_height, list_room};
use std::time::Duration;

use crate::scale::px;
use ardia_state::model::EffectiveLayout;
use ardia_state::omnibox::site_search::SearchScope;
use ardia_state::omnibox::suggest::Suggestion;
use ardia_state::tabs::SecurityState;
use ardia_state::windows::WindowKind;
use ardia_theme::FieldSurface;
use ardia_theme::layout::{sidebar, toolbar};
use ardia_theme::tokens::{icon_button, pill_height};
use gpui::{
    Animation, AnimationExt, AnyElement, FontWeight, Hsla, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, SharedString, Styled, div, prelude::*,
};

use crate::look::Look;
use crate::msg::Msg;
use crate::omnibox::frame::{
    Frame, UrlAnchor, Variant, centred_frame, dropdown_frame, field_frame_for,
};
use crate::omnibox::labels::{destination_label, removable_url, row_hint, suggestion_labels};
use crate::omnibox::pulse::{
    FILL_DARK, FILL_LIGHT, REST, RING_DARK, RING_LIGHT, RING_WIDTH, RISE_MS, SETTLE_MS, pulse_ink,
    scope_brand_color,
};
use crate::omnibox::{CommandPanel, PanelKey, PanelMsg, other_open_tabs};
use crate::popovers::context_menu::{MenuEntry, MenuItem, entries_menu, sections};
use crate::primitives::controls::{CommandOptionLook, IconButton, PillButton, level_shadow};
use crate::primitives::favicon::{favicon_of, render_favicon};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::list::ListRow;
use crate::primitives::text_input::{
    AcceptCompletion, Backspace, Copy, InputStyle, NextLine, PreviousLine,
};
use crate::primitives::theme_bridge::hsla;
use crate::primitives::tokens::{ease, space};
use crate::window::chrome::Chrome;
use crate::window::layout::{ARC_FIELD_GAP, ARC_FIELD_ROW, Rect};

pub const ICON_SLOT: f32 = 18.0;
pub const LEADING_ICON: f32 = 18.0;
pub const PANEL_ROW: f32 = 55.0;
pub const HERO_ROW: f32 = 60.0;
pub const ROW_ICON_CENTER: f32 = LIST_X + ROW_PAD_X + ROW_ICON_BOX / 2.0;
pub const ROW_TEXT_LEFT: f32 = LIST_X + ROW_PAD_X + ROW_ICON_BOX + ROW_GAP;
pub const PANEL_ICON_LEFT: f32 = ROW_ICON_CENTER - ICON_SLOT / 2.0;
pub const FIELD_RIGHT: f32 = 18.0;
pub const PANEL_GAP: f32 = ROW_TEXT_LEFT - PANEL_ICON_LEFT - ICON_SLOT;
pub const DROPDOWN_ROW: f32 = 44.0;
pub const DROPDOWN_LEFT: f32 = 13.0;
pub const DROPDOWN_RIGHT: f32 = 9.0;
pub const DROPDOWN_GAP: f32 = 9.0;
pub const SITE_CONTROLS_GLYPH: f32 = icon_button::TOOLBAR.glyph;
pub const SITE_CONTROLS_BOX: f32 = icon_button::L.box_size;
pub const FOOTER_EDGE: f32 = ardia_theme::layout::command_bar::FOOTER_EDGE;
pub const FOOTER_ABOVE: f32 = 10.0;
pub const FOOTER_HERO_ABOVE: f32 = 5.5;
pub const GO_BEFORE: f32 = 8.0;
const COMPACT_PAD: f32 = 3.0;
pub const GO_MIN_WIDTH: f32 = 99.0;
pub const LIST_X: f32 = 8.0;
pub const DROPDOWN_LIST_X: f32 = 6.0;
pub const LIST_BELOW: f32 = 2.0;
pub const DROPDOWN_LIST_BELOW: f32 = 6.0;
pub const ROW_HEIGHT: f32 = 36.0;
pub const ROW_GAP_Y: f32 = space::XXS;
const ROW_PITCH: f32 = ROW_HEIGHT + 2.0 * ROW_GAP_Y;
pub const ROW_PAD_X: f32 = 13.0;
pub const ROW_GAP: f32 = 11.0;
pub const ROW_ICON: f32 = 13.0;
pub const ROW_CALC_ICON: f32 = 14.0;
pub const ROW_ICON_BOX: f32 = 16.0;
pub const SCOPE_HEIGHT: f32 = 26.0;
pub const SCOPE_HERO_HEIGHT: f32 = 28.0;
pub const SCOPE_LEFT: f32 = 7.0;
pub const SCOPE_RIGHT: f32 = 9.0;
pub const SCOPE_GAP: f32 = ardia_theme::tokens::space::S;
pub const SCOPE_FAVICON: f32 = 14.0;
pub const SCOPE_MAX_WIDTH: f32 = 220.0;
pub const HERO_RADIUS: f32 = ardia_theme::layout::command_bar::NTP_RADIUS;
pub const HAIRLINE: f32 = crate::primitives::tokens::HAIRLINE;
pub const HERO_INSET: f32 = 0.5;
pub fn font_panel() -> f32 {
    crate::primitives::tokens::type_size::body()
}
pub const HERO_FIELD_LIFT: f32 = -1.0;
pub const FIELD_LIFT: f32 = -0.5;
pub fn font_title() -> f32 {
    crate::primitives::tokens::type_size::title()
}
pub fn font_hero() -> f32 {
    crate::primitives::tokens::type_size::large()
}
pub fn font_small() -> f32 {
    crate::primitives::tokens::type_size::small()
}
pub fn footer_edge(hero: bool) -> f32 {
    if hero {
        FOOTER_EDGE - HERO_INSET
    } else {
        FOOTER_EDGE
    }
}
pub fn footer_height(hero: bool) -> f32 {
    let above = if hero {
        FOOTER_HERO_ABOVE
    } else {
        FOOTER_ABOVE
    };
    above + pill_height::BAR + footer_edge(hero)
}

pub fn field_font(variant: Variant) -> f32 {
    match variant {
        Variant::Hero => font_hero(),
        Variant::Floating | Variant::Dropdown => font_title(),
        Variant::Panel => font_panel(),
    }
}

pub fn field_lift(variant: Variant) -> f32 {
    if variant.hero() {
        HERO_FIELD_LIFT
    } else {
        FIELD_LIFT
    }
}

pub fn field_style(look: &Look, variant: Variant) -> InputStyle {
    InputStyle {
        font_size: field_font(variant),
        ..InputStyle::themed(look, FieldSurface::NtpBarSolid)
    }
}

pub fn field_row_height(variant: Variant, compact: bool) -> f32 {
    match variant {
        Variant::Hero => HERO_ROW,
        Variant::Dropdown => DROPDOWN_ROW,
        Variant::Floating => PANEL_ROW,
        Variant::Panel => PANEL_ROW - 2.0 * toolbar::compact_lift(toolbar::row(compact)),
    }
}

fn incognito(c: &Chrome) -> bool {
    c.window.kind == WindowKind::Incognito
}

pub fn url_anchor(c: &Chrome) -> UrlAnchor {
    let card = c.layout.card;
    let row = toolbar::row(c.state.settings.compact_toolbar);
    let sidebar_toggle =
        c.layout.layout != EffectiveLayout::TopStrip && c.window.kind.shows_sidebar();
    let active = c.active.map(|t| &t.id);
    let feed =
        crate::content::toolbar_extensions::feed_from_host(c.host.as_ref(), &c.window.id, active);
    let casting = active.is_some_and(|tab| feed.casting.contains(tab));
    let corner_room = crate::window::caption_buttons::toolbar_corner_room(
        c.layout,
        crate::window::caption_buttons::platform(),
        card.w,
    );
    let mut plan = crate::content::toolbar::plan(
        row,
        (card.w - corner_room).max(0.0),
        c.layout.frame.radius,
        sidebar_toggle,
        casting,
        feed.actions_of(&c.window.profile_id).len(),
    );
    if chrome_slots::any() && active.is_none_or(|id| c.state.split_of(id.as_str()).is_none()) {
        plan.reserve_plugins(c, c.active.map(|tab| tab.as_ref()));
    }
    UrlAnchor {
        left: card.x + plan.field_left,
        top: card.y,
        width: plan.field_width,
    }
}

pub fn url_field_shape(c: &Chrome) -> Option<(Rect, f32)> {
    let anchor = url_anchor(c);
    let row = toolbar::row(c.state.settings.compact_toolbar);
    (anchor.width > 0.0).then(|| {
        (
            Rect::new(
                anchor.left,
                anchor.top + toolbar::url_field_top(row),
                anchor.width,
                row.field,
            ),
            row.field_radius,
        )
    })
}

pub fn panel_radius(variant: Variant) -> f32 {
    if variant == Variant::Dropdown {
        ardia_theme::tokens::radius::card()
    } else {
        HERO_RADIUS
    }
}

pub fn sidebar_field_anchor(c: &Chrome) -> Option<UrlAnchor> {
    if ardia_theme::theme_look::hides("addressField")
        || ardia_theme::theme_look::address_field_bottom()
    {
        return None;
    }
    let shown = c.layout.shown_sidebar()?;
    Some(UrlAnchor {
        left: shown.x + sidebar::INSET,
        top: shown.y + c.layout.first_row_top - ARC_FIELD_GAP - ARC_FIELD_ROW,
        width: (shown.w - 2.0 * sidebar::INSET).max(0.0),
    })
}

pub fn dropdown_anchor(c: &Chrome) -> Option<UrlAnchor> {
    if c.window.kind == WindowKind::LittleArdia {
        return Some(crate::little_ardia::field_anchor(c));
    }
    sidebar_field_anchor(c)
}

pub fn dropdown_field_row(c: &Chrome) -> f32 {
    if c.window.kind == WindowKind::LittleArdia {
        crate::little_ardia::small_chrome::SMALL_FIELD_HEIGHT
    } else {
        ARC_FIELD_ROW
    }
}

pub fn panel_frame(c: &Chrome, variant: Variant, has_results: bool) -> Frame {
    let width = c.layout.width;
    match variant {
        Variant::Hero => {
            let bar = crate::ntp::hero_geometry(c, c.layout.page(), has_results).bar;
            Frame {
                left: bar.x,
                top: bar.y,
                width: bar.w,
            }
        }
        Variant::Floating => centred_frame(c.layout.card, width),
        Variant::Dropdown => match dropdown_anchor(c) {
            Some(anchor) => dropdown_frame(anchor, c.layout.trailing, width),
            None => centred_frame(c.layout.card, width),
        },
        Variant::Panel => {
            let insecure = c.active.is_some_and(|t| {
                matches!(
                    t.live.security,
                    SecurityState::Insecure | SecurityState::Dangerous
                )
            });
            let caption_room = crate::window::caption_buttons::toolbar_corner_room(
                c.layout,
                crate::window::caption_buttons::platform(),
                c.layout.card.w,
            );
            let reach = if caption_room > 0.0 {
                c.layout.card.right() - caption_room + crate::omnibox::frame::WINDOW_MARGIN
            } else {
                width
            };
            let frame = field_frame_for(
                url_anchor(c),
                insecure,
                crate::content::toolbar::shows_incognito_badge_for_active(c),
                reach,
            );
            fit_toolbar(c, frame, reach)
        }
    }
}

pub fn suggestion_icon(c: &Chrome, s: &Suggestion, tint: Hsla) -> AnyElement {
    let glyph = |name: Icon, size: f32| {
        div()
            .flex_none()
            .size(px(ROW_ICON_BOX))
            .flex()
            .items_center()
            .justify_center()
            .child(icon(name, size, tint))
            .into_any_element()
    };
    match s {
        Suggestion::Page {
            url,
            title,
            favicon,
            ..
        } => {
            let shown = favicon_of(url, favicon.as_deref(), None, title);
            render_favicon(
                &c.resolve_page_favicon(shown, url, &c.window.profile_id),
                ROW_ICON_BOX,
                c.p,
            )
        }
        Suggestion::Search { .. } => glyph(Icon::Search, ROW_ICON),
        Suggestion::Calc { .. } => glyph(Icon::EqualCircle, ROW_CALC_ICON),
        Suggestion::Action { icon: name, .. } => div()
            .flex_none()
            .size(px(ROW_ICON_BOX))
            .flex()
            .items_center()
            .justify_center()
            .child(crate::primitives::icons::symbol_icon(
                SharedString::from(
                    name.clone()
                        .unwrap_or_else(|| Icon::Command.symbol_name().to_owned()),
                ),
                Icon::Command,
                ROW_ICON,
                tint,
            ))
            .into_any_element(),
        Suggestion::Provider {
            url, icon, title, ..
        } => {
            let shown = favicon_of(url, icon.as_deref(), None, title);
            render_favicon(
                &c.resolve_page_favicon(shown, url, &c.window.profile_id),
                ROW_ICON_BOX,
                c.p,
            )
        }
        Suggestion::Extension { id, .. } => {
            let list = c.host.extensions(&c.window.id);
            match list.find(id).and_then(|x| x.icon.clone()) {
                Some(image) => gpui::img(image)
                    .flex_none()
                    .size(px(ROW_ICON_BOX))
                    .into_any_element(),
                None => glyph(Icon::PuzzleExtension, ROW_ICON),
            }
        }
    }
}

fn leading_icon(c: &Chrome, variant: Variant, panel: Option<&CommandPanel>) -> AnyElement {
    let current = panel.and_then(|p| p.chosen());
    let typed = panel.is_some_and(|p| !p.typed().is_empty() || p.scope.is_some());
    let slot = div()
        .debug_selector(|| "command-leading-icon".into())
        .flex_none()
        .w(px(ICON_SLOT))
        .flex()
        .items_center()
        .justify_center();
    match current {
        Some(s)
            if typed
                && !matches!(s, Suggestion::Search { .. })
                && !(matches!(s, Suggestion::Provider { .. })
                    && panel.and_then(|p| p.scope.as_ref()).is_some_and(|scope| {
                        scope.kind == ardia_state::omnibox::site_search::ScopeKind::Provider
                    })) =>
        {
            slot.child(suggestion_icon(c, s, c.p.text))
                .into_any_element()
        }
        _ => {
            let glyph = if incognito(c) {
                Icon::Incognito
            } else {
                Icon::Search
            };
            let tint = if variant.hero() {
                c.p.text_secondary
            } else {
                c.p.text
            };
            slot.h(px(ICON_SLOT))
                .child(icon(glyph, LEADING_ICON, tint))
                .into_any_element()
        }
    }
}

fn scope_chip(c: &Chrome, scope: &SearchScope, large: bool) -> AnyElement {
    let mark = if scope.host.is_empty() {
        icon(Icon::TextSearch, SCOPE_FAVICON, c.p.text_secondary).into_any_element()
    } else {
        let url = format!("https://{}", scope.host);
        let site_file = crate::primitives::site_icons::site_icon(&url)
            .is_none()
            .then(|| format!("{url}/favicon.ico"));
        let shown = favicon_of(&url, site_file.as_deref(), None, &scope.name);
        render_favicon(
            &c.resolve_page_favicon(shown, &url, &c.window.profile_id),
            SCOPE_FAVICON,
            c.p,
        )
    };
    div()
        .flex_none()
        .h(px(if large {
            SCOPE_HERO_HEIGHT
        } else {
            SCOPE_HEIGHT
        }))
        .rounded(px(ardia_theme::tokens::radius::control()))
        .pl(px(SCOPE_LEFT))
        .pr(px(SCOPE_RIGHT))
        .gap(px(SCOPE_GAP))
        .flex()
        .items_center()
        .bg(c.p.row_selected)
        .child(mark)
        .child(
            div()
                .max_w(px(SCOPE_MAX_WIDTH))
                .truncate()
                .text_size(px(font_title()))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c.p.text)
                .child(SharedString::from(scope.name.clone())),
        )
        .into_any_element()
}

fn scope_pulse(c: &Chrome, scope: &SearchScope, radius: f32) -> AnyElement {
    let neutral = c.look.theme.roles.text_primary;
    let fallback = c.look.theme.power_up_hue();
    let ink = hsla(pulse_ink(
        scope_brand_color(scope),
        c.look.dark,
        neutral,
        fallback,
    ));
    let (fill, ring) = if c.look.dark {
        (FILL_DARK, RING_DARK)
    } else {
        (FILL_LIGHT, RING_LIGHT)
    };
    let total = RISE_MS + SETTLE_MS;
    let rise_share = RISE_MS as f32 / total as f32;
    let plate = div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .bg(ink.alpha(fill))
        .border(px(RING_WIDTH))
        .border_color(ink.alpha(ring));
    if crate::sidebar::motion_clock::still() {
        return plate.opacity(REST).into_any_element();
    }
    plate
        .with_animation(
            SharedString::from(format!("scope-pulse:{}:{}", scope.name, scope.host)),
            Animation::new(Duration::from_millis(total)),
            move |pulse, t| {
                let glow = if t < rise_share {
                    ease::out_cubic(t / rise_share)
                } else {
                    let eased = ease::in_out_quad((t - rise_share) / (1.0 - rise_share));
                    1.0 + (REST - 1.0) * eased
                };
                pulse.opacity(glow)
            },
        )
        .into_any_element()
}

fn static_field(c: &Chrome, variant: Variant) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .mt(px(field_lift(variant)))
        .h(px((field_font(variant) * 1.3).round()))
        .line_height(px((field_font(variant) * 1.3).round()))
        .text_size(px(field_font(variant)))
        .text_color(c.p.placeholder)
        .child(SharedString::from(crate::omnibox::placeholder(
            None,
            incognito(c),
        )))
        .into_any_element()
}

fn row_title(c: &Chrome, index: usize, s: &Suggestion) -> AnyElement {
    let (title, accessory) = suggestion_labels(s);
    div()
        .debug_selector(move || format!("suggestion-title-{index}"))
        .flex_shrink(1.)
        .min_w_0()
        .overflow_hidden()
        .flex()
        .items_center()
        .whitespace_nowrap()
        .text_size(px(font_title()))
        .child(
            div()
                .flex_shrink(0.)
                .max_w_full()
                .truncate()
                .text_color(c.p.text)
                .child(SharedString::from(title)),
        )
        .when_some(accessory, |this, accessory| {
            this.child(
                div()
                    .flex_shrink(1.)
                    .min_w_0()
                    .truncate()
                    .text_color(c.p.text_secondary)
                    .child(SharedString::from(format!(" — {accessory}"))),
            )
        })
        .into_any_element()
}

fn suggestion_row(
    c: &Chrome,
    index: usize,
    s: &Suggestion,
    selected: bool,
    trailing: Option<String>,
    live: bool,
) -> AnyElement {
    let hint = trailing.or_else(|| row_hint(s));
    let removable = live && removable_url(Some(s)).is_some();
    let group = SharedString::from(format!("suggestion-row-{index}"));
    let selected_fill = hsla(c.look.theme.command_bar_selected());
    let pick = c.emit.clone();
    let remove = c.emit.clone();
    let remove_shown = removable;
    let spoken = match suggestion_labels(s) {
        (title, Some(accessory)) => format!("{title} \u{2014} {accessory}"),
        (title, None) => title,
    };
    let parsed_hint = hint.map(|hint| {
        match hint
            .strip_suffix("  \u{21e5}")
            .or_else(|| hint.strip_suffix('\u{21e5}'))
        {
            Some(prefix) => (prefix.trim_end().to_owned(), true),
            None => (hint, false),
        }
    });
    let spoken = match &parsed_hint {
        Some((label, true)) => format!("{spoken} \u{2014} {label}, Press Tab"),
        Some((label, false)) => format!("{spoken} \u{2014} {label}"),
        None => spoken,
    };
    ListRow::command_option_with(
        ("suggestion", index),
        crate::i18n::shared(spoken.into()),
        selected,
        CommandOptionLook {
            fill: selected_fill,
            hover: c.p.command_hover,
            inset: ROW_PAD_X,
            gap: ROW_GAP,
        },
    )
    .debug_selector(move || format!("suggestion-{index}"))
    .group(group.clone())
    .h(px(ROW_HEIGHT))
    .my(px(ROW_GAP_Y))
    .when(live, |this| {
        this.on_click(move |_, window, cx| pick.send(Msg::Panel(PanelMsg::Pick(index)), window, cx))
    })
    .child(
        div()
            .flex_none()
            .debug_selector(move || format!("suggestion-icon-{index}"))
            .child(suggestion_icon(c, s, c.p.text_secondary)),
    )
    .child(row_title(c, index, s))
    .child(div().flex_1())
    .when_some(parsed_hint, |this, (label, has_tab)| {
        this.child(
            div()
                .debug_selector(move || format!("suggestion-hint-{index}"))
                .flex()
                .items_center()
                .gap(px(space::XS))
                .flex_shrink(1.0)
                .min_w_0()
                .max_w(px(180.))
                .text_size(px(font_small()))
                .text_color(c.p.text_tertiary)
                .child(
                    crate::primitives::fade_label::fade_label(
                        label,
                        c.p.text_tertiary,
                        font_small(),
                    )
                    .hug(),
                )
                .when(has_tab, |this| {
                    this.child(
                        div()
                            .flex_none()
                            .child(SharedString::new_static("\u{21e5}")),
                    )
                }),
        )
    })
    .when(remove_shown, |this| {
        this.child(
            div()
                .debug_selector(move || format!("suggestion-remove-{index}"))
                .flex_none()
                .when(!selected, |this| {
                    this.opacity(0.)
                        .group_hover(group.clone(), |style| style.opacity(1.))
                })
                .child(
                    IconButton::new(("suggestion-remove", index), Icon::XMark, c.p)
                        .size(icon_button::S)
                        .tooltip("Remove from History", c.p)
                        .on_click(move |_, window, cx| {
                            remove.send(Msg::Panel(PanelMsg::Remove(index)), window, cx);
                        }),
                ),
        )
    })
    .into_any_element()
}

pub fn list_below(variant: Variant) -> f32 {
    if variant == Variant::Dropdown {
        DROPDOWN_LIST_BELOW
    } else {
        LIST_BELOW
    }
}

pub fn list_height(c: &Chrome, variant: Variant, rows: usize) -> f32 {
    if rows == 0 {
        0.0
    } else {
        rows as f32 * snap(c, ROW_PITCH) + snap(c, list_below(variant))
    }
}

pub fn panel_height(c: &Chrome, variant: Variant, list: f32) -> f32 {
    let bottom = match variant {
        Variant::Dropdown => 0.0,
        Variant::Hero => snap(c, footer_height(true)),
        _ => snap(c, footer_height(false)),
    };
    field_height(c, variant) + list + bottom
}

fn add_chip(c: &Footer, compact: bool) -> AnyElement {
    let emit = c.emit.clone();
    PillButton::bar("command-add", "Open a tab or file", &c.look)
        .selector("command-add")
        .leading(Icon::ArrowUpRight)
        .icon_only(compact)
        .on_click(move |event, window, cx| {
            emit.send(
                Msg::Panel(PanelMsg::AddMenu(Some(event.position()))),
                window,
                cx,
            )
        })
        .into_any_element()
}

fn dictate_button(c: &Footer, id: &'static str) -> AnyElement {
    let emit = c.emit.clone();
    IconButton::new(id, Icon::Mic, &c.look.p)
        .bar(&c.look)
        .selector(id)
        .tooltip("Dictate", &c.look.p)
        .on_click(move |_, window, cx| emit.send(Msg::Panel(PanelMsg::Dictate), window, cx))
        .into_any_element()
}

fn go_button(c: &Footer, compact: bool, icon_only: bool) -> AnyElement {
    let emit = c.emit.clone();
    let go = PillButton::bar("command-go", c.label.clone(), &c.look)
        .selector("command-go")
        .primary(true)
        .disabled(!c.enabled)
        .min_width(if compact { 0. } else { GO_MIN_WIDTH })
        .icon_only(icon_only)
        .on_click(move |_, window, cx| emit.send(Msg::Panel(PanelMsg::Go), window, cx));
    div()
        .flex_none()
        .ml(px(if compact { COMPACT_PAD } else { GO_BEFORE }))
        .child(if !compact || icon_only {
            go.trailing(Icon::Return)
        } else {
            go
        })
        .into_any_element()
}

fn bottom_row(c: &Footer, [left, right]: [f32; 2], add: AnyElement, go: AnyElement) -> AnyElement {
    let hero = c.hero;
    let live = c.live;
    div()
        .flex_none()
        .flex()
        .items_end()
        .pl(px(left))
        .pr(px(right))
        .pb(px(footer_edge(hero)))
        .h(px(footer_height(hero)))
        .child(add)
        .child(div().flex_1().min_w(px(COMPACT_PAD)))
        .child(dictate_button(
            c,
            if live { "command-mic" } else { "ntp-mic" },
        ))
        .child(go)
        .into_any_element()
}

fn site_controls_button(c: &Chrome) -> AnyElement {
    let emit = c.emit.clone();
    IconButton::new("command-site-controls", Icon::Info, c.p)
        .square(SITE_CONTROLS_BOX, SITE_CONTROLS_BOX / 2.0)
        .glyph(SITE_CONTROLS_GLYPH)
        .color(c.p.text_secondary)
        .tooltip("Site Controls", c.p)
        .on_click(move |_, window, cx| emit.send(Msg::Panel(PanelMsg::SiteControls), window, cx))
        .into_any_element()
}

fn body(
    c: &Chrome,
    variant: Variant,
    command: Option<(&CommandPanel, AnyElement)>,
    width: f32,
) -> gpui::Div {
    let panel = command.as_ref().map(|(panel, _)| *panel);
    let compact = c.state.settings.compact_toolbar;
    let hero = variant.hero();
    let dropdown = variant == Variant::Dropdown;
    let field = match command {
        Some((_, input)) => div()
            .debug_selector(|| "command-field".into())
            .flex_1()
            .min_w_0()
            .mt(px(field_lift(variant)))
            .child(input)
            .into_any_element(),
        None => static_field(c, variant),
    };
    let scope = panel.and_then(|p| p.scope.as_ref());
    let (left, right, gap) = match variant {
        Variant::Dropdown => (DROPDOWN_LEFT, DROPDOWN_RIGHT, DROPDOWN_GAP),
        _ => (PANEL_ICON_LEFT, FIELD_RIGHT, PANEL_GAP),
    };
    let field_row = div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(field_row_height(variant, compact)))
        .pl(px(left))
        .pr(px(right))
        .gap(px(gap))
        .child(leading_icon(c, variant, panel))
        .when_some(scope, |this, scope| this.child(scope_chip(c, scope, hero)))
        .child(field)
        .when(
            dropdown
                && c.window.kind != WindowKind::LittleArdia
                && c.active.is_some_and(|t| !t.url.is_empty()),
            |this| this.child(site_controls_button(c)),
        );
    let hovered = c.emit.clone();
    let rows = div()
        .id("command-rows")
        .flex()
        .flex_col()
        .when(super::motion::live(), |this| {
            this.on_hover(move |over, window, cx| {
                hovered.send(Msg::Panel(PanelMsg::RowsHovered(*over)), window, cx)
            })
        })
        .when_some(
            panel.and_then(|p| suggestion_list(c, p, variant)),
            |this, list| this.child(list),
        )
        .when(!dropdown, |this| {
            this.child(layout::footer(c, hero, width, panel))
        });
    div().flex().flex_col().child(field_row).child(rows)
}

pub fn surface_shadows(p: &crate::look::Palette, variant: Variant) -> Vec<gpui::BoxShadow> {
    if variant.hero() {
        crate::primitives::tokens::layered_shadows(
            &ardia_theme::tokens::shadow::RESTING_LIFT,
            p.dark,
        )
    } else {
        vec![level_shadow(
            p.panel_shadow,
            &ardia_theme::tokens::shadow::DIALOG,
        )]
    }
}

fn surface(c: &Chrome, variant: Variant, radius: f32) -> gpui::Div {
    let p = c.p;
    let base = div()
        .rounded(px(radius))
        .bg(p.ntp_bar)
        .border(px(HAIRLINE))
        .border_color(p.ntp_bar_border);
    if variant.hero() {
        base.p(px(HERO_INSET)).shadow(surface_shadows(p, variant))
    } else {
        base.shadow(surface_shadows(p, variant))
    }
}

pub fn hero_bar(c: &Chrome, bar: Rect, covered: bool) -> AnyElement {
    let shell = if covered {
        div().h(px(bar.h))
    } else {
        surface(c, Variant::Hero, panel_radius(Variant::Hero))
    };
    shell
        .id("ntp-bar")
        .debug_selector(|| "ntp-bar".into())
        .absolute()
        .left(px(bar.x))
        .top(px(bar.y))
        .w(px(bar.w))
        .cursor_text()
        .on_click(c.emit.click(Msg::OpenCommandPanel {
            new_tab: false,
            text: None,
        }))
        .child(crate::onboarding::tour::probe(
            c.window.id.clone(),
            crate::onboarding::tour::Anchor::CommandBar,
        ))
        .when(!covered, |this| {
            this.child(body(c, Variant::Hero, None, bar.w))
        })
        .into_any_element()
}

fn dropped_files_land(
    c: &Chrome,
    panel: &CommandPanel,
) -> Option<crate::window::file_drop::FileDrop> {
    use crate::window::file_drop::FileDrop;
    let installs = crate::sidebar::drag::installs_dropped_extensions(c);
    if panel.is_hero() {
        return panel
            .hero_tab
            .as_ref()
            .map(|tab| FileDrop::new_tab_page(tab, installs));
    }
    match &panel.new_tab {
        Some(ardia_state::windows::NewTabTarget::Into(tab)) => {
            Some(FileDrop::command_bar(tab, installs))
        }
        _ => None,
    }
}

pub fn command_panel(c: &Chrome, panel: &CommandPanel) -> AnyElement {
    let variant = panel.variant;
    let frame = panel_frame(c, variant, panel.list_shown());
    let radius = panel_radius(variant);
    let keys = c.emit.clone();
    let tab_emit = c.emit.clone();
    let leave_emit = c.emit.clone();
    let next_emit = c.emit.clone();
    let previous_emit = c.emit.clone();
    let copy_emit = c.emit.clone();
    let leaves_scope = panel.scope.is_some() && panel.typed().is_empty();
    let look = super::motion::look();
    let live = look.as_ref().is_none_or(|look| look.live);
    let menu = panel.add_menu.filter(|_| live).map(|at| add_menu(c, at));
    let pose = look.map(|look| look.pose);
    let (left, top, width) = match &pose {
        Some(pose) => match pose.clip {
            Some(clip) => (clip.x, clip.y, clip.w),
            None => (frame.left + pose.dx, frame.top + pose.dy, frame.width),
        },
        None => (frame.left, frame.top, frame.width),
    };
    let clip = pose.as_ref().and_then(|pose| pose.clip);
    let outline = pose.as_ref().map_or(radius, |pose| pose.radius);
    let inset = layout::panel_inset(c, variant.hero());
    let shell = if c.p.glass {
        c.p.passive_command_panel("command-panel", outline)
            .p(px(inset))
    } else {
        crate::content::web_slot::page_hole_shell(
            surface(c, variant, outline).id("command-panel"),
            outline,
        )
    };
    shell
        .debug_selector(|| "command-panel".into())
        .opacity_group()
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(width))
        .when_some(pose.as_ref(), |this, pose| {
            this.opacity(pose.opacity)
                .when(pose.scale < 1.0, |this| this.scale(pose.scale))
        })
        .when_some(clip, |this, clip| this.h(px(clip.h)).overflow_hidden())
        .when_some(dropped_files_land(c, panel).filter(|_| live), |this, to| {
            crate::window::page_overlays::takes_tab_drops(this, c, to)
        })
        .when(live, |this| {
            this.occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .capture_action(move |_: &AcceptCompletion, window, cx| {
                    cx.stop_propagation();
                    tab_emit.send(Msg::Panel(PanelMsg::Key(PanelKey::Tab)), window, cx);
                })
                .capture_action(move |_: &NextLine, window, cx| {
                    cx.stop_propagation();
                    next_emit.send(Msg::Panel(PanelMsg::Key(PanelKey::Next)), window, cx);
                })
                .capture_action(move |_: &PreviousLine, window, cx| {
                    cx.stop_propagation();
                    previous_emit.send(Msg::Panel(PanelMsg::Key(PanelKey::Previous)), window, cx);
                })
                .capture_action(move |_: &Copy, window, cx| {
                    copy_emit.send(Msg::Panel(PanelMsg::Copying), window, cx);
                })
                .capture_action(move |_: &Backspace, window, cx| {
                    if leaves_scope {
                        cx.stop_propagation();
                        leave_emit.send(
                            Msg::Panel(PanelMsg::Key(PanelKey::LeaveScope)),
                            window,
                            cx,
                        );
                    }
                })
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    if let Some(key) = panel_key(event) {
                        cx.stop_propagation();
                        keys.send(Msg::Panel(PanelMsg::Key(key)), window, cx);
                    }
                })
        })
        .child(
            div()
                .debug_selector(|| "command-body".into())
                .relative()
                .rounded(px(radius))
                .overflow_hidden()
                .when_some(clip, |this, clip| {
                    this.flex_none()
                        .w(px(frame.width - 2.0 * inset))
                        .ml(px(frame.left - clip.x))
                        .mt(px(frame.top - clip.y))
                })
                .when_some(panel.scope.as_ref(), |this, scope| {
                    this.child(scope_pulse(c, scope, radius))
                })
                .child(slots::popup(c, variant, panel, frame.width, live)),
        )
        .children(menu)
        .into_any_element()
}

pub fn panel_key(event: &KeyDownEvent) -> Option<PanelKey> {
    let stroke = &event.keystroke;
    let m = stroke.modifiers;
    match stroke.key.as_str() {
        "pageup" if !m.modified() => Some(PanelKey::PageUp),
        "pagedown" if !m.modified() => Some(PanelKey::PageDown),
        "tab" if m.shift && !m.control && !m.platform && !m.alt => Some(PanelKey::Previous),
        "n" if m.control && !m.platform && !m.alt && !m.shift => Some(PanelKey::Next),
        "p" if m.control && !m.platform && !m.alt && !m.shift => Some(PanelKey::Previous),
        "delete" if m.shift && !m.platform && !m.control && !m.alt => {
            Some(PanelKey::RemoveSelected)
        }
        "enter" if m.alt || m.control || (m.platform && m.shift) => Some(PanelKey::Enter {
            meta: m.platform,
            alt: m.alt,
            shift: m.shift,
            ctrl: m.control,
        }),
        _ => None,
    }
}

pub fn add_menu_entries(
    state: &ardia_state::BrowserState,
    window: &ardia_state::WindowId,
) -> Vec<MenuEntry> {
    let tabs: Vec<MenuEntry> = other_open_tabs(state, window)
        .into_iter()
        .map(|(tab, title)| {
            MenuItem::new(format!("tab:{}", tab.as_str()), title)
                .msg(Msg::Panel(PanelMsg::SwitchTo(tab)))
                .entry()
        })
        .collect();
    let files = vec![
        MenuItem::new("files", "Open File…")
            .symbol("doc")
            .msg(Msg::Panel(PanelMsg::OpenFile))
            .entry(),
    ];
    sections(vec![tabs, files])
}

fn add_menu(c: &Chrome, at: gpui::Point<gpui::Pixels>) -> AnyElement {
    let emit = c.emit.clone();
    div()
        .child(
            gpui::deferred(
                div()
                    .id("command-add-menu-catcher")
                    .absolute()
                    .size(px(100_000.))
                    .left(px(-50_000.))
                    .top(px(-50_000.))
                    .occlude()
                    .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                        emit.send(Msg::Panel(PanelMsg::AddMenu(None)), window, cx);
                    }),
            )
            .with_priority(2),
        )
        .child(entries_menu(
            c,
            "command-add-menu",
            add_menu_entries(c.state, &c.window.id),
            at,
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_shadows_come_from_the_dialog_and_resting_lift_tokens() {
        use ardia_theme::tokens::shadow;
        use ardia_theme::{ProfileColor, Theme, ThemeFamily};
        for dark in [false, true] {
            let theme = Theme::preset(ThemeFamily::Preset(ProfileColor::Neutral), dark);
            let p = crate::look::Palette::new(&theme, &theme.treatment(), theme.roles.text_primary);
            let dropdown = surface_shadows(&p, Variant::Dropdown);
            assert_eq!(dropdown.len(), 1);
            assert_eq!(dropdown[0].blur_radius, px(shadow::DIALOG.radius));
            assert_eq!(dropdown[0].offset.y, px(shadow::DIALOG.offset[1]));
            assert!((dropdown[0].color.a - theme.roles.panel_shadow_opacity).abs() < 1e-4);
            let hero = surface_shadows(&p, Variant::Hero);
            assert_eq!(
                hero,
                crate::primitives::tokens::layered_shadows(&shadow::RESTING_LIFT, dark)
            );
            assert_eq!(hero[0].blur_radius, px(2.0));
            assert!((hero[1].color.a - 0.04).abs() < 1e-4);
        }
    }

    #[test]
    fn go_and_command_bar_share_the_bottom_corner_center() {
        for variant in [Variant::Hero, Variant::Panel, Variant::Floating] {
            let inset = if variant.hero() { HERO_INSET } else { 0.0 };
            let edge = HAIRLINE + inset + footer_edge(variant.hero());
            assert_eq!(panel_radius(variant), edge + pill_height::BAR / 2.0);
        }
    }

    #[test]
    fn field_rows_and_fonts_follow_the_old_tokens() {
        assert_eq!(field_row_height(Variant::Panel, false), 55.0);
        assert_eq!(field_row_height(Variant::Panel, true), 55.0 - 2.0 * 7.0);
        assert_eq!(field_row_height(Variant::Hero, false), 60.0);
        assert_eq!(field_row_height(Variant::Dropdown, false), 44.0);
        assert_eq!(field_font(Variant::Panel), 13.0);
        assert_eq!(field_font(Variant::Floating), 15.0);
        assert_eq!(field_font(Variant::Hero), 17.0);
        assert!((PANEL_ICON_LEFT + ICON_SLOT + PANEL_GAP - ROW_TEXT_LEFT).abs() < 1e-4);
        assert_eq!((ROW_ICON_CENTER, ROW_TEXT_LEFT), (29.0, 48.0));
        assert!((HERO_INSET * 2.0 + HERO_ROW + footer_height(true) - 112.0).abs() < 1e-4);
    }
}
