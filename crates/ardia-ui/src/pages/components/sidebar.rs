use super::*;
use crate::host::PendingUpdate;
use crate::msg::Emit;
use crate::primitives::a11y::Accessible;
use crate::primitives::favicon::Favicon;
use crate::primitives::text_input::TextInput;
use crate::primitives::unread::{tile_unread, unread_count};
use crate::scale::points;
use crate::sidebar::selected_pill::{self, Side};
use crate::sidebar::{
    folders, group_list, hover_card, peek_backdrop, pinned_grid, row_look, tab_row, update_button,
};
use crate::window::chrome::{CardPage, ChromeUi, TabHoverCard};
use ardia_state::groups::GroupColor;
use ardia_state::settings::{FolderStyle, SelectedTopApp};
use ardia_state::unread::Unread;
use ardia_state::windows::{BrowserWindow, WindowKind};
use ardia_theme::IconTheme;
use gpui::{AnyElement, Entity};
use std::sync::Arc;

struct UpdatePreview {
    state: Arc<ardia_state::BrowserState>,
    window: Arc<BrowserWindow>,
    input: Entity<TextInput>,
    host: Arc<crate::MockUiHost>,
}

#[derive(Default)]
struct UpdateDemo {
    stage: usize,
    compact: bool,
    preview: Option<Box<UpdatePreview>>,
}

#[derive(Default)]
pub(super) struct SidebarState {
    direction: [bool; 2],
    pins: [bool; 3],
    marks: [bool; 3],
    video: bool,
    split: bool,
    returned: bool,
    folder: usize,
    tile: Option<usize>,
    update: UpdateDemo,
}

#[derive(Clone, Copy)]
enum Action {
    Pin,
    Bookmark,
    Split,
    Pip,
    Reset,
}

impl SidebarState {
    pub(super) fn pinned(&self, index: usize) -> bool {
        self.pins[index] ^ (index == 2)
    }

    fn marked(&self, index: usize) -> bool {
        self.marks[index] ^ (index == 2)
    }

    pub(super) fn toggle_pin(&mut self, index: usize) {
        self.pins[index] ^= true;
    }

    fn toggle_bookmark(&mut self, index: usize) {
        self.marks[index] ^= true;
    }

    fn action(
        &self,
        index: usize,
        action: Action,
        look: &Look,
        cx: &Context<Gallery>,
    ) -> AnyElement {
        let (label, glyph, active) = match action {
            Action::Pin if self.pinned(index) => ("Unpin", Icon::PinSlash, false),
            Action::Pin => ("Pin", Icon::Pin, false),
            Action::Bookmark if self.marked(index) => ("Bookmark", Icon::BookmarkFill, true),
            Action::Bookmark => ("Bookmark", Icon::Bookmark, false),
            Action::Split => ("Split", Icon::Split, self.split),
            Action::Pip if self.video => ("Exit PiP", Icon::PictureInPicture, false),
            Action::Pip => ("PiP", Icon::PictureInPicture, false),
            Action::Reset => ("Reset", Icon::Undo, false),
        };
        let p = &look.p;
        let name = match index {
            0 => format!("{label} example"),
            1 => format!("{label} video example"),
            _ => format!("{label} pinned example"),
        };
        let tile = hover_card::action_face((label, index), p, label)
            .icon(glyph)
            .selected(active)
            .accessible_name(name)
            .on_click(cx.listener(move |this, _, _, cx| {
                let state = &mut this.sidebar;
                match action {
                    Action::Pin => state.toggle_pin(index),
                    Action::Bookmark => state.toggle_bookmark(index),
                    Action::Split => state.split ^= true,
                    Action::Pip => state.video ^= true,
                    Action::Reset => state.returned = true,
                }
                cx.notify();
            }));
        div().flex_1().min_w_0().child(tile).into_any_element()
    }

