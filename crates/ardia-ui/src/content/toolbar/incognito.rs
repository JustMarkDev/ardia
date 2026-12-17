use ardia_state::TabId;
use ardia_state::tabs::Tab;
use gpui::{AnyElement, Hsla, IntoElement, ParentElement, Styled, div, prelude::*};

use super::{ToolbarInk, is_new_tab_page, space};
use crate::primitives::a11y::Accessible;
use crate::primitives::icons::Icon;
use crate::scale::px;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IncognitoCuePlacement {
    None,
    SidebarHeader,
    SidebarAddressField,
    TabStrip,
    ToolbarLeadingPane,
    CustomBar,
    FloatingOverlay,
}

const ON_SCREEN_EPS: f32 = 0.5;

fn rect_on_screen(rect: Option<Rect>, width: f32) -> bool {
    rect.is_some_and(|rect| rect.x >= -ON_SCREEN_EPS && rect.right() <= width + ON_SCREEN_EPS)
}

pub fn incognito_cue_placement(c: &Chrome) -> IncognitoCuePlacement {
    if c.window.kind != ardia_state::windows::WindowKind::Incognito || c.layout.page_full_screen {
        return IncognitoCuePlacement::None;
    }
    if c.layout.strip.is_some() {
        return IncognitoCuePlacement::TabStrip;
    }
    let has_toolbar_row = c.layout.toolbar_row > 0.0;
    let docked_sidebar = c.layout.sidebar.is_some() && c.state.sidebar_shown(c.window.id.as_str());
    let peek_sidebar = rect_on_screen(c.layout.peek, c.layout.width);
    let sidebar_shows_field = c.layout.sidebar_field || crate::sidebar::footer::bottom_field(c);
    let sidebar_header_can_show =
        c.layout.sidebar_shows_address() || !ardia_theme::theme_look::hides("profile");
    let sidebar_can_show = sidebar_shows_field || sidebar_header_can_show;
    let use_sidebar = sidebar_can_show
        && (docked_sidebar
            || (peek_sidebar && (!has_toolbar_row || c.layout.sidebar_shows_address())));
    if use_sidebar && sidebar_shows_field {
        return IncognitoCuePlacement::SidebarAddressField;
    }
    if use_sidebar {
        return IncognitoCuePlacement::SidebarHeader;
    }
    if c.layout.custom_bar {
        return IncognitoCuePlacement::CustomBar;
    }
    if has_toolbar_row {
        return IncognitoCuePlacement::ToolbarLeadingPane;
    }
    IncognitoCuePlacement::FloatingOverlay
}

pub fn inline_incognito_pill(c: &Chrome, ink: ToolbarInk) -> AnyElement {
    div()
        .id("url-incognito")
        .a11y(crate::primitives::a11y::Role::Group, "Incognito")
        .debug_selector(|| "url-incognito".into())
        .flex_none()
        .flex()
        .mr(px(space::XS))
        .tooltip(crate::primitives::controls::tooltip(
            "Incognito".into(),
            c.p,
        ))
        .child(incognito_badge(c, ink.secondary))
        .into_any_element()
}

fn incognito_badge(c: &Chrome, ink: Hsla) -> crate::primitives::controls::Badge {
    crate::primitives::controls::Badge::new(crate::i18n::t("Incognito"), c.p)
        .size(crate::primitives::controls::BadgeSize::L)
        .tone(crate::primitives::controls::BadgeTone::Custom {
            fill: c.p.toolbar_hover,
            ink,
        })
        .icon(Icon::Incognito)
}

pub fn floating_incognito_overlay(c: &Chrome, card: Rect) -> Option<AnyElement> {
    if incognito_cue_placement(c) != IncognitoCuePlacement::FloatingOverlay {
        return None;
    }
    let trailing_edge = crate::window::caption_buttons::bar_trailing_edge(
        c.layout,
        crate::window::caption_buttons::platform(),
        card.w,
        10.0,
    );
    let right_inset = (c.layout.width - card.right()).max(0.0) + trailing_edge;
    Some(
        div()
            .id("arc-hidden-incognito")
            .a11y(crate::primitives::a11y::Role::Group, "Incognito")
            .debug_selector(|| "arc-hidden-incognito".into())
            .absolute()
            .top(px(card.y + c.layout.toolbar + 8.0))
            .right(px(right_inset))
            .flex()
            .tooltip(crate::primitives::controls::tooltip(
                "Incognito".into(),
                c.p,
            ))
            .child(crate::content::web_slot::page_hole(
                incognito_badge(c, c.p.text_secondary).corner(),
            ))
            .child(incognito_badge(c, c.p.text_secondary))
            .into_any_element(),
    )
}

pub fn toolbar_incognito_owner(c: &Chrome) -> Option<TabId> {
    let active = c.active?;
    let Some(split) = c.state.split_of(active.id.as_str()) else {
        return Some(active.id.clone());
    };
    let page = c.layout.page();
    let mut panes = crate::content::split_view::visible_pane_rects(c, split, page);
    panes.sort_by(|(_, a), (_, b)| a.y.total_cmp(&b.y).then_with(|| a.x.total_cmp(&b.x)));
    panes
        .iter()
        .find_map(|(id, _)| {
            let tab = c.state.tab(id.as_str())?;
            (!is_new_tab_page(Some(tab.as_ref()))).then(|| id.clone())
        })
        .or_else(|| panes.first().map(|(id, _)| id.clone()))
}

pub fn pane_owns_incognito(c: &Chrome, tab: Option<&Tab>, leading: bool) -> bool {
    if incognito_cue_placement(c) != IncognitoCuePlacement::ToolbarLeadingPane {
        return false;
    }
    match (tab, toolbar_incognito_owner(c)) {
        (Some(tab), Some(owner)) => owner == tab.id,
        _ => leading,
    }
}

pub fn shows_incognito_badge(c: &Chrome, owns_incognito: bool) -> bool {
    owns_incognito && incognito_cue_placement(c) == IncognitoCuePlacement::ToolbarLeadingPane
}

pub fn shows_incognito_badge_for_active(c: &Chrome) -> bool {
    pane_owns_incognito(c, c.active.map(|t| t.as_ref()), true)
}
