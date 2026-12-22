use ardia_state::tabs::Tab;
use ardia_state::windows::Popover;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, Styled, deferred, div,
    prelude::FluentBuilder,
};

use crate::HostCommand;
use crate::site::controls::{
    PanelPlace, hidden_elements_panel, site_button_place, site_controls_panel, zoom_panel,
};
use crate::site::model::SitePage;
use crate::site::parts::{
    HIDDEN_ELEMENTS_WIDTH, SETTING_HEIGHT, SITE_PANEL_WIDTH, ZOOM_BAR, ZOOM_WIDTH,
};
use crate::site::prompts::{PromptPlace, blocked_popups_prompt, page_prompts};
use crate::site::selection::selection_popover;
use crate::site::{PAGE_MARGIN, PageAnchor, SiteUi};
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;

pub const HIDDEN_ELEMENTS_POPOVER: &str = "hiddenElements";

pub fn page_anchor(c: &Chrome, page: Rect, sidebar_toggle: bool) -> PageAnchor {
    let has_toolbar = c.layout.toolbar > 0.0 && !c.layout.sidebar_shows_address();
    let row = ardia_theme::layout::toolbar::row(c.state.settings.compact_toolbar);
    let in_lower_row = page.y > c.layout.page().y + 0.5;
    PageAnchor {
        url_left: has_toolbar.then(|| match in_lower_row {
            true => row.field_left(false),
            false => c.layout.card.x + row.field_left(sidebar_toggle) - page.x,
        }),
        sidebar_right: c.layout.trailing,
    }
}

fn popover_page(c: &Chrome, page: Rect) -> Rect {
    if !c.layout.sidebar_shows_address() {
        return page;
    }
    beside_peek(page, c.layout.peek, c.layout.trailing)
}

pub fn beside_peek(page: Rect, peek: Option<Rect>, trailing: bool) -> Rect {
    let Some(peek) = peek.filter(|peek| peek.w > 0.0 && peek.h > 0.0) else {
        return page;
    };
    let beside = if trailing {
        let right = page.right().min(peek.x).max(page.x);
        Rect::new(page.x, page.y, right - page.x, page.h)
    } else {
        let left = page.x.max(peek.right()).min(page.right());
        Rect::new(left, page.y, page.right() - left, page.h)
    };
    if beside.w < WIDEST_PAGE_PANEL + 2.0 * ardia_theme::layout::panel::POPOVER_MARGIN {
        return page;
    }
    beside
}

const WIDEST_PAGE_PANEL: f32 = HIDDEN_ELEMENTS_WIDTH;

pub fn site_page_of(c: &Chrome, tab: &Tab) -> SitePage {
    c.host
        .site_page(&tab.id)
        .unwrap_or_else(|| SitePage::from_prompts(tab))
}

pub fn page_layer(
    c: &Chrome,
    ui: &SiteUi,
    page: Rect,
    tab: &Tab,
    sidebar_toggle: bool,
) -> Option<AnyElement> {
    let place = PromptPlace {
        page: popover_page(c, page),
        anchor: page_anchor(c, page, sidebar_toggle),
        toolbar_button: None,
        corner_plate: crate::window::caption_buttons::page_corner_plate(c.layout),
        new_tab_shown: crate::content::toolbar::is_new_tab_page(Some(tab)),
    };
    let panel_open = c.window.chrome.popover.as_ref().is_some_and(|popover| {
        *popover == Popover::SiteControls
            || matches!(popover, Popover::Custom(name) if name == HIDDEN_ELEMENTS_POPOVER)
    });
    if !panel_open {
        ui.note_panel_closed();
    }
    let data = site_page_of(c, tab);
    let prompts = page_prompts(c, ui, &place, tab, &data);
    let selection = selection_popover(c, &tab.id, tab.zoom, page, ui.selection_shown.as_ref());
    if prompts.is_none() && selection.is_none() {
        return None;
    }
    Some(
        div()
            .absolute()
            .size_full()
            .children(prompts)
            .children(selection)
            .into_any_element(),
    )
}

