mod mosaic;
pub use mosaic::folder_mosaic;
pub(crate) use mosaic::mosaic;
pub(super) use mosaic::mosaic_cell;

use crate::primitives::controls::TabControl;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use ardia_state::model::{TabPin, TileFolder};
use ardia_state::tabs::Tab;
use ardia_state::{TabId, WindowId};
use ardia_theme::layout::sidebar;
use gpui::{
    AnyElement, App, FontWeight, IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels,
    Point, RenderOnce, SharedString, Styled, Window, div, prelude::*,
};

use crate::msg::Msg;
use crate::primitives::fade_label::fade_label;
use crate::primitives::icons::{Icon, icon};
use crate::primitives::tokens::{radius, space, type_size};
use crate::scale::{points, px};
use crate::sidebar::drag_motion::{ROOM_OMEGA, Slide};
use crate::sidebar::motion_clock;
use crate::sidebar::pinned_grid::DeviceScale;
use crate::sidebar::tab_row::row_id;
use crate::sidebar::{member_icon, row_look};
use crate::window::chrome::Chrome;

pub const PANEL_GAP: f32 = ardia_theme::tokens::space::S;
pub const PANEL_PAD: f32 = ardia_theme::tokens::space::S;
pub const MOSAIC_CELL: f32 = 14.0;
pub const MOSAIC_MAX: usize = 4;
pub const BADGE_INSET: (f32, f32) = (5.0, 4.0);
pub const BADGE_BOX: (f32, f32) = (14.0, 12.0);
pub const BADGE_GLYPH: f32 = 9.5;
pub const PANEL_FROM_SCALE: f32 = 0.92;
pub const PANEL_LABEL: f32 = 26.0;

pub fn panel_fit(sidebar_height: f32, top: f32) -> (f32, f32) {
    let least = 2.0 * PANEL_PAD + PANEL_LABEL + sidebar::row_height();
    let room = sidebar_height - top - PANEL_GAP;
    if room >= least {
        return (top, room);
    }
    let lifted = (sidebar_height - PANEL_GAP - least).max(PANEL_GAP).min(top);
    (lifted, (sidebar_height - lifted - PANEL_GAP).max(0.0))
}

pub fn panel_scroll_key(window: &WindowId) -> String {
    format!("{}:folder-panel", window.as_str())
}

#[derive(Clone, Debug)]
pub enum TileCell {
    Tab(Arc<Tab>),
    Folder {
        folder: TileFolder,
        members: FolderMembers,
    },
}

pub type FolderMembers = std::rc::Rc<Vec<Arc<Tab>>>;

pub(super) fn folder_ghost(
    c: &Chrome,
    ghost: &mut crate::sidebar::drag::Ghost,
    folder: &TileFolder,
    members: &[Arc<Tab>],
) -> Vec<TabId> {
    ghost.title = SharedString::from(folder_label(folder));
    ghost.art = Some(crate::sidebar::drag::GhostArt::Mosaic {
        scale: DeviceScale::of(c),
        rows: mosaic_rows(members)
            .into_iter()
            .map(|row| row.iter().map(|t| c.tile_favicon(t)).collect())
            .collect(),
    });
    members.iter().map(|tab| tab.id.clone()).collect()
}

impl TileCell {
    pub fn key(&self) -> String {
        match self {
            TileCell::Tab(tab) => tab.id.to_string(),
            TileCell::Folder { folder, .. } => format!("folder:{}", folder.id),
        }
    }
}

pub fn folder_label(folder: &TileFolder) -> String {
    folder_name(&folder.name)
}

pub(crate) fn folder_name(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        "Folder".to_owned()
    } else {
        name.to_owned()
    }
}

pub fn plural_tabs(count: usize) -> String {
    if count == 1 {
        "1 tab".to_owned()
    } else {
        format!("{count} tabs")
    }
}