    fn card(&self, index: usize, look: &Look, window: &Window, cx: &Context<Gallery>) -> Div {
        let away = index == 2 && self.pinned(index) && !self.returned;
        let (name, title, url) = match index {
            0 => (
                "Active tab",
                PageKind::Components.title(),
                "ardia://design-system",
            ),
            1 => ("Background video", "Video", "https://video.example/watch"),
            _ if away => (
                "Sleeping tab",
                "Release notes",
                "https://ardia.dev/releases",
            ),
            _ => ("Sleeping tab", "Ardia", "https://ardia.dev"),
        };
        let mut actions = vec![Action::Pin, Action::Bookmark];
        if index == 1 {
            if !self.pinned(index) && !self.split {
                actions.push(Action::Split);
            }
            actions.push(Action::Pip);
        }
        if away {
            actions.push(Action::Reset);
        }
        let body = TabHoverCard::of_page(
            CardPage {
                url,
                title: title.into(),
                home_url: away.then_some("https://ardia.dev"),
                sleeping: index == 2,
            },
            Favicon::Glyph(Icon::Globe),
            look.icon_points(space::XL),
            false,
            &look.p,
        )
        .body()
        .child(hover_card::action_row(
            actions
                .into_iter()
                .map(|a| self.action(index, a, look, cx))
                .collect(),
        ));
        let viewport = window.viewport_size();
        let panel = peek_backdrop::hover_card_surface(
            div().id(("example-card", index)),
            look,
            [points(viewport.width), points(viewport.height)],
            peek_backdrop::measured_panel(None, [0., 0.], hover_card::WIDTH),
            None,
            body,
        );
        stack()
            .gap(px(space::L))
            .child(caption(&look.p, name))
            .child(panel)
    }
}

fn pinned_tiles(look: &Look, window: &Window, chosen: Option<usize>, cx: &Context<Gallery>) -> Div {
    use SelectedTopApp::{Fill, Outline, Ring};
    let theme = IconTheme::Default;
    row().justify_around().children(
        [
            ("Rest", Ring),
            ("Hover", Ring),
            ("Ring", Ring),
            ("Fill", Fill),
            ("Outline", Outline),
            ("Selected", Ring),
            ("Minimal", Ring),
            ("Folder", Ring),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (name, mode))| {
            let quiet = i == 6;
            let active = chosen.map_or(matches!(i, 2..=4), |index| i == index);
            let style = pinned_grid::TileStyle {
                quiet,
                tokens: row_look::tokens_for(look),
                mode,
            };
            let state = pinned_grid::TileState {
                seat: None,
                active,
                selected: i == 5,
                bare: false,
                hover: (i == 1).then_some(true),
                selection: (active && !quiet)
                    .then(|| pinned_grid::selected_face(theme, look, mode)),
                theme,
                glass_group: 0x67616c6c,
                backdrop: None,
                transition: None,
            };
            let width = pinned_grid::MIN_TILE;
            let control = style.control(look, state.glass_group);
            let id = ("example-tile", i).into();
            let tile = if i == 7 {
                control
                    .folder(id, width, active, None)
                    .a11y_button("Pinned folder")
                    .aria_expanded(active)
            } else {
                control
                    .app(id, width, state.app(look, mode, width))
                    .a11y_button(format!("{name} pinned tile"))
                    .aria_selected(active)
            }
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.sidebar.tile = (this.sidebar.tile != Some(i)).then_some(i);
                cx.notify();
            }))
            .child(if i == 7 {
                folders::mosaic(
                    &[Icon::Globe, Icon::Pin, Icon::Folder, Icon::Globe],
                    pinned_grid::DeviceScale::in_window(window),
                    |glyph, cell| icon(*glyph, cell, look.p.icon),
                )
            } else if quiet {
                pinned_grid::letter_face(look, style.tokens, "A".into(), width, false, false)
            } else {
                icon(Icon::Globe, type_size::large(), look.p.icon).into_any_element()
            })
            .when(i == 0, |tile| {
                tile.child(tile_unread(&Unread::Dot, look.dark))
            })
            .when(i == 1, |tile| {
                tile.child(tile_unread(&Unread::Count("12".into()), look.dark))
            });
            stack()
                .items_center()
                .child(tile)
                .child(caption(&look.p, name))
        }),
    )
}