pub fn viewport_prompt_layer(
    c: &Chrome,
    ui: &SiteUi,
    viewport: Rect,
    tab: &Tab,
    new_tab_shown: bool,
) -> Option<AnyElement> {
    let place = PromptPlace {
        page: viewport,
        anchor: PageAnchor {
            url_left: None,
            sidebar_right: false,
        },
        toolbar_button: None,
        corner_plate: crate::window::caption_buttons::page_corner_plate(c.layout),
        new_tab_shown,
    };
    let data = site_page_of(c, tab);
    let prompts = page_prompts(c, ui, &place, tab, &data)?;
    Some(
        div()
            .absolute()
            .size_full()
            .debug_selector(|| "viewport-site-prompts".to_owned())
            .child(prompts)
            .into_any_element(),
    )
}

fn popover_place(
    c: &Chrome,
    page: Rect,
    popover: &Popover,
    sidebar_toggle: bool,
    toolbar_anchor: Option<Rect>,
) -> PromptPlace {
    let toolbar_button = toolbar_anchor.map(|anchor| {
        let margin = ardia_theme::layout::panel::POPOVER_MARGIN;
        let y = match popover {
            Popover::SiteControls => {
                let min_height = 3.0 * SETTING_HEIGHT + 2.0 * margin;
                anchor
                    .bottom()
                    .min((c.layout.height - min_height).max(margin))
            }
            Popover::BlockedPopups => {
                let min_height = 260.0 + 2.0 * margin;
                anchor
                    .bottom()
                    .min((c.layout.height - min_height).max(margin))
            }
            Popover::Zoom => {
                let min_height = crate::site::parts::ZOOM_BAR + 2.0 * margin;
                anchor
                    .bottom()
                    .min((c.layout.height - min_height).max(margin))
            }
            _ => anchor.bottom(),
        };
        (anchor.x + anchor.w / 2.0, y)
    });
    let mut page = popover_page(c, page);
    if toolbar_button.is_some() {
        page.x = 0.0;
        page.w = c.layout.width;
    }
    if *popover == Popover::SiteControls {
        page.w = page.w.max(SITE_PANEL_WIDTH + 2.0 * PAGE_MARGIN);
        page.x = page.x.min(c.layout.width - page.w);
        let min_height = 3.0 * SETTING_HEIGHT + 2.0 * ardia_theme::layout::panel::POPOVER_MARGIN;
        page.y = page.y.min(c.layout.height - min_height);
    }
    PromptPlace {
        page,
        anchor: page_anchor(c, c.layout.page(), sidebar_toggle),
        toolbar_button,
        corner_plate: crate::window::caption_buttons::page_corner_plate(c.layout),
        new_tab_shown: false,
    }
}

pub(crate) fn toolbar_button_anchor(c: &Chrome, popover: &Popover) -> Option<Rect> {
    let (tab, kind, anchor) = c.ui.toolbar_popover.as_ref()?;
    (!c.layout.sidebar_shows_address() && kind == popover && c.is_active(tab))
        .then(|| logical_anchor(anchor.bounds(c.window.id.as_str(), tab)))
}

fn logical_anchor(button: gpui::Bounds<gpui::Pixels>) -> Rect {
    let point = |value| crate::scale::points(value);
    Rect::new(
        point(button.left()),
        point(button.top()),
        point(button.size.width).max(1.0),
        point(button.size.height).max(1.0),
    )
}

pub fn native_site_anchor(c: &Chrome, page: Rect, sidebar_toggle: bool) -> Rect {
    const ARROW_INSET: f32 = 14.0;
    if let Some(anchor) = toolbar_button_anchor(c, &Popover::SiteControls) {
        return anchor;
    }
    let window = c.window.id.as_str();
    let measured = if c.layout.sidebar_shows_address() {
        crate::window::hover_hold::sidebar_site_button_bounds(window)
    } else {
        c.active
            .filter(|tab| c.state.split_of(tab.id.as_str()).is_none())
            .and_then(|tab| crate::window::hover_hold::single_site_button_bounds(window, &tab.id))
    };
    if let Some(button) = measured {
        return logical_anchor(button);
    }
    let place = popover_place(c, page, &Popover::SiteControls, sidebar_toggle, None);
    let at = site_button_place(&place, SITE_PANEL_WIDTH);
    let x = if at.from_right {
        at.left + SITE_PANEL_WIDTH - ARROW_INSET
    } else {
        at.left + ARROW_INSET
    };
    Rect::new(x, at.top, 1.0, 1.0)
}