pub fn tile_cells(tiles: &[Arc<Tab>]) -> Vec<TileCell> {
    let mut out: Vec<TileCell> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for tab in tiles {
        match tab.pin.as_ref().and_then(TabPin::folder) {
            None => out.push(TileCell::Tab(Arc::clone(tab))),
            Some(folder) => match at.get(&folder.id) {
                Some(index) => {
                    if let TileCell::Folder { members, .. } = &mut out[*index] {
                        std::rc::Rc::make_mut(members).push(Arc::clone(tab));
                    }
                }
                None => {
                    at.insert(folder.id.clone(), out.len());
                    out.push(TileCell::Folder {
                        folder: folder.clone(),
                        members: std::rc::Rc::new(vec![Arc::clone(tab)]),
                    });
                }
            },
        }
    }
    out
}

pub fn cell_count(tiles: &[Arc<Tab>]) -> usize {
    let mut folders: HashSet<&str> = HashSet::new();
    tiles
        .iter()
        .filter(|tab| match tab.pin.as_ref().and_then(TabPin::folder) {
            None => true,
            Some(folder) => folders.insert(folder.id.as_str()),
        })
        .count()
}

pub fn mosaic_rows<T>(members: &[T]) -> Vec<&[T]> {
    let shown = &members[..members.len().min(MOSAIC_MAX)];
    if shown.len() > 2 {
        vec![&shown[..2], &shown[2..]]
    } else {
        vec![shown]
    }
}

pub fn shown_folder_tab(c: &Chrome, members: &[Arc<Tab>]) -> Option<Arc<Tab>> {
    let active = c.active?;
    members.iter().find(|t| t.id == active.id).cloned()
}

pub fn folder_badge(color: gpui::Hsla) -> AnyElement {
    div()
        .debug_selector(|| "folder-badge".into())
        .absolute()
        .right(px(BADGE_INSET.0))
        .bottom(px(BADGE_INSET.1))
        .w(px(BADGE_BOX.0))
        .h(px(BADGE_BOX.1))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(Icon::Folder, BADGE_GLYPH, color))
        .into_any_element()
}

#[derive(Clone, Debug, PartialEq)]
struct OpenFolder {
    window: WindowId,
    folder: String,
    active: Option<TabId>,
    since: Instant,
}

#[derive(Clone, Debug, PartialEq)]
struct PressedAway {
    window: WindowId,
    folder: String,
    at: Point<Pixels>,
}

#[derive(Default)]
struct FolderPanelUi {
    open: Option<OpenFolder>,
    pressed_away: Option<PressedAway>,
}

thread_local! {
    static PANEL: RefCell<FolderPanelUi> = RefCell::new(FolderPanelUi::default());
}

fn with_panel<R>(f: impl FnOnce(&mut FolderPanelUi) -> R) -> R {
    PANEL.with(|cell| f(&mut cell.borrow_mut()))
}

pub fn toggle_folder_panel(window: WindowId, folder: String, active: Option<TabId>) -> bool {
    with_panel(|ui| {
        let same = ui
            .open
            .as_ref()
            .is_some_and(|open| open.window == window && open.folder == folder);
        if !same {
            crate::sidebar::scroll_edge::handle(&panel_scroll_key(&window))
                .set_offset(Point::default());
        }
        ui.open = (!same).then(|| OpenFolder {
            window,
            folder,
            active,
            since: motion_clock::now(),
        });
        !same
    })
}

pub fn close_folder_panel() {
    with_panel(|ui| ui.open = None);
}

pub(crate) fn forget_window(window: &WindowId) {
    close_folder_panel_in(window);
    with_panel(|ui| {
        if ui
            .pressed_away
            .as_ref()
            .is_some_and(|pressed| &pressed.window == window)
        {
            ui.pressed_away = None;
        }
    });
}

#[cfg(test)]
pub(crate) fn kept_for(window: &WindowId) -> Vec<(&'static str, usize)> {
    with_panel(|ui| {
        vec![
            (
                "folders::PANEL.open",
                usize::from(ui.open.as_ref().is_some_and(|open| &open.window == window)),
            ),
            (
                "folders::PANEL.pressed_away",
                usize::from(
                    ui.pressed_away
                        .as_ref()
                        .is_some_and(|pressed| &pressed.window == window),
                ),
            ),
        ]
    })
}