fn tab_rows(look: &Look) -> Div {
    let rows = [
        ("Rest", false, false, false),
        ("Active", true, false, false),
        ("Selected", false, true, false),
        ("Unread", false, false, false),
        ("Minimal", false, false, true),
        ("Minimal active", true, false, true),
    ];
    row().children(
        rows.into_iter()
            .enumerate()
            .map(|(index, (name, active, selected, quiet))| {
                let color = row_look::title_color_for(look, quiet, active);
                tab_row::paint_row(
                    tab_row::row_frame(("sample-row", index).into(), 0.),
                    row_look::row_fill_for(look, quiet, active, selected),
                    Vec::new(),
                    true,
                    None,
                )
                .w(px(hover_card::WIDTH))
                .child(icon(
                    Icon::Globe,
                    row_look::icon_size_for(look, quiet),
                    color,
                ))
                .child(tab_row::row_title_label(name.into(), color, look, quiet))
                .when(index == 3, |tab| {
                    tab.child(unread_count(
                        &Unread::Count("8".into()),
                        Some(color),
                        look.dark,
                    ))
                })
            }),
    )
}

fn sample_update(stage: usize) -> PendingUpdate {
    match stage {
        1 => PendingUpdate::downloading("0.2.53", 68_000_000, Some(100_000_000)),
        2 => PendingUpdate::extracting("0.2.53", Some(0.6)),
        3 => PendingUpdate::ready("0.2.53"),
        _ => PendingUpdate::available("0.2.53"),
    }
}

impl Gallery {
    fn sidebar_update_preview(&mut self, look: &Look, cx: &mut Context<Self>) -> Div {
        let stage = self.sidebar.update.stage;
        let compact = self.sidebar.update.compact;
        let preview = self.sidebar.update.preview.get_or_insert_with(|| {
            let host = crate::MockUiHost::fresh();
            host.set_pending_update(Some(sample_update(stage)));
            Box::new(UpdatePreview {
                state: Arc::new(ardia_state::BrowserState::default()),
                window: Arc::new(BrowserWindow::new(
                    "gallery-update".into(),
                    WindowKind::Main,
                    "default".into(),
                    0,
                )),
                input: cx.new(|cx| TextInput::new("", cx)),
                host,
            })
        });
        let emit = Emit::new(cx.weak_entity(), |_, _, _, _| {});
        let host: Arc<dyn crate::UiHost> = preview.host.clone();
        let chrome = Chrome {
            state: &preview.state,
            window: &preview.window,
            look,
            p: &look.p,
            layout: &self.layout,
            emit: &emit,
            host: &host,
            ui: &ChromeUi::default(),
            active: None,
            rename_input: &preview.input,
            sections: &Default::default(),
            toast_focus: None,
            drag_source: Default::default(),
            memo: Default::default(),
        };
        let fit = if compact {
            update_button::Fit::Icon
        } else {
            update_button::Fit::Label
        };
        let button = update_button::update_button(&chrome, fit);
        let p = &look.p;
        let stages = Segmented::new("gallery-update-stage", stage, p)
            .option("Available", None)
            .option("Downloading", None)
            .option("Preparing", None)
            .option("Ready", None)
            .on_select(cx.processor(|this, index, _, cx| {
                this.sidebar.update.stage = index;
                if let Some(preview) = this.sidebar.update.preview.as_ref() {
                    preview.host.set_pending_update(Some(sample_update(index)));
                }
                cx.notify();
            }));
        let fit_picker = Segmented::new("gallery-update-fit", usize::from(compact), p)
            .option("Label", None)
            .option("Icon", None)
            .on_select(cx.processor(|this, index, _, cx| {
                this.sidebar.update.compact = index == 1;
                cx.notify();
            }));
        stack()
            .gap(px(space::XL))
            .child(row().justify_between().child(stages).child(fit_picker))
            .child(self.preview_stage(
                "gallery-update-backdrop",
                p,
                row().justify_center().children(button),
            ))
    }