pub fn native_site_wanted(
    c: &Chrome,
    ui: &SiteUi,
    tab: &Tab,
    page: Rect,
    sidebar_toggle: bool,
) -> crate::native_popover::Wanted {
    if ui.note_panel_open(&tab.id) {
        c.host.send(HostCommand::RefreshSitePanel(tab.id.clone()));
    }
    let data = c.host.site_panel(&tab.id);
    let spec = crate::site::spec::panel_spec(c, ui, tab, &data);
    crate::native_popover::site_wanted(c, &spec, native_site_anchor(c, page, sidebar_toggle))
}

pub fn zoom_rect(c: &Chrome, page: Rect, sidebar_toggle: bool) -> Rect {
    let place = popover_place(
        c,
        page,
        &Popover::Zoom,
        sidebar_toggle,
        toolbar_button_anchor(c, &Popover::Zoom),
    );
    let at = site_button_place(&place, ZOOM_WIDTH);
    Rect::new(
        at.left,
        at.top,
        ZOOM_WIDTH,
        ZOOM_BAR + 2.0 * crate::primitives::controls::POPOVER_BORDER,
    )
}

pub struct PopoverMotion {
    pub exit: f32,
    pub zoom_shift: f32,
    pub toolbar_anchor: Option<Rect>,
    pub open: bool,
}

pub fn popover_layer(
    c: &Chrome,
    ui: &SiteUi,
    page: Rect,
    tab: &Tab,
    popover: &Popover,
    sidebar_toggle: bool,
    PopoverMotion {
        exit,
        zoom_shift,
        toolbar_anchor,
        open,
    }: PopoverMotion,
) -> Option<AnyElement> {
    let place = popover_place(c, page, popover, sidebar_toggle, toolbar_anchor);
    let shift = if *popover == Popover::Zoom {
        zoom_shift
    } else {
        0.0
    };
    let at = |width: f32| {
        let placed = site_button_place(&place, width);
        PanelPlace {
            top: placed.top + shift,
            ..placed
        }
    };
    let origin = |width: f32| {
        let placed = at(width);
        (
            placed.left + if placed.from_right { width } else { 0.0 },
            placed.top,
            placed.from_right,
        )
    };
    let corner = match popover {
        Popover::SiteControls => Some(origin(SITE_PANEL_WIDTH)),
        Popover::Zoom => Some(origin(ZOOM_WIDTH)),
        Popover::Custom(name) if name == HIDDEN_ELEMENTS_POPOVER => {
            Some(origin(HIDDEN_ELEMENTS_WIDTH))
        }
        _ => None,
    };
    let element = match popover {
        Popover::SiteControls => {
            if open && ui.note_panel_open(&tab.id) {
                ui.controls_scroll.set_offset(Default::default());
                c.host.send(HostCommand::RefreshSitePanel(tab.id.clone()));
            }
            let data = c.host.site_panel(&tab.id);
            let place = at(SITE_PANEL_WIDTH);
            let height = c.layout.height - place.top - ardia_theme::layout::panel::POPOVER_MARGIN;
            div()
                .absolute()
                .left(crate::scale::px(place.left))
                .top(crate::scale::px(place.top))
                .child(site_controls_panel(c, ui, tab, &data, height))
                .into_any_element()
        }
        Popover::Zoom => {
            let tab = ui
                .zoom_target
                .as_ref()
                .filter(|id| c.state.tab_is_active_or_peek(c.window.id.as_str(), id))
                .and_then(|id| c.state.tab(id.as_str()))
                .map_or(tab, |tab| tab.as_ref());
            zoom_panel(c, ui, tab, at(ZOOM_WIDTH))
        }
        Popover::BlockedPopups => {
            let data = site_page_of(c, tab);
            blocked_popups_prompt(c, &place, &tab.id, &data.popups)?
        }
        Popover::Custom(name) if name == HIDDEN_ELEMENTS_POPOVER => {
            if open && ui.note_panel_open(&tab.id) {
                c.host.send(HostCommand::RefreshSitePanel(tab.id.clone()));
            }
            let data = c.host.site_panel(&tab.id);
            hidden_elements_panel(c, tab, &data, at(HIDDEN_ELEMENTS_WIDTH))
        }
        _ => return None,
    };
    let element = match corner {
        Some((x, y, from_right)) => panel_pose(c, element, (x, y), from_right, exit),
        None => element,
    };
    let element = if open {
        element
    } else {
        crate::primitives::presence::inert(element)
    };
    let owner = gpui::SharedString::from(format!("site-panel-owner:{}", tab.id.as_str()));
    let element = div().id(owner).absolute().inset_0().child(element);
    Some(deferred(element).with_priority(2).into_any_element())
}