pub fn close_folder_panel_in(window: &WindowId) -> bool {
    with_panel(|ui| {
        let open = ui.open.as_ref().is_some_and(|open| &open.window == window);
        if open {
            ui.open = None;
        }
        open
    })
}

pub fn folder_open(window: &WindowId, folder: &str) -> bool {
    with_panel(|ui| {
        ui.open
            .as_ref()
            .is_some_and(|open| &open.window == window && open.folder == folder)
    })
}

fn close_by_press(window: &WindowId, at: Point<Pixels>) {
    with_panel(|ui| {
        if let Some(open) = ui.open.take().filter(|open| &open.window == window) {
            ui.pressed_away = Some(PressedAway {
                window: open.window,
                folder: open.folder,
                at,
            });
        }
    });
}

fn closed_by_press(window: &WindowId, folder: &str, at: Point<Pixels>) -> bool {
    with_panel(|ui| {
        ui.pressed_away
            .take()
            .is_some_and(|away| &away.window == window && away.folder == folder && away.at == at)
    })
}

pub fn panel_shown(since: Instant, now: Instant) -> f32 {
    Slide {
        from: 0.0,
        to: 1.0,
        since,
        omega: ROOM_OMEGA,
    }
    .value(now)
}

pub type FolderPress = std::rc::Rc<dyn Fn(&MouseDownEvent, &mut Window, &mut App)>;

pub fn folder_press(
    c: &Chrome,
    folder: &TileFolder,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let window = c.window.id.clone();
    let key = c.window.id.as_str().to_owned();
    let folder = folder.id.clone();
    let active = c.window.active_tab().cloned();
    let redraw = crate::window::panes::redraw_here();
    move |event, window_handle, cx| {
        crate::sidebar::hover_card::dismiss(&key, window_handle, cx);
        if !closed_by_press(&window, &folder, event.position)
            && toggle_folder_panel(window.clone(), folder.clone(), active.clone())
        {
            ardia_telemetry::counts::count("top_app_folders_opened");
        }
        redraw.run(window_handle, cx);
    }
}

pub fn folder_hover_key(folder: &str) -> String {
    format!("folder:{folder}")
}

fn member_row(c: &Chrome, tab: &Arc<Tab>) -> AnyElement {
    let p = *c.p;
    let active = c.is_active(&tab.id);
    let hover_key = c.window.id.as_str().to_owned();
    let hover_item = format!("folder-member:{}", tab.id.as_str());
    let hovered = row_look::is_hovered(&hover_key, &hover_item);
    let marks = row_look::shown_marks(c.state, tab, active, hovered);
    let redraw = crate::window::panes::redraw_here();
    let emit = c.emit.clone();
    let menu_emit = c.emit.clone();
    let id = tab.id.clone();
    let menu_id = tab.id.clone();
    let member = TabControl::action(
        row_id("folder-member", tab.id.as_str()),
        crate::sidebar::tab_row::shown_title(c, tab),
        sidebar::row_height(),
        member_radius(),
    );
    member
        .aria_selected(active)
        .debug_selector({
            let id = tab.id.clone();
            move || format!("folder-member:{}", id.as_str())
        })
        .flex_none()
        .map(|this| {
            TabControl::content_inset(this, sidebar::ROW_CONTENT_LEFT, sidebar::ROW_CONTENT_LEFT)
        })
        .gap(px(sidebar::DIA_ROW_TITLE_GAP))
        .map(|this| TabControl::selected_fill(this, active, &p))
        .when(!active, |this| TabControl::interactive(this, &p))
        .on_hover(move |hovered, window, cx| {
            row_look::set_hovered(&hover_key, &hover_item, *hovered, redraw, window, cx)
        })
        .on_click(move |_, window, cx| {
            close_folder_panel();
            emit.send(
                Msg::PickTab {
                    tab: id.clone(),
                    toggle: false,
                    range: false,
                },
                window,
                cx,
            );
        })
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            menu_emit.send(
                Msg::Menu(Some((
                    crate::msg::MenuTarget::Tab(menu_id.clone()),
                    event.position,
                ))),
                window,
                cx,
            );
        })
        .child(
            div()
                .debug_selector({
                    let id = tab.id.clone();
                    move || format!("folder-member-icon:{}", id.as_str())
                })
                .child(member_icon::member_icon(
                    c,
                    tab,
                    marks,
                    c.look.icon_points(sidebar::ROW_FAVICON),
                )),
        )
        .child(fade_label(
            crate::window::chrome::tab_title(tab),
            marks.title_ink(if active { p.text } else { p.text_tab }),
            c.points(type_size::body()),
        ))
        .into_any_element()
}

