use super::*;
use crate::chrome_slots::{SlotId, compose, shown_for, shown_in};

pub fn sidebar_body(c: &Chrome, window: &Window) -> AnyElement {
    compose(SlotId::SidebarRoot, c.window.id.as_str(), None, || {
        native_sidebar_body(c, window)
    })
}

pub(super) fn header(c: &Chrome) -> AnyElement {
    compose(SlotId::SidebarHeader, c.window.id.as_str(), None, || {
        super::header::header(c)
    })
}

pub(super) fn page_requires_live_render(window: &str) -> bool {
    tile_transition::in_motion(window)
        || pinned_grid::glide::in_motion(window)
        || [
            SlotId::SidebarTabRow,
            SlotId::SidebarGroupRow,
            SlotId::SidebarTabs,
            SlotId::SidebarPinned,
            SlotId::ComponentButton,
        ]
        .into_iter()
        .any(|slot| crate::chrome_slots::inspection::inspecting(slot) || shown_in(slot, window))
}

pub(super) fn tiles_shown(c: &Chrome, profile: &ProfileId, empty: bool) -> bool {
    if empty {
        tile_transition::grid_emptied(c, profile.as_str());
    }
    !empty || has_pinned(c, profile)
}

pub(super) fn has_pinned(c: &Chrome, profile: &ProfileId) -> bool {
    shown_for(
        SlotId::SidebarPinned,
        c.window.id.as_str(),
        Some(profile.as_str()),
    )
}

pub(super) fn tile_grid(
    c: &Chrome,
    profile: &ProfileId,
    inner: f32,
    place: drag::GridPlace,
) -> AnyElement {
    compose(
        SlotId::SidebarPinned,
        c.window.id.as_str(),
        Some(profile.as_str()),
        || {
            if c.sections.tiles.is_empty() {
                tile_transition::grid_emptied(c, profile.as_str());
                div().into_any_element()
            } else {
                pinned_grid::pinned_grid(c, profile, &c.sections.tiles, inner, place)
            }
        },
    )
}

pub(super) fn rows(
    c: &Chrome,
    sections: &model::Sections,
    profile: &ProfileId,
    inline_new_tab: bool,
    tiles_above: Option<bool>,
    list: (&str, &gpui::ScrollHandle),
    viewport_hint: f32,
) -> AnyElement {
    compose(
        SlotId::SidebarTabs,
        c.window.id.as_str(),
        Some(profile.as_str()),
        || {
            native_rows(
                c,
                sections,
                profile,
                inline_new_tab,
                tiles_above,
                list,
                viewport_hint,
            )
        },
    )
}

pub(super) fn layout(
    c: &Chrome,
    gpui_window: &Window,
    position: f32,
    index: Option<usize>,
    page_height: f32,
    arc: bool,
) -> AnyElement {
    use crate::chrome_slots::{Portal, native_slot};
    let window = c.window.id.as_str();
    let bottom = footer(c, position);
    let region = || {
        gpui::StyleRefinement::default()
            .relative()
            .flex()
            .flex_col()
    };
    let fixed = |name: &'static str| native_slot(Some(name.into())).styled(region().flex_none());
    let stock = || {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(fixed("sidebar.header"))
            .when(arc, |this| this.child(fixed("sidebar.field")))
            .child(native_slot(Some("sidebar.pages".into())).styled(region().flex_1().min_h_0()))
            .when(bottom.is_some(), |this| this.child(fixed("sidebar.footer")))
            .into_any_element()
    };
    let mut portal = Portal::new(compose(SlotId::SidebarLayout, window, None, stock))
        .named("sidebar.header", header(c))
        .named(
            "sidebar.pages",
            pages(c, gpui_window, position, index, page_height),
        );
    if arc {
        portal = portal.named("sidebar.field", address_field(c));
    }
    if let Some(bottom) = bottom {
        portal = portal.named("sidebar.footer", bottom);
    }
    portal.into_any_element()
}

fn native_sidebar_body(c: &Chrome, window: &Window) -> AnyElement {
    let now = crate::sidebar::motion_clock::now();
    let arc = c.layout.sidebar_field;
    let index = paging_index(c);
    let window_key = c.window.id.as_str().to_owned();
    let (position, pager_moving) = with_pager(&window_key, |pager| {
        let position = pager.sync(&c.window.profile_id, index, now);
        (position, pager.animating())
    });
    let field = if arc {
        ARC_FIELD_ROW + ARC_FIELD_GAP
    } else {
        0.0
    };
    let page_height = (c.layout.height - c.layout.header - field - footer_height(c)).max(0.0);
    let frames = Frames::for_motion(
        pager_moving || tile_transition::in_motion(&window_key),
        footer_moving(&window_key, now),
    );
    let swipe: SwipeHandler = std::rc::Rc::new(swipe_handler(c, c.layout.sidebar_width, index));
    let surface = c;
    let ink = c.ink();
    let c = &ink;
    mouse_buttons::switch_profiles(div().id("sidebar-body"), c)
        .size_full()
        .flex()
        .flex_col()
        .px(px(sidebar::INSET))
        .text_color(c.p.text)
        .on_scroll({
            let swipe = swipe.clone();
            move |event, window, cx| swipe(event, window, cx)
        })
        .can_drop({
            let key = window_key.clone();
            move |_, _, _| drag::live_drag(&key).is_some()
        })
        .on_drop({
            let drops = drag::DropContext::new(c);
            move |dropped: &crate::window::chrome::TabDrag, window, cx| {
                drops.drop(dropped, window, cx)
            }
        })
        .child(list_motion::pass_probe(&window_key))
        .child(stray_gestures(window_key, swipe))
        .map(|this| {
            if shown_in(SlotId::SidebarLayout, c.window.id.as_str())
                || crate::chrome_slots::inspection::inspecting(SlotId::SidebarLayout)
            {
                this.child(slots::layout(c, window, position, index, page_height, arc))
            } else {
                this.child(header(c))
                    .when(arc, |this| this.child(address_field(c)))
                    .child(pages(c, window, position, index, page_height))
                    .children(footer(c, position))
            }
        })
        .child(frames)
        .child(folders::folder_panel(
            surface,
            &surface.sections.tiles,
            surface.layout.first_row_top,
        ))
        .children(drag::pin_slot_overlay(surface))
        .into_any_element()
}

pub(super) fn can_anchor_pins(c: &Chrome, first: &ProfileId, second: &ProfileId) -> bool {
    pinned_shown()
        && ardia_state::pin_share::top_apps_shared(c.state, first, second)
        && !has_pinned(c, first)
        && !has_pinned(c, second)
}

#[gpui::test]
fn picking_requires_live_sidebar_rows_without_plugins(cx: &mut gpui::TestAppContext) {
    use crate::chrome_slots::inspection;
    cx.update(|cx| {
        assert!(!page_requires_live_render("window"));
        inspection::change(
            inspection::Inspection {
                picking: true,
                ..Default::default()
            },
            cx,
        );
        assert!(page_requires_live_render("window"));
        inspection::reset(cx);
        assert!(!page_requires_live_render("window"));
    });
}