pub fn fades_when_closed(popover: &Popover) -> bool {
    match popover {
        Popover::SiteControls | Popover::Zoom => true,
        Popover::Custom(name) => name == HIDDEN_ELEMENTS_POPOVER,
        _ => false,
    }
}

fn panel_pose(
    c: &Chrome,
    element: AnyElement,
    corner: (f32, f32),
    from_right: bool,
    progress: f32,
) -> AnyElement {
    let origin_x = if from_right {
        crate::primitives::appear::OriginX::Right
    } else {
        crate::primitives::appear::OriginX::Left
    };
    let pose = crate::primitives::appear::pose(
        crate::primitives::appear::Rise::popover(origin_x, false),
        progress,
        None,
    );
    let centre = (c.layout.width / 2.0, c.layout.height / 2.0);
    let shift = |at: f32, mid: f32| (1.0 - pose.scale) * (at - mid);
    gpui::div()
        .id("site-panel-pose")
        .absolute()
        .left(crate::scale::px(shift(corner.0, centre.0)))
        .top(crate::scale::px(shift(corner.1, centre.1) + pose.dy))
        .size_full()
        .when(progress < 1.0, |this| {
            this.opacity_group().opacity(pose.opacity).scale(pose.scale)
        })
        .child(element)
        .into_any_element()
}

pub fn closes_on_outside_press(popover: &Popover, zoom_bubble: bool) -> bool {
    match popover {
        Popover::SiteControls | Popover::BlockedPopups => true,
        Popover::Zoom => !zoom_bubble,
        Popover::Custom(name) => name == HIDDEN_ELEMENTS_POPOVER,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_panels_open_beside_a_peeking_sidebar_like_the_old_app() {
        let page = Rect::new(0.0, 0.0, 1360.0, 860.0);
        assert_eq!(beside_peek(page, None, false), page);
        let peek = Rect::new(8.0, 8.0, 190.0, 844.0);
        let beside = beside_peek(page, Some(peek), false);
        assert_eq!((beside.x, beside.w), (198.0, 1162.0));
        let trailing = Rect::new(1162.0, 8.0, 190.0, 844.0);
        let beside = beside_peek(page, Some(trailing), true);
        assert_eq!((beside.x, beside.w), (0.0, 1162.0));
        let docked_page = Rect::new(200.0, 0.0, 1160.0, 860.0);
        assert_eq!(beside_peek(docked_page, Some(peek), false), docked_page);
    }

    #[test]
    fn a_window_too_narrow_beside_the_peek_keeps_the_panels_inside_it() {
        let narrow = Rect::new(0.0, 0.0, 500.0, 700.0);
        let peek = Rect::new(9.0, 9.0, 190.0, 682.0);
        let placed = beside_peek(narrow, Some(peek), false);
        assert_eq!(placed, narrow);
        assert!(
            placed.right() - placed.x
                >= HIDDEN_ELEMENTS_WIDTH + 2.0 * ardia_theme::layout::panel::POPOVER_MARGIN
        );
    }
}