    pub(super) fn sidebar(&mut self, look: &Look, window: &Window, cx: &mut Context<Self>) -> Div {
        let chrome = look.ink();
        let p = &look.p;
        let update_example = self.sidebar_update_preview(chrome, cx);
        let cards = row()
            .items_start()
            .justify_around()
            .gap(px(space::M))
            .children((0..3).map(|i| self.sidebar.card(i, chrome, window, cx)));
        let folders = row().justify_around().children(
            [
                ("Neutral", None),
                ("Gray", Some(GroupColor::Grey)),
                ("Blue", Some(GroupColor::Blue)),
                ("Red", Some(GroupColor::Red)),
                ("Yellow", Some(GroupColor::Yellow)),
                ("Green", Some(GroupColor::Green)),
                ("Pink", Some(GroupColor::Pink)),
                ("Purple", Some(GroupColor::Purple)),
                ("Cyan", Some(GroupColor::Cyan)),
                ("Orange", Some(GroupColor::Orange)),
                ("Profile", Some(GroupColor::NoColor)),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (name, color))| {
                let palette = group_list::folder_palette(
                    group_list::group_tint(color),
                    look.dark,
                    self.profile.spec().swatch,
                    if color.is_none() {
                        FolderStyle::Neutral
                    } else {
                        FolderStyle::Profile
                    },
                    &[look.theme.roles.panel],
                );
                crate::primitives::list::ListRow::new(("folder-sample", i), p)
                    .height(space::HUGE * 2.)
                    .selected(self.sidebar.folder == i)
                    .child(
                        stack()
                            .items_center()
                            .child(group_list::folder_art(
                                ("folder-face", i),
                                self.sidebar.folder == i,
                                space::XXXL,
                                palette,
                            ))
                            .child(caption(p, name)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sidebar.folder = i;
                        cx.notify();
                    }))
            }),
        );
        let pills = row().justify_around().children(
            ["gallery-pill-above", "gallery-pill-below"]
                .into_iter()
                .enumerate()
                .map(|(i, id)| {
                    let above = (i == 0) ^ self.sidebar.direction[i];
                    let side = if above { Side::Above } else { Side::Below };
                    let control = selected_pill::pill_face(
                        id,
                        side,
                        look,
                        &Favicon::NewTab,
                        Default::default(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sidebar.direction[i] ^= true;
                        cx.notify();
                    }));
                    sample(if above { "Above" } else { "Below" }, control, p)
                }),
        );
        let measurements = format!(
            "{} pt actions  ·  {} pt gap",
            hover_card::ACTION_HEIGHT,
            hover_card::ACTION_GAP
        );
        let hint =
            "Try Pin, Bookmark, Split, PiP or Reset. These actions affect only the example tabs.";
        stack()
            .gap(px(space::XXL))
            .debug_selector(|| "gallery-sidebar".into())
            .child(titled(
                p,
                "Update button",
                "Liquid Glass and FieldLoadFill progress",
                update_example,
            ))
            .child(titled(
                p,
                "Return to selected tab",
                "Click to change direction · Uses Liquid Glass in Glass mode",
                self.preview_stage("gallery-selected-pill-backdrop", p, pills),
            ))
            .child(titled(
                p,
                "Tab hover cards",
                measurements,
                self.preview_stage("gallery-cards-backdrop", p, cards),
            ))
            .child(caption(p, hint))
            .child(titled(p, "New tab cards", "Compact and stacked layouts", {
                use crate::primitives::controls::{HoverCardLayout, animated_hover_card};
                row()
                    .child(
                        animated_hover_card(p, HoverCardLayout::Row, 1., 1.)
                            .h(px(hover_card::ACTION_HEIGHT))
                            .child("Check in"),
                    )
                    .child(
                        animated_hover_card(p, HoverCardLayout::Column, 1., 1.)
                            .child("Share usage data")
                            .child(caption(p, "Help improve Ardia")),
                    )
            }))
            .child(titled(
                p,
                "Pinned tiles",
                "Click a tile to select it. Click again to reset.",
                self.preview_stage(
                    "gallery-pins-backdrop",
                    p,
                    pinned_tiles(chrome, window, self.sidebar.tile, cx),
                ),
            ))
            .child(group(
                p,
                "Tab rows",
                "Standard and minimal",
                tab_rows(chrome),
            ))
            .child(group(p, "Tab groups", "Folder colors", folders))
    }
}