fn member_radius() -> f32 {
    row_look::chrome_radius().max(ardia_theme::tokens::concentric(radius::card(), PANEL_PAD))
}

fn panel_body(
    c: &Chrome,
    folder: &TileFolder,
    members: &[Arc<Tab>],
    width: f32,
) -> crate::primitives::controls::PagePanel {
    let p = *c.p;
    let menu_emit = c.emit.clone();
    let menu_folder = folder.id.clone();
    let handle = crate::sidebar::scroll_edge::handle(&panel_scroll_key(&c.window.id));
    p.popover_panel(
        SharedString::from(format!("folder-panel-body:{}", folder.id)),
        radius::card(),
    )
    .w(px(width))
    .p(px(PANEL_PAD))
    .flex()
    .flex_col()
    .child(
        div()
            .id("folder-panel-label")
            .flex_none()
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                menu_emit.send(
                    Msg::Menu(Some((
                        crate::msg::MenuTarget::TileFolderActions(menu_folder.clone()),
                        event.position,
                    ))),
                    window,
                    cx,
                );
            })
            .px(px(space::S))
            .pt(px(space::XXS))
            .pb(px(space::S))
            .text_size(px(c.points(type_size::caption())))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.text_secondary)
            .truncate()
            .child(format!(
                "{} \u{00B7} {}",
                folder_label(folder),
                plural_tabs(members.len())
            )),
    )
    .child(
        div()
            .id("folder-panel-members")
            .debug_selector(|| "folder-panel-members".into())
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(sidebar::row_gap()))
            .overflow_y_scroll()
            .track_scroll(&handle)
            .children(members.iter().map(|tab| member_row(c, tab))),
    )
}

pub fn panel_top(index: usize, count: usize, inner: f32, balanced: bool, grid_top: f32) -> f32 {
    let (columns, _) = crate::sidebar::pinned_grid::pin_grid(count, inner, balanced);
    let row = index / columns.max(1);
    grid_top
        + (row + 1) as f32 * sidebar::pinned_tile_height()
        + row as f32 * sidebar::PINNED_TILE_GAP
        + PANEL_GAP
}

#[derive(IntoElement)]
pub struct FolderPanelSlot {
    window: WindowId,
    active: Option<TabId>,
    panels: Vec<(String, f32, crate::primitives::controls::PagePanel)>,
    insets: (f32, f32),
    away: Vec<String>,
    left: f32,
}

pub fn folder_panel(c: &Chrome, tiles: &[Arc<Tab>], grid_top: f32) -> FolderPanelSlot {
    let inner = (c.layout.sidebar_width - 2.0 * sidebar::INSET).max(0.0);
    let insets = c
        .layout
        .sidebar
        .or(c.layout.peek)
        .map_or((0.0, 0.0), |rect| {
            (rect.y, (c.layout.height - rect.bottom()).max(0.0))
        });
    let cells = tile_cells(tiles);
    let count = cells.len();
    let mut away = Vec::new();
    let panels = cells
        .iter()
        .enumerate()
        .filter_map(|(index, cell)| match cell {
            TileCell::Folder { folder, members } => {
                if members
                    .first()
                    .is_some_and(|lead| crate::sidebar::drag::is_dragged(c, &lead.id))
                {
                    away.push(folder.id.clone());
                }
                Some((
                    folder.id.clone(),
                    panel_top(
                        index,
                        count,
                        inner,
                        c.state.settings.balanced_top_apps,
                        grid_top,
                    ),
                    panel_body(c, folder, members, inner),
                ))
            }
            TileCell::Tab(_) => None,
        })
        .collect();
    FolderPanelSlot {
        window: c.window.id.clone(),
        active: c.window.active_tab().cloned(),
        panels,
        insets,
        away,
        left: sidebar::INSET,
    }
}

