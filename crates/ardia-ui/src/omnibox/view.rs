mod layout;

use layout::{Footer, fit_toolbar, snap};
pub use layout::{field_height, list_room};
use std::time::Duration;

use crate::primitives::a11y::{Accessible, Role};
use crate::scale::px;
use ardia_state::model::EffectiveLayout;
use ardia_state::omnibox::site_search::SearchScope;
use ardia_state::omnibox::suggest::Suggestion;
use ardia_state::tabs::SecurityState;
use ardia_state::windows::WindowKind;
use ardia_theme::FieldSurface;
use ardia_theme::layout::{sidebar, toolbar};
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
use crate::primitives::controls::{IconButton, shadow, tooltip};
use crate::primitives::favicon::{favicon_of, render_favicon};
use crate::primitives::glass::GlassState;
use crate::primitives::glass_states::{GlassBacking, GlassStates, stateful_glass_in};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::text_input::{
    AcceptCompletion, Backspace, Copy, InputStyle, NextLine, PreviousLine,
};
use crate::primitives::theme_bridge::hsla;
use crate::window::chrome::Chrome;
use crate::window::layout::{ARC_FIELD_GAP, ARC_FIELD_ROW, Rect};

pub const ICON_SLOT: f32 = 18.0;
pub const LEADING_ICON: f32 = 18.0;
pub const PANEL_ROW: f32 = 55.0;
pub const HERO_ROW: f32 = 60.0;
pub const PANEL_ICON_LEFT: f32 = 21.0;
pub const HERO_ICON_LEFT: f32 = 18.0;
pub const FIELD_RIGHT: f32 = 18.0;
pub const PANEL_GAP: f32 = 6.5;
pub const HERO_GAP: f32 = 8.0;
pub const DROPDOWN_ROW: f32 = 44.0;
pub const DROPDOWN_LEFT: f32 = 13.0;
pub const DROPDOWN_RIGHT: f32 = 9.0;
pub const DROPDOWN_GAP: f32 = 9.0;
pub const SITE_CONTROLS_GLYPH: f32 = 15.0;
pub const SITE_CONTROLS_BOX: f32 = 26.0;
pub const BOTTOM_LEFT: f32 = 14.0;
pub const BOTTOM_HERO_LEFT: f32 = 13.0;
pub const BOTTOM_RIGHT: f32 = 13.0;
pub const BOTTOM_HERO_RIGHT: f32 = 15.0;
pub const BOTTOM_HEIGHT: f32 = 52.0;
pub const BOTTOM_HERO_HEIGHT: f32 = 43.0;
pub const BOTTOM_HERO_BELOW: f32 = 8.0;
pub const MIC_GLYPH: f32 = 14.0;
pub const MIC_BOX: f32 = 30.0;
pub const MIC_RADIUS: f32 = 7.0;
pub const CHIP_HEIGHT: f32 = 32.0;
pub const CHIP_LEFT: f32 = 9.0;
pub const CHIP_RIGHT: f32 = 12.0;
pub const CHIP_GAP: f32 = 5.0;
pub const CHIP_GLYPH: f32 = 10.0;
pub const CHIP_GLYPH_BOX: f32 = 14.0;
pub const GO_BEFORE: f32 = 8.0;
const COMPACT_PAD: f32 = 3.0;
pub const GO_MIN_WIDTH: f32 = 99.0;
pub const GO_HEIGHT: f32 = 32.0;
pub const GO_PAD_X: f32 = 16.0;
pub const GO_GAP: f32 = 6.0;
pub const GO_GLYPH: f32 = 11.0;
pub const GO_GLYPH_BOX: f32 = 14.0;
pub const GO_GLYPH_ALPHA: f32 = 0x99 as f32 / 255.0;
pub const GO_HOVER_OPACITY: f32 = 0.9;
pub const GO_PRESSED_OPACITY: f32 = 0.78;
pub const LIST_X: f32 = 8.0;
pub const DROPDOWN_LIST_X: f32 = 6.0;
pub const LIST_BELOW: f32 = 2.0;
pub const DROPDOWN_LIST_BELOW: f32 = 6.0;
pub const ROW_HEIGHT: f32 = 36.0;
pub const ROW_GAP_Y: f32 = 2.0;
const ROW_PITCH: f32 = ROW_HEIGHT + 2.0 * ROW_GAP_Y;
pub const ROW_RADIUS: f32 = 8.0;
pub const ROW_PAD_X: f32 = 13.0;
pub const ROW_GAP: f32 = 11.0;
pub const ROW_ICON: f32 = 13.0;
pub const ROW_CALC_ICON: f32 = 14.0;
pub const ROW_ICON_BOX: f32 = 16.0;
pub const REMOVE_BOX: f32 = 22.0;
pub const REMOVE_GLYPH: f32 = 10.0;
pub const REMOVE_RADIUS: f32 = 6.0;
pub const SCOPE_HEIGHT: f32 = 26.0;
pub const SCOPE_HERO_HEIGHT: f32 = 28.0;
pub const SCOPE_RADIUS: f32 = 8.0;
pub const SCOPE_LEFT: f32 = 7.0;
pub const SCOPE_RIGHT: f32 = 9.0;
pub const SCOPE_GAP: f32 = 6.0;
pub const SCOPE_FAVICON: f32 = 14.0;
pub const SCOPE_MAX_WIDTH: f32 = 220.0;
pub const HERO_RADIUS: f32 = 20.0;
pub const DROPDOWN_RADIUS: f32 = 12.0;
pub const HAIRLINE: f32 = 0.5;
pub const HERO_INSET: f32 = 0.5;
pub const DIALOG_SHADOW_Y: f32 = 10.0;
pub const DIALOG_SHADOW_BLUR: f32 = 24.0;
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
pub const GO_GLASS: GlassStates = GlassStates {
    rest: Some(GlassState::Lit),
    lit: GlassState::Pressed,
    pressed: Some(GlassState::Active),
};

