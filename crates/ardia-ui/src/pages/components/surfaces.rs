use super::*;
use crate::primitives::controls::{
    ButtonKind, IconButton, KeyCap, MenuRow, PopUp, PushButton, Segmented, Select, Toggle,
    ToggleLook, inset_popover, pointed_popover, progress_bar, progress_ring, section_label,
    separator, spinner, surface_popover, tooltip_above_plate_raw,
};
use crate::primitives::list::{self, ListRow, Row, row_metrics};
use crate::primitives::sheets::{
    dialog_actions, dialog_title, panel_surface, sheet_label, sheet_note,
};
use crate::primitives::toasts::{TOAST_ICON, chip_button, toast_capsule, toast_card, toast_glyph};
use crate::primitives::tokens::{SheetSize, empty_state, shadow};
use ardia_theme::layout::{panel, sidebar};
use ardia_theme::tokens::{icon_button, popover_width};
use gpui::ClickEvent;

#[path = "choices.rs"]
mod choices;

const WIDTHS: [f32; 3] = [popover_width::S, popover_width::M, popover_width::L];
const SIZES: [SheetSize; 5] = [
    SheetSize::Xs,
    SheetSize::S,
    SheetSize::M,
    SheetSize::L,
    SheetSize::Xl,
];

#[derive(Default)]
pub(super) struct SurfaceState {
    menu_width: usize,
    menu_action: Option<&'static str>,
    sort: usize,
    folder: usize,
    pinned: bool,
    compact: bool,
    notifications: [bool; 3],
    pub(super) tooltip: TooltipState,
    sheet: usize,
    sheet_kind: usize,
    sheet_action: Option<&'static str>,
    toast_action: Option<&'static str>,
    progress: usize,
}

#[derive(Default)]
pub(super) struct TooltipState {
    show_bookmark: bool,
    pub(super) above_hovered: bool,
}

fn local_action(
    cx: &Context<Gallery>,
    change: impl Fn(&mut SurfaceState) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this, _, _, cx| {
        change(&mut this.surface);
        cx.notify();
    })
}