impl RenderOnce for FolderPanelSlot {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let shown = with_panel(|ui| {
            if let Some(open) = &ui.open
                && open.window == self.window
                && (open.active != self.active
                    || self.away.contains(&open.folder)
                    || !self.panels.iter().any(|(id, _, _)| *id == open.folder))
            {
                ui.open = None;
            }
            ui.open.clone().filter(|open| open.window == self.window)
        });
        let left = self.left;
        let (top_inset, bottom_inset) = self.insets;
        let redraw = crate::window::panes::redraw_here();
        let window_id = self.window.clone();
        let now = motion_clock::now();
        div()
            .absolute()
            .top_0()
            .left_0()
            .children(shown.and_then(|open| {
                let progress = panel_shown(open.since, now);
                self.panels
                    .into_iter()
                    .find(|(id, _, _)| *id == open.folder)
                    .map(|(_, top, body)| {
                        let height =
                            (points(window.bounds().size.height) - top_inset - bottom_inset)
                                .max(0.0);
                        let (top, cap) = panel_fit(height, top);
                        div()
                            .id("folder-panel")
                            .debug_selector(|| "folder-panel".into())
                            .absolute()
                            .left(px(left))
                            .top(px(top))
                            .occlude()
                            .opacity(progress)
                            .scale(PANEL_FROM_SCALE + (1.0 - PANEL_FROM_SCALE) * progress)
                            .on_mouse_down_out(move |event, window, cx| {
                                close_by_press(&window_id, event.position);
                                redraw.run(window, cx);
                            })
                            .child(body.max_h(px(cap)))
                            .when(progress < 1.0, |this| {
                                this.child(crate::sidebar::tab_row::frame_pump())
                            })
                    })
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::{ProfileId, WindowId};

    fn tile(id: &str, folder: Option<&str>) -> Arc<Tab> {
        let mut tab = Tab::new(
            TabId::new(id),
            WindowId::new("w"),
            ProfileId::default_profile(),
            "https://a.test/",
            0,
        );
        tab.pin = Some(TabPin::Tile {
            folder: folder.map(|f| TileFolder {
                id: f.into(),
                name: String::new(),
                renamed_at: None,
            }),
        });
        Arc::new(tab)
    }

    #[test]
    fn the_dock_counts_a_folder_as_one_cell() {
        let tiles = [
            tile("a", None),
            tile("b", Some("f")),
            tile("c", Some("f")),
            tile("d", Some("f")),
            tile("e", Some("g")),
        ];
        assert_eq!(cell_count(&tiles), tile_cells(&tiles).len());
        assert_eq!(cell_count(&tiles), 3);
    }

    #[test]
    fn folder_members_share_one_cell_where_the_first_sits() {
        let cells = tile_cells(&[
            tile("a", None),
            tile("b", Some("f")),
            tile("c", None),
            tile("d", Some("f")),
        ]);
        assert_eq!(cells.len(), 3);
        assert_eq!(cells[1].key(), "folder:f");
        match &cells[1] {
            TileCell::Folder { members, folder } => {
                assert_eq!(members.len(), 2);
                assert_eq!(folder_label(folder), "Folder");
            }
            TileCell::Tab(_) => panic!("expected a folder"),
        }
    }

    #[test]
    fn two_mosaic_rows_fit_inside_the_open_folder_border() {
        for pinned_height in 28..=72 {
            for size in ardia_theme::SidebarTextSize::all() {
                let metrics = ardia_theme::theme_look::LookMetrics {
                    row_height: sidebar::ROW_HEIGHT,
                    row_gap: sidebar::ROW_GAP,
                    pinned_height: pinned_height as f32,
                };
                let height = sidebar::RowMetrics::of_with(Some(metrics), false, size).pinned_height;
                for backing in [1.0, 2.0, 3.0] {
                    for percent in (80..=150).step_by(5) {
                        let scale = DeviceScale {
                            interface: percent as f32 / 100.0,
                            backing,
                        };
                        let cell = scale.drawn_pixels(mosaic_cell(height, scale));
                        let border = scale.drawn_pixels(1.0).max(1.0);
                        let available = scale.drawn_pixels(height) - 2.0 * border;
                        assert_eq!(
                            cell,
                            scale
                                .drawn_pixels(MOSAIC_CELL)
                                .min((available / 2.0).floor()),
                            "{height} {scale:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_mosaic_shows_four_icons_in_two_rows() {
        let members: Vec<Arc<Tab>> = (0..6).map(|i| tile(&i.to_string(), Some("f"))).collect();
        let rows = mosaic_rows(&members);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].len() + rows[1].len(), 4);
        assert_eq!(mosaic_rows(&members[..2]).len(), 1);
        assert_eq!(plural_tabs(1), "1 tab");
        assert_eq!(plural_tabs(3), "3 tabs");
    }

    #[test]
    fn a_tall_panel_ends_above_the_sidebar_bottom_with_its_top_gap() {
        let top = panel_top(0, 5, 172.0, false, 100.0);
        assert_eq!(panel_fit(800.0, top), (top, 800.0 - top - PANEL_GAP));
        let (kept, cap) = panel_fit(500.0, top);
        assert_eq!((kept, cap + top + PANEL_GAP), (top, 500.0));
        let least = 2.0 * PANEL_PAD + PANEL_LABEL + sidebar::row_height();
        for height in [
            top + PANEL_GAP + least - 1.0,
            500.0 - 20.0,
            top + 14.0,
            least,
            40.0,
        ] {
            let (lifted, cap) = panel_fit(height, top);
            assert!(
                lifted <= top,
                "a panel is only ever lifted, never pushed down"
            );
            assert!(
                lifted >= PANEL_GAP.min(top),
                "it stays below the sidebar's top"
            );
            assert!(
                lifted + cap + PANEL_GAP <= height + 0.01,
                "at {height} pt the panel ends inside the sidebar"
            );
            if height >= least + 2.0 * PANEL_GAP {
                assert!(cap >= least - 0.01, "at {height} pt it still shows a row");
            }
        }
        assert_eq!(
            panel_scroll_key(&WindowId::new("w")),
            "w:folder-panel".to_owned()
        );
        assert!(crate::window::forget::owns(
            &panel_scroll_key(&WindowId::new("w")),
            "w"
        ));
    }

    #[test]
    fn the_panel_opens_under_its_tile_row() {
        let first_row = panel_top(0, 5, 172.0, false, 100.0);
        let second_row = panel_top(4, 5, 172.0, false, 100.0);
        assert_eq!(first_row, 100.0 + sidebar::pinned_tile_height() + PANEL_GAP);
        assert!(second_row > first_row);
    }

    #[test]
    fn a_balanced_grid_opens_the_panel_under_the_row_its_folder_sits_in() {
        let pitch = sidebar::pinned_tile_height() + sidebar::PINNED_TILE_GAP;
        let spread = panel_top(3, 5, 400.0, false, 100.0);
        let balanced = panel_top(3, 5, 400.0, true, 100.0);
        assert_eq!(spread, 100.0 + sidebar::pinned_tile_height() + PANEL_GAP);
        assert_eq!(balanced, spread + pitch);
        assert_eq!(panel_top(2, 5, 400.0, true, 100.0), spread);
    }
}