fn native_glass(c: &Footer, group: SharedString, radius: f32, states: GlassStates) -> AnyElement {
    stateful_glass_in(group, &c.look, radius, states, GlassBacking::Native).into_any_element()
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

fn selected_fill(c: &Chrome) -> Hsla {
    hsla(c.look.theme.command_bar_selected())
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
    let plan = crate::content::toolbar::plan(
        row,
        (card.w - corner_room).max(0.0),
        c.layout.frame.radius,
        sidebar_toggle,
        casting,
        feed.actions_of(&c.window.profile_id).len(),
    );
    UrlAnchor {
        left: card.x + plan.field_left,
        top: card.y,
        width: plan.field_width,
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
        .rounded(px(SCOPE_RADIUS))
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
    let fallback = c
        .look
        .theme
        .power_up_color
        .unwrap_or(c.look.theme.roles.accent);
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
                    let x = t / rise_share;
                    1.0 - (1.0 - x).powi(3)
                } else {
                    let x = (t - rise_share) / (1.0 - rise_share);
                    let eased = if x < 0.5 {
                        2.0 * x * x
                    } else {
                        1.0 - (-2.0 * x + 2.0).powi(2) / 2.0
                    };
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

fn row_title(c: &Chrome, s: &Suggestion) -> AnyElement {
    let (title, accessory) = suggestion_labels(s);
    div()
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
    let hover_fill = c.p.command_hover;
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
    div()
        .id(("suggestion", index))
        .a11y(Role::ListBoxOption, spoken)
        .aria_selected(selected)
        .debug_selector(move || format!("suggestion-{index}"))
        .group(group.clone())
        .h(px(ROW_HEIGHT))
        .my(px(ROW_GAP_Y))
        .rounded(px(ROW_RADIUS))
        .px(px(ROW_PAD_X))
        .gap(px(ROW_GAP))
        .flex()
        .items_center()
        .when(selected, |this| this.bg(selected_fill(c)))
        .when(!selected, |this| {
            this.hover(move |style| style.bg(hover_fill))
        })
        .when(live, |this| {
            this.on_click(move |_, window, cx| {
                pick.send(Msg::Panel(PanelMsg::Pick(index)), window, cx)
            })
        })
        .child(suggestion_icon(c, s, c.p.text_secondary))
        .child(row_title(c, s))
        .child(div().flex_1())
        .when_some(parsed_hint, |this, (label, has_tab)| {
            this.child(
                div()
                    .debug_selector(move || format!("suggestion-hint-{index}"))
                    .flex()
                    .items_center()
                    .gap(px(4.))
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
            let hover = c.p.toolbar_hover;
            let pressed = c.p.toolbar_pressed;
            this.child(
                div()
                    .id(("suggestion-remove", index))
                    .a11y_button("Remove from History")
                    .debug_selector(move || format!("suggestion-remove-{index}"))
                    .flex_none()
                    .size(px(REMOVE_BOX))
                    .rounded(px(REMOVE_RADIUS))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!selected, |this| {
                        this.opacity(0.)
                            .group_hover(group.clone(), |style| style.opacity(1.))
                    })
                    .hover(move |style| style.bg(hover))
                    .active(move |style| style.bg(pressed))
                    .tooltip(tooltip("Remove from History".into(), c.p))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        remove.send(Msg::Panel(PanelMsg::Remove(index)), window, cx);
                    })
                    .child(icon(Icon::XMark, REMOVE_GLYPH, c.p.text_secondary)),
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
        Variant::Hero => {
            snap(c, BOTTOM_HERO_HEIGHT) + snap(c, BOTTOM_HERO_BELOW) + 2.0 * snap(c, HERO_INSET)
        }
        _ => snap(c, BOTTOM_HEIGHT),
    };
    field_height(c, variant) + list + bottom
}

fn suggestion_list(c: &Chrome, panel: &CommandPanel, variant: Variant) -> Option<AnyElement> {
    let look = super::motion::look().map(|look| look.list);
    if !panel.list_shown() && look.as_ref().is_none_or(|l| l.height <= 0.0) {
        return None;
    }
    let dropdown = variant == Variant::Dropdown;
    let selected = panel.selected_index();
    let trailing = panel.tab_scope_hint();
    let live = super::motion::live();
    let shown = panel.result.items.len();
    let rows_in = look.as_ref().and_then(|l| l.rows_in);
    let height = look.as_ref().map_or_else(
        || list_height(c, variant, shown).min(list_room(c, variant)),
        |look| look.height,
    );
    if live && (panel.scroll.bounds().size.height - px(height)).abs() > gpui::px(0.01) {
        panel.scroll.scroll_to_item(selected);
    }
    let slot = |row: AnyElement| div().flex_none().h(px(ROW_PITCH)).child(row);
    let list = div()
        .id("command-suggestions")
        .debug_selector(|| "command-suggestions-viewport".into())
        .role(Role::ListBox)
        .flex()
        .flex_col()
        .flex_none()
        .h(px(height))
        .overflow_hidden()
        .when(live, |this| this.overflow_y_scroll())
        .track_scroll(&panel.scroll)
        .px(px(if dropdown { DROPDOWN_LIST_X } else { LIST_X }))
        .pb(px(list_below(variant)))
        .children(panel.result.items.iter().enumerate().map(|(index, s)| {
            let row = suggestion_row(
                c,
                index,
                s,
                index == selected,
                (index == 0).then(|| trailing.clone()).flatten(),
                live,
            );
            match rows_in {
                Some((from, alpha)) if index >= from => slot(row).opacity(alpha),
                _ => slot(row),
            }
        }))
        .when_some(look.as_ref(), |this, look| {
            this.children(look.rows_out.iter().enumerate().map(|(at, s)| {
                slot(suggestion_row(c, shown + at, s, false, None, false)).opacity(look.out_alpha)
            }))
        });
    Some(list.into_any_element())
}

fn add_chip(c: &Footer, compact: bool) -> AnyElement {
    let p = c.look.p;
    let glass = c.look.glass;
    let emit = c.emit.clone();
    let group = SharedString::new_static("command-add-chip");
    div()
        .id("command-add")
        .a11y_button("Open a tab or file")
        .debug_selector(|| "command-add".into())
        .group(group.clone())
        .relative()
        .flex_none()
        .h(px(CHIP_HEIGHT))
        .rounded(px(CHIP_HEIGHT / 2.0))
        .when(!compact, |this| {
            this.pl(px(CHIP_LEFT)).pr(px(CHIP_RIGHT)).gap(px(CHIP_GAP))
        })
        .when(compact, |this| {
            this.w(px(CHIP_HEIGHT))
                .justify_center()
                .tooltip(tooltip(crate::i18n::t("Open a tab or file").into(), &p))
        })
        .flex()
        .items_center()
        .cursor_pointer()
        .when(glass, |this| {
            this.child(native_glass(
                c,
                group.clone(),
                CHIP_HEIGHT / 2.0,
                GlassStates::TILE,
            ))
            .active(move |style| style.bg(p.toolbar_pressed))
        })
        .when(!glass, |this| {
            this.border(px(1.))
                .border_color(p.chip_border)
                .hover(move |style| style.bg(p.row_hover))
                .active(move |style| style.bg(p.toolbar_pressed))
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |event, window, cx| {
            emit.send(
                Msg::Panel(PanelMsg::AddMenu(Some(event.position()))),
                window,
                cx,
            )
        })
        .child(
            div()
                .relative()
                .flex_none()
                .size(px(CHIP_GLYPH_BOX))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    icon(Icon::ArrowUpRight, CHIP_GLYPH, p.chip_text)
                        .weight(crate::icon_picker::symbols::SymbolWeight::Medium),
                ),
        )
        .children((!compact).then(|| {
            div()
                .debug_selector(|| "command-add-label".into())
                .relative()
                .whitespace_nowrap()
                .text_size(px(font_panel()))
                .text_color(p.chip_text)
                .child(crate::i18n::t("Open a tab or file"))
        }))
        .into_any_element()
}

fn dictate_button(c: &Footer, id: &'static str) -> AnyElement {
    let glyph = hsla(c.look.theme.quiet_bar_glyph());
    let emit = c.emit.clone();
    if !c.look.glass {
        return IconButton::new(id, Icon::Mic, &c.look.p)
            .selector(id)
            .square(MIC_BOX, MIC_RADIUS)
            .glyph(MIC_GLYPH)
            .color(glyph)
            .tooltip("Dictate", &c.look.p)
            .on_click(move |_, window, cx| emit.send(Msg::Panel(PanelMsg::Dictate), window, cx))
            .into_any_element();
    }
    let pressed = c.look.p.toolbar_pressed;
    let group = SharedString::new_static(id);
    div()
        .id(id)
        .debug_selector(move || id.into())
        .a11y_button("Dictate")
        .group(group.clone())
        .relative()
        .flex_none()
        .size(px(GO_HEIGHT))
        .rounded(px(GO_HEIGHT / 2.0))
        .flex()
        .items_center()
        .justify_center()
        .child(native_glass(
            c,
            group,
            GO_HEIGHT / 2.0,
            GlassStates::HOVER_ONLY,
        ))
        .active(move |style| style.bg(pressed))
        .tooltip(tooltip("Dictate".into(), &c.look.p))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| emit.send(Msg::Panel(PanelMsg::Dictate), window, cx))
        .child(div().relative().child(icon(Icon::Mic, MIC_GLYPH, glyph)))
        .into_any_element()
}

fn go_button(c: &Footer, compact: bool, icon_only: bool) -> AnyElement {
    let enabled = c.enabled;
    let glass = c.look.glass;
    let quiet = hsla(c.look.theme.quiet_go_label());
    let text = match (enabled, glass) {
        (false, _) => quiet,
        (true, true) => c.look.p.text,
        (true, false) => c.look.p.on_go,
    };
    let glyph = if enabled {
        text.opacity(GO_GLYPH_ALPHA)
    } else {
        text
    };
    let emit = c.emit.clone();
    let pressed = c.look.p.toolbar_pressed;
    let group = SharedString::new_static("command-go");
    div()
        .id("command-go")
        .a11y_button(c.label.clone())
        .aria_disabled(!enabled)
        .debug_selector(|| "command-go".into())
        .group(group.clone())
        .relative()
        .flex_none()
        .ml(px(if compact { COMPACT_PAD } else { GO_BEFORE }))
        .min_w(px(if compact { GO_HEIGHT } else { GO_MIN_WIDTH }))
        .px(px(if compact { COMPACT_PAD } else { GO_PAD_X }))
        .when(icon_only, |this| {
            this.tooltip(tooltip(c.label.clone(), &c.look.p))
        })
        .h(px(GO_HEIGHT))
        .rounded(px(GO_HEIGHT / 2.0))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(GO_GAP))
        .when(!glass, |this| {
            this.bg(if enabled {
                c.look.p.go
            } else {
                hsla(c.look.theme.idle_go_fill())
            })
            .when(enabled, |this| {
                this.hover(|style| style.opacity(GO_HOVER_OPACITY))
                    .active(|style| style.opacity(GO_PRESSED_OPACITY))
            })
        })
        .when(glass, |this| {
            let states = if enabled {
                GO_GLASS
            } else {
                GlassStates::held(GlassState::Rest)
            };
            this.child(native_glass(c, group.clone(), GO_HEIGHT / 2.0, states))
                .when(enabled, |this| this.active(move |style| style.bg(pressed)))
        })
        .when(enabled, |this| {
            this.cursor_pointer()
                .on_click(move |_, window, cx| emit.send(Msg::Panel(PanelMsg::Go), window, cx))
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .children((!icon_only).then(|| {
            div()
                .debug_selector(|| "command-go-label".into())
                .relative()
                .whitespace_nowrap()
                .text_size(px(font_title()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(text)
                .child(c.label.clone())
        }))
        .children((!compact || icon_only).then(|| {
            div()
                .debug_selector(|| "command-go-return".into())
                .relative()
                .flex_none()
                .size(px(GO_GLYPH_BOX))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    icon(Icon::Return, GO_GLYPH, glyph)
                        .weight(crate::icon_picker::symbols::SymbolWeight::Medium),
                )
        }))
        .into_any_element()
}

fn bottom_row(c: &Footer, [left, right]: [f32; 2], add: AnyElement, go: AnyElement) -> AnyElement {
    let hero = c.hero;
    let live = c.live;
    div()
        .flex_none()
        .flex()
        .items_center()
        .pl(px(left))
        .pr(px(right))
        .h(px(if hero {
            BOTTOM_HERO_HEIGHT
        } else {
            BOTTOM_HEIGHT
        }))
        .when(hero, |this| this.mb(px(BOTTOM_HERO_BELOW)))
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

fn body(c: &Chrome, variant: Variant, panel: Option<&CommandPanel>, width: f32) -> gpui::Div {
    let compact = c.state.settings.compact_toolbar;
    let hero = variant.hero();
    let dropdown = variant == Variant::Dropdown;
    let field = match panel {
        Some(panel) => div()
            .debug_selector(|| "command-field".into())
            .flex_1()
            .min_w_0()
            .mt(px(field_lift(variant)))
            .child(panel.input.clone())
            .into_any_element(),
        None => static_field(c, variant),
    };
    let scope = panel.and_then(|p| p.scope.as_ref());
    let (left, right, gap) = match variant {
        Variant::Dropdown => (DROPDOWN_LEFT, DROPDOWN_RIGHT, DROPDOWN_GAP),
        Variant::Hero => (HERO_ICON_LEFT, FIELD_RIGHT, HERO_GAP),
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

fn surface(c: &Chrome, variant: Variant) -> gpui::Div {
    let p = c.p;
    let black = gpui::black();
    let radius = if variant == Variant::Dropdown {
        DROPDOWN_RADIUS
    } else {
        HERO_RADIUS
    };
    let base = div()
        .rounded(px(radius))
        .bg(p.ntp_bar)
        .border(px(HAIRLINE))
        .border_color(p.ntp_bar_border);
    if variant.hero() {
        base.p(px(HERO_INSET)).shadow(vec![
            shadow(black.opacity(0.08), 0.5, 2.),
            shadow(black.opacity(0.04), 2., 1.),
        ])
    } else {
        base.shadow(vec![shadow(
            black.opacity(c.look.theme.roles.panel_shadow_opacity),
            DIALOG_SHADOW_Y,
            DIALOG_SHADOW_BLUR,
        )])
    }
}

pub fn hero_bar(c: &Chrome, bar: Rect, covered: bool) -> AnyElement {
    let shell = if covered {
        div().h(px(bar.h))
    } else {
        surface(c, Variant::Hero)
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

pub fn command_panel(c: &Chrome, panel: &CommandPanel) -> AnyElement {
    let variant = panel.variant;
    let frame = panel_frame(c, variant, panel.list_shown());
    let radius = if variant == Variant::Dropdown {
        DROPDOWN_RADIUS
    } else {
        HERO_RADIUS
    };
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
    crate::content::web_slot::page_hole_shell(surface(c, variant).id("command-panel"), radius)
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
                        .w(px(frame.width - 2.0 * HAIRLINE))
                        .ml(px(frame.left - clip.x))
                        .mt(px(frame.top - clip.y))
                })
                .when_some(panel.scope.as_ref(), |this, scope| {
                    this.child(scope_pulse(c, scope, radius))
                })
                .child(body(c, variant, Some(panel), frame.width)),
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
    fn field_rows_and_fonts_follow_the_old_tokens() {
        assert_eq!(field_row_height(Variant::Panel, false), 55.0);
        assert_eq!(field_row_height(Variant::Panel, true), 55.0 - 2.0 * 7.0);
        assert_eq!(field_row_height(Variant::Hero, false), 60.0);
        assert_eq!(field_row_height(Variant::Dropdown, false), 44.0);
        assert_eq!(field_font(Variant::Panel), 13.0);
        assert_eq!(field_font(Variant::Floating), 15.0);
        assert_eq!(field_font(Variant::Hero), 17.0);
        assert!((PANEL_ICON_LEFT + ICON_SLOT + PANEL_GAP + 2.5 - 48.0).abs() < 1e-4);
        assert!(
            (HERO_INSET * 2.0 + HERO_ROW + BOTTOM_HERO_HEIGHT + BOTTOM_HERO_BELOW + 0.0 - 112.0)
                .abs()
                < 1e-4
        );
    }

    #[test]
    fn the_go_button_steps_its_glass_like_the_old_app() {
        assert_eq!(GO_GLASS.rest, Some(GlassState::Lit));
        assert_eq!(GO_GLASS.lit, GlassState::Pressed);
        assert_eq!(GO_GLASS.pressed, Some(GlassState::Active));
    }
}