impl Gallery {
    pub(super) fn menus(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let state = &self.surface;
        let width = WIDTHS[state.menu_width];
        let widths = Segmented::new("gallery-menu-width", state.menu_width, p)
            .option("Small", None)
            .option("Medium", None)
            .option("Large", None)
            .on_select(cx.processor(|this, index, _, cx| {
                this.surface.menu_width = index;
                cx.notify();
            }));
        let actions = pointed_popover("gallery-menu-actions", p, width, Some((width / 2.0, true)))
            .max_w_full()
            .child(section_label("Tab actions", p))
            .children([
                MenuRow::new("gallery-menu-new", "New Tab", p)
                    .image(crate::ntp::mark_image())
                    .trailing("⌘T")
                    .on_click(local_action(cx, |s| s.menu_action = Some("New Tab"))),
                MenuRow::new("gallery-menu-duplicate", "Duplicate Tab", p)
                    .icon(Icon::Copy)
                    .disabled(true),
                MenuRow::new("gallery-menu-pin", "Pin Tab", p)
                    .icon(Icon::Pin)
                    .checked(state.pinned)
                    .on_click(local_action(cx, |s| {
                        s.pinned = !s.pinned;
                        s.menu_action = Some(if s.pinned { "Pin" } else { "Unpin" });
                    })),
                MenuRow::new("gallery-menu-folder", "Move to Folder", p)
                    .icon(Icon::Folder)
                    .trailing_icon(Some(Icon::ChevronRight))
                    .on_click(local_action(cx, |s| s.menu_action = Some("Move to Folder"))),
            ])
            .child(separator(p))
            .child(
                MenuRow::new("gallery-menu-remove", "Remove Tab", p)
                    .icon(Icon::Trash)
                    .destructive(true)
                    .on_click(local_action(cx, |s| s.menu_action = Some("Remove Tab"))),
            );
        let sort = surface_popover("gallery-menu-sort", p.glass, width, p)
            .max_w_full()
            .child(section_label("Sort by", p))
            .children(
                ["Name", "Date Added"]
                    .into_iter()
                    .enumerate()
                    .map(|(index, title)| {
                        MenuRow::new(("gallery-order", index), title, p)
                            .icon_column(true)
                            .checked(state.sort == index)
                            .on_click(local_action(cx, move |s| s.sort = index))
                    }),
            )
            .child(separator(p))
            .child(section_label("Folders", p))
            .children(
                [("Personal", p.form_accent), ("Work", p.success)]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (title, swatch))| {
                        MenuRow::new(("gallery-folder", index), title, p)
                            .check_column(true)
                            .swatch(Some(swatch))
                            .checked(state.folder == index)
                            .selected(state.folder == index)
                            .detail(if index == 0 {
                                "Saved for later"
                            } else {
                                "Shared with the team"
                            })
                            .on_click(local_action(cx, move |s| s.folder = index))
                    }),
            );
        let downloads = inset_popover("gallery-downloads", p, width)
            .max_w_full()
            .pb(px(panel::ROW_INSET))
            .child(section_label("Recent downloads", p))
            .child(list::empty_line("No downloads yet", p))
            .child(separator(p))
            .child(
                div().px(px(panel::ROW_INSET)).child(
                    ListRow::new("gallery-downloads-all", p)
                        .label("View all downloads")
                        .panel_footer(true)
                        .on_click(local_action(cx, |s| {
                            s.menu_action = Some("View all downloads")
                        }))
                        .child(div().flex_1().child("View all downloads"))
                        .child(icon(Icon::ChevronRight, 9.0, p.text_tertiary)),
                ),
            );
        let menus = stack()
            .gap(px(space::XL))
            .child(
                row().justify_between().child(widths).child(caption(
                    p,
                    state
                        .menu_action
                        .unwrap_or("Try a command or change the selection"),
                )),
            )
            .child(
                self.preview_stage(
                    "gallery-menu-backdrop",
                    p,
                    row()
                        .items_start()
                        .justify_center()
                        .gap(px(space::XXXL))
                        .child(actions)
                        .child(sort),
                ),
            );
        stack()
            .gap(px(space::XXL))
            .debug_selector(|| "gallery-menus".into())
            .child(group(p, "Menus", format!("Popover  ·  {width} pt"), menus))
            .child(self.popups(p, cx))
            .child(self.preview_stage(
                "gallery-downloads-backdrop",
                p,
                row().justify_center().child(downloads),
            ))
    }

    pub(super) fn lists(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let state = &self.surface;
        let list = stack().gap(px(space::XXS)).children(
            [("Personal", Icon::Person), ("Work", Icon::Folder)]
                .into_iter()
                .enumerate()
                .map(|(index, (name, glyph))| {
                    let palette = *p;
                    ListRow::new(("gallery-list", index), p)
                        .label(name)
                        .height(row_metrics::NATIVE_MIN_HEIGHT)
                        .selected(state.folder == index)
                        .on_click(local_action(cx, move |s| s.folder = index))
                        .child(icon(glyph, panel::ICON_SIZE, p.icon))
                        .child(div().flex_1().child(name))
                        .with_state(move |s| {
                            let text = match (s.pressed, s.hovered, s.selected) {
                                (true, _, _) => "Pressed",
                                (_, true, _) => "Hovered",
                                (_, _, true) => "Selected",
                                _ => "Default",
                            };
                            caption(&palette, text).into_any_element()
                        })
                }),
        );
        stack()
            .gap(px(space::XXL))
            .debug_selector(|| "gallery-lists".into())
            .child(group(p, "List rows", "Select a folder", list))
            .child(choices::examples(p, state.folder, cx))
            .child(group(
                p,
                "Dividers",
                "Inset, full width and menu",
                stack()
                    .child(crate::primitives::shapes::Divider::horizontal(p))
                    .child(list::divider(p, false, space::L))
                    .child(list::divider(p, true, 0.))
                    .child(separator(p)),
            ))
    }

    pub(super) fn settings(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let state = &self.surface;
        let messages = [
            ("Mentions", "When someone mentions you"),
            ("Replies", "New replies in conversations"),
            ("Reminders", "Upcoming events and deadlines"),
        ];
        let count = state.notifications.iter().filter(|value| **value).count();
        let summary = match count {
            0 => "None".to_owned(),
            3 => "Everything".to_owned(),
            _ => format!("{count} selected"),
        };
        let select = Select::new(
            PopUp::new("gallery-notifications", summary, p)
                .native(true)
                .label("Notifications")
                .widest_of(vec!["Everything".into(), "2 selected".into()]),
            messages
                .map(|(title, note)| (title.into(), Some(note.into())))
                .to_vec(),
            0,
            cx.processor(|this, i: usize, _, cx| {
                this.surface.notifications[i] ^= true;
                cx.notify();
            }),
        )
        .multiple(state.notifications);
        let rows = list::group(
            p,
            [
                Row::new("gallery-row-switch", p)
                    .title("Compact tabs")
                    .icon(icon(Icon::SidebarLeft, panel::ICON_SIZE, p.icon))
                    .child(
                        Toggle::new("gallery-row-toggle", state.compact, p)
                            .look(ToggleLook::Form)
                            .label("Compact tabs")
                            .on_toggle(cx.processor(|this, value, _, cx| {
                                this.surface.compact = value;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
                Row::new("gallery-notification-row", p)
                    .title("Notifications")
                    .child(select)
                    .into_any_element(),
                Row::new("gallery-row-native", p)
                    .native(true)
                    .title("Row height")
                    .child(caption(
                        p,
                        format!(
                            "{} pt",
                            if state.compact {
                                row_metrics::NATIVE_MIN_HEIGHT
                            } else {
                                row_metrics::MIN_HEIGHT
                            }
                        ),
                    ))
                    .into_any_element(),
                Row::new("gallery-row-folder", p)
                    .native(state.compact)
                    .title("Default folder")
                    .description(["Personal", "Work"][state.folder])
                    .child(
                        PushButton::new("gallery-change-folder", "Change", p)
                            .on_click(local_action(cx, |s| s.folder = 1 - s.folder)),
                    )
                    .into_any_element(),
            ],
        );
        let shortcuts = [
            ("New tab", "⌘T"),
            ("Reopen closed tab", "⇧⌘T"),
            ("Next tab", "⌃⇥"),
        ]
        .map(|(title, keys)| {
            Row::new(title, p)
                .title(title)
                .child(KeyCap::new(keys, p))
                .into_any_element()
        });
        stack()
            .debug_selector(|| "gallery-settings".into())
            .child(list::group_header(p, "Settings rows", None))
            .child(rows)
            .child(list::group_header(p, "Keyboard shortcuts", None))
            .child(list::group(p, shortcuts))
    }

    pub(super) fn surfaces(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let state = &self.surface;
        let width = SIZES[state.sheet].width();
        let sizes = ["XS", "S", "M", "L", "XL"]
            .into_iter()
            .fold(
                Segmented::new("gallery-sheet-size", state.sheet, p),
                |control, label| control.option(label, None),
            )
            .on_select(cx.processor(|this, index, _, cx| {
                this.surface.sheet = index;
                cx.notify();
            }));
        let kinds = Segmented::new("gallery-sheet-kind", state.sheet_kind, p)
            .option("Dialog", None)
            .option("Sheet", None)
            .on_select(cx.processor(|this, index, _, cx| {
                this.surface.sheet_kind = index;
                this.surface.sheet_action = None;
                cx.notify();
            }));
        let sheet = state.sheet_kind == 1;
        let (title, subtitle, action, kind) = if sheet {
            ("Bookmark", None, "Save", ButtonKind::Primary)
        } else {
            (
                "Remove bookmark?",
                Some("Only this example will change.".into()),
                "Remove",
                ButtonKind::Destructive,
            )
        };
        let preview = panel_surface(
            p,
            radius::sheet(),
            if sheet { shadow::SHEET } else { shadow::DIALOG },
        )
        .id("gallery-dialog-preview")
        .w(px(width))
        .max_w_full()
        .p(px(space::XXL))
        .flex()
        .flex_col()
        .child(dialog_title(
            title,
            subtitle,
            Some(icon(Icon::Bookmark, type_size::large(), p.icon).into_any_element()),
            p,
        ))
        .when(sheet, |panel| {
            panel
                .child(sheet_label(p).child("Page"))
                .child(PageKind::Components.title())
                .child(sheet_note(p.text_secondary).child("ardia://design-system"))
        })
        .child(dialog_actions(
            None,
            state.sheet_action.map(SharedString::from),
            vec![
                PushButton::new("gallery-dialog-cancel", "Cancel", p)
                    .on_click(local_action(cx, |s| s.sheet_action = Some("Canceled")))
                    .into_any_element(),
                PushButton::new("gallery-dialog-confirm", action, p)
                    .kind(kind)
                    .on_click(local_action(cx, move |s| {
                        s.sheet_action = Some(if sheet { "Saved" } else { "Removed" })
                    }))
                    .into_any_element(),
            ],
            p,
        ));
        let dialog = stack()
            .gap(px(space::XXL))
            .child(row().justify_between().child(kinds).child(sizes))
            .child(self.preview_stage(
                "gallery-dialog-backdrop",
                p,
                row().justify_center().child(preview),
            ));
        let tip = if state.tooltip.show_bookmark {
            "Remove bookmark"
        } else {
            "Add bookmark"
        };
        let bookmark = |id: &'static str| {
            IconButton::new(
                id,
                if state.tooltip.show_bookmark {
                    Icon::BookmarkFill
                } else {
                    Icon::Bookmark
                },
                p,
            )
            .size(icon_button::TOOLBAR)
            .label(tip)
            .on_click(local_action(cx, |s| {
                s.tooltip.show_bookmark = !s.tooltip.show_bookmark
            }))
        };
        let above = div()
            .id("gallery-tooltip-above")
            .relative()
            .flex()
            .justify_center()
            .on_hover(cx.listener(|this, hovered, _, cx| {
                this.surface.tooltip.above_hovered = *hovered;
                cx.notify();
            }))
            .child(bookmark("gallery-above-action"))
            .when(state.tooltip.above_hovered, |this| {
                this.child(gpui::deferred(
                    div()
                        .absolute()
                        .bottom(gpui::relative(1.))
                        .pb(px(space::XS))
                        .child(
                            tooltip_above_plate_raw(tip, p)
                                .debug_selector(|| "gallery-above-tip".into()),
                        ),
                ))
            });
        let palette = *p;
        let pointer = div()
            .id("gallery-tooltip-pointer")
            .tooltip(move |_, cx| {
                cx.new(|_| crate::primitives::controls::TooltipView::preview(tip.into(), &palette))
                    .into()
            })
            .child(bookmark("gallery-tooltip"));
        let tips = row()
            .justify_around()
            .child(sample("Above", above, p))
            .child(sample("At pointer", pointer, p));
        stack()
            .gap(px(space::XXL))
            .debug_selector(|| "gallery-surfaces".into())
            .child(group(
                p,
                "Dialog and sheet",
                format!("Panel width  ·  {width} pt"),
                dialog,
            ))
            .child(group(
                p,
                "Tooltips",
                "Hover for a label. Click to toggle the bookmark.",
                tips,
            ))
    }

    pub(super) fn feedback(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let state = &self.surface;
        let notifications = stack()
            .gap(px(space::XL))
            .items_center()
            .child(
                toast_capsule(
                    p,
                    "Link copied",
                    Some(toast_glyph(icon(Icon::Check, TOAST_ICON, p.success)).into_any_element()),
                    None,
                    None,
                )
                .id("gallery-toast-capsule"),
            )
            .child(
                toast_card(
                    p,
                    "Tab closed",
                    None,
                    Some(Icon::History),
                    None,
                    vec![
                        chip_button(
                            "gallery-toast-undo",
                            "Undo",
                            p,
                            local_action(cx, |s| s.toast_action = Some("Tab restored")),
                        )
                        .into_any_element(),
                    ],
                )
                .id("gallery-toast-undo-card")
                .max_w_full(),
            )
            .child(
                toast_card(
                    p,
                    "Download complete",
                    Some("Ardia.pdf".into()),
                    Some(Icon::ArrowDownCircle),
                    None,
                    vec![
                        chip_button(
                            "gallery-toast-show",
                            "Show",
                            p,
                            local_action(cx, |s| s.toast_action = Some("Show in folder")),
                        )
                        .into_any_element(),
                        chip_button(
                            "gallery-toast-open",
                            "Open",
                            p,
                            local_action(cx, |s| s.toast_action = Some("Open file")),
                        )
                        .into_any_element(),
                    ],
                )
                .id("gallery-toast-actions-card")
                .max_w_full(),
            );
        let fraction = [0.6, 1., 0.][state.progress];
        let ink = if state.progress == 1 {
            p.success
        } else {
            p.form_accent
        };
        let progress = row()
            .justify_between()
            .child(
                div()
                    .size(px(sidebar::SPINNER_SIZE))
                    .when(state.progress == 0, |slot| {
                        slot.child(spinner(sidebar::SPINNER_SIZE, p.text_secondary))
                    })
                    .when(state.progress == 1, |slot| {
                        slot.child(icon(Icon::Check, sidebar::SPINNER_SIZE, p.success))
                    }),
            )
            .child(progress_ring(
                type_size::large(),
                fraction,
                p.progress_track,
                ink,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(progress_bar(fraction, p.progress_track, ink)),
            )
            .child(caption(p, format!("{:.0}%", fraction * 100.)))
            .child(
                Segmented::new("gallery-progress", state.progress, p)
                    .option("Loading", None)
                    .option("Complete", None)
                    .option("Empty", None)
                    .on_select(cx.processor(|this, index, _, cx| {
                        this.surface.progress = index;
                        cx.notify();
                    })),
            );
        let empty = row()
            .justify_around()
            .pt(px(empty_state::LIFT_BOTTOM))
            .child(list::empty_state(Icon::Bookmark, "No bookmarks", None, p))
            .child(list::empty_state(
                Icon::History,
                "No history",
                Some("Pages you visit will appear here.".into()),
                p,
            ));
        stack()
            .gap(px(space::XXL))
            .debug_selector(|| "gallery-feedback".into())
            .child(group(
                p,
                "Toasts",
                state
                    .toast_action
                    .unwrap_or("Capsule, single action and two actions"),
                self.preview_stage("gallery-toast-backdrop", p, notifications),
            ))
            .child(group(p, "Progress", "Spinner, ring and bar", progress))
            .child(group(
                p,
                "Empty state",
                "Title and optional subtitle",
                empty,
            ))
    }
}
