use ardia_shell::{NativeWidget, WidgetContext};
use ardia_state::groups::GroupColor;
use ardia_theme::layout::sidebar;
use gpui::{
    AnyElement, App, IntoElement, ParentElement, SharedString, Styled, Window, div, prelude::*,
};
use serde_json::json;

use crate::primitives::favicon::favicon_of;
use crate::primitives::tokens::{line_height, type_size};
use crate::scale::px;
use crate::sidebar::{folders, group_list, model, pinned_grid, row_look};

use super::tab_faces::{
    MAX_FACE_TITLE_BYTES, MAX_FACE_URL_BYTES, SHELL_TILE_GLASS_GROUP, TabFace, face_width, named,
    tile_element, tile_style, unstyled, window_look,
};
use super::{clip, favicon_element, styled};

pub const MAX_FOLDER_MEMBERS: usize = 256;
const GROUP_HOVER: &str = "shell-tab-group";

pub(super) const GROUP_COLOR_TYPE: &str = "\"grey\" | \"blue\" | \"red\" | \"yellow\" | \"green\" | \"pink\" | \"purple\" | \"cyan\" | \"orange\" | \"none\" | null";

fn flag(props: &serde_json::Value, name: &str) -> Option<bool> {
    props.get(name).and_then(serde_json::Value::as_bool)
}

fn sized<E: Styled>(element: E, cx: &WidgetContext<'_>) -> E {
    match cx.prop_f64("width") {
        Some(_) => element.w(px(face_width(cx, 0.0))),
        None => element.w_full(),
    }
}

struct FolderFace {
    members: Vec<TabFace>,
    open: bool,
    hoverable: bool,
}

impl FolderFace {
    fn of(props: &serde_json::Value) -> FolderFace {
        FolderFace {
            members: props
                .get("members")
                .and_then(serde_json::Value::as_array)
                .map(|members| {
                    members
                        .iter()
                        .take(MAX_FOLDER_MEMBERS)
                        .filter(|member| member.is_object())
                        .map(TabFace::tile)
                        .collect()
                })
                .unwrap_or_default(),
            open: flag(props, "open").unwrap_or(false),
            hoverable: flag(props, "hoverable").unwrap_or(true),
        }
    }

    fn standing_in(&self) -> Option<TabFace> {
        self.members
            .iter()
            .find(|member| member.active)
            .map(|member| {
                let mut stand_in = member.clone();
                stand_in.hoverable &= self.hoverable;
                stand_in
            })
    }
}

pub struct PinnedFolderWidget;

impl NativeWidget for PinnedFolderWidget {
    fn props_type(&self) -> &str {
        concat!(
            "{ members?: Array<{ url?: string; title?: string; favicon?: string | null; icon?: string | null; active?: boolean; discarded?: boolean; asleep?: boolean; unloaded?: boolean; audible?: boolean; muted?: boolean; unreadCount?: number; id?: string; pinKind?: \"tile\" | \"row\" | null; homeUrl?: string | null }>; ",
            "open?: boolean; hoverable?: boolean; width?: number }"
        )
    }

    fn doc(&self) -> Option<&str> {
        Some(
            "Draws a pinned folder tile exactly as the sidebar's pinned grid does, in the window's current theme, from plain tab data. `members` takes tabs from `ardia/tabs` straight in: the tile shows the first four as a mosaic, and while one member is active it stands in for the folder with a folder badge. `open` rings the tile like an expanded folder. `width` is in sidebar points and defaults to the grid's minimum tile width.",
        )
    }

    fn render(&self, cx: WidgetContext<'_>, window: &mut Window, _: &mut App) -> AnyElement {
        let Some(kit) = window_look(window) else {
            return unstyled(&cx);
        };
        let folder = FolderFace::of(cx.props);
        let width = face_width(&cx, pinned_grid::MIN_TILE);
        let look = kit.look.ink();
        let face = match folder.standing_in() {
            Some(member) => div()
                .id(cx.id.clone())
                .relative()
                .flex_none()
                .child(tile_element(
                    &member,
                    &kit,
                    named(&cx.id, "member"),
                    width,
                    &cx,
                    true,
                ))
                .child(folders::folder_badge(look.p.text_secondary)),
            None => pinned_grid::folder_face(
                cx.id.clone(),
                width,
                look,
                tile_style(&kit),
                SHELL_TILE_GLASS_GROUP,
                folder.open,
                (!folder.hoverable).then_some(false),
            )
            .child(folders::mosaic(
                &folder.members,
                pinned_grid::DeviceScale::in_window(window),
                |member, cell| {
                    let closed = !kit.settings.closed_top_app_tiles && member.unloaded;
                    crate::sidebar::member_icon::faded_icon(
                        look,
                        row_look::marks_for(
                            &kit.settings,
                            member.unloaded,
                            member.sleeping,
                            closed,
                        ),
                        &member.favicon,
                        cell,
                        favicon_element(&member.favicon, cell, &look.p, cx.image_loader),
                    )
                },
            )),
        };
        let face = face.debug_selector(|| "shell-pinned-folder".to_owned());
        styled(face, cx.style).into_any_element()
    }
}

struct GroupFace {
    label: SharedString,
    color: Option<GroupColor>,
    icon: Option<String>,
    open: bool,
    hoverable: bool,
}

impl GroupFace {
    fn of(props: &serde_json::Value) -> GroupFace {
        let text = |name: &str| props.get(name).and_then(serde_json::Value::as_str);
        let title = clip(text("title").unwrap_or("").trim(), MAX_FACE_TITLE_BYTES);
        GroupFace {
            label: SharedString::from(ardia_state::group_names::group_label(title, &[])),
            color: text("color").and_then(GroupColor::from_key),
            icon: text("icon")
                .map(|icon| clip(icon.trim(), MAX_FACE_URL_BYTES))
                .filter(|icon| group_list::has_own_icon(Some(icon)))
                .map(str::to_owned),
            open: flag(props, "open").unwrap_or(true),
            hoverable: flag(props, "hoverable").unwrap_or(true),
        }
    }
}

pub struct TabGroupWidget;

impl NativeWidget for TabGroupWidget {
    fn props_type(&self) -> &str {
        static PROPS: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
            format!(
                "{{ title?: string; color?: {GROUP_COLOR_TYPE}; icon?: string | null; open?: boolean; hoverable?: boolean; width?: number }}"
            )
        });
        PROPS.as_str()
    }

    fn events(&self) -> &[(&'static str, &'static str)] {
        &[("toggle", "boolean")]
    }

    fn accepts_children(&self) -> bool {
        true
    }

    fn doc(&self) -> Option<&str> {
        Some(
            "Draws a sidebar tab group exactly as the vertical tab list does, in the window's current theme: the colored box, the folder or icon, the title and the disclosure chevron. Children are the group's member rows, drawn inside the box in the order given; pass `TabRow`s at depth 0, since the group indents them, or nest another `TabGroup`. The group draws whatever children it is given, so a closed group passes none, or only its active tab as the sidebar does. Clicking the header emits `toggle` with the open state it asks for. An empty title reads as \"New Group\"; `color` takes the same keys as `ardia/tabs` groups, `\"none\"` draws no box and leaving it out draws the neutral box on hover. Without `width` the group fills its container.",
        )
    }

    fn render(&self, mut cx: WidgetContext<'_>, window: &mut Window, _: &mut App) -> AnyElement {
        let members = std::mem::take(&mut cx.children);
        let Some(kit) = window_look(window) else {
            return styled(div().flex().flex_col(), cx.style)
                .children(members)
                .into_any_element();
        };
        let group = GroupFace::of(cx.props);
        let look = kit.look.ink();
        let p = &look.p;
        let (fill, stroke, at_rest) =
            group_list::group_surface(group.color, (p.group_box, p.group_stroke));
        let ink = group_list::group_title_color(look.dark, look.high_contrast);
        let lead = match &group.icon {
            Some(icon) => favicon_element(
                &favicon_of("", None, Some(icon), ""),
                look.icon_points(sidebar::ROW_FAVICON),
                p,
                cx.image_loader,
            ),
            None => group_list::sidebar_folder(
                named(&cx.id, "folder"),
                look,
                kit.settings.folder_style,
                group.color,
                group.open,
            ),
        };
        let header = group_list::group_header(named(&cx.id, "header"))
            .debug_selector(|| "shell-tab-group-header".to_owned())
            .when(cx.emitter.listens("toggle"), |this| {
                let emitter = cx.emitter.clone();
                let asks = !group.open;
                this.on_click(move |_, _, _| {
                    emitter.emit("toggle", &json!(asks));
                })
            })
            .child(lead)
            .child(
                group_list::group_title(
                    group.label.clone(),
                    ink,
                    look.points(type_size::body()),
                    look.points(line_height::PROSE_BODY),
                )
                .child(group_list::disclosure(
                    ink.alpha(0.5),
                    if group.open { 1.0 } else { 0.0 },
                )),
            );
        let column = (!members.is_empty()).then(|| {
            group_list::member_column(
                (sidebar::GROUP_INDENT, sidebar::GROUP_INSET),
                0.0,
                model::members_pad_bottom(members.len()),
            )
            .gap(px(sidebar::row_gap()))
            .children(members)
        });
        let frame = sized(
            group_list::group_frame(cx.id.clone(), sidebar::GROUP_BORDER),
            &cx,
        )
        .group(GROUP_HOVER)
        .debug_selector(|| "shell-tab-group".to_owned())
        .when(at_rest, |this| {
            this.child(group_list::group_box(fill, stroke, 1.0))
        })
        .when(!at_rest && group.hoverable, |this| {
            this.child(
                group_list::group_box(fill, stroke, 0.0)
                    .group_hover(GROUP_HOVER, |style| style.opacity(1.0)),
            )
        })
        .child(header)
        .children(column);
        styled(frame, cx.style).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_takes_plugin_tabs_as_members_and_the_active_one_stands_in() {
        let folder = FolderFace::of(&json!({
            "members": [
                { "url": "https://a.example/", "title": "A" },
                { "url": "https://b.example/", "title": "B", "active": true },
                "not a tab",
                null
            ]
        }));
        assert_eq!(
            folder.members.len(),
            2,
            "anything but a tab object is skipped"
        );
        assert!(!folder.open);
        assert!(folder.hoverable);
        assert!(folder.standing_in().is_some_and(|member| member.active));
        let idle = FolderFace::of(&json!({ "members": [{ "url": "https://a.example/" }] }));
        assert!(idle.standing_in().is_none());
        let crowd: Vec<_> = (0..MAX_FOLDER_MEMBERS + 10)
            .map(|n| json!({ "url": format!("https://{n}.example/") }))
            .collect();
        assert_eq!(
            FolderFace::of(&json!({ "members": crowd })).members.len(),
            MAX_FOLDER_MEMBERS
        );
        assert!(
            FolderFace::of(&json!({ "members": "nope" }))
                .members
                .is_empty()
        );
    }

    #[test]
    fn a_folder_that_does_not_hover_keeps_its_standing_in_member_still() {
        let still = FolderFace::of(&json!({
            "hoverable": false,
            "members": [{ "url": "https://a.example/", "active": true }]
        }));
        assert!(
            still
                .standing_in()
                .is_some_and(|member| member.active && !member.hoverable),
            "the folder's hoverable holds for the member standing in"
        );
        let lively = FolderFace::of(&json!({
            "members": [{ "url": "https://a.example/", "active": true }]
        }));
        assert!(lively.standing_in().is_some_and(|member| member.hoverable));
        let member_still = FolderFace::of(&json!({
            "members": [{ "url": "https://a.example/", "active": true, "hoverable": false }]
        }));
        assert!(
            member_still
                .standing_in()
                .is_some_and(|member| !member.hoverable)
        );
    }

    #[test]
    fn a_group_reads_every_sidebar_colour_key_and_names_itself_like_the_sidebar() {
        for color in GroupColor::ALL {
            assert!(
                GROUP_COLOR_TYPE.contains(&format!("\"{}\"", color.key())),
                "{} is declared",
                color.key()
            );
            assert_eq!(
                GroupFace::of(&json!({ "color": color.key() })).color,
                Some(*color)
            );
        }
        assert_eq!(GroupFace::of(&json!({ "color": "teal" })).color, None);
        assert_eq!(GroupFace::of(&json!({})).label.as_ref(), "New Group");
        assert_eq!(
            GroupFace::of(&json!({ "title": "  " })).label.as_ref(),
            "New Group"
        );
        assert_eq!(
            GroupFace::of(&json!({ "title": " Work " })).label.as_ref(),
            "Work"
        );
        let group = GroupFace::of(&json!({}));
        assert!(group.open && group.hoverable && group.icon.is_none());
        assert!(
            GroupFace::of(&json!({ "icon": "symbol:square.stack.fill" }))
                .icon
                .is_none(),
            "the sidebar's no-icon marker draws the folder"
        );
        assert_eq!(
            GroupFace::of(&json!({ "icon": "🐜" })).icon.as_deref(),
            Some("🐜")
        );
    }

    #[test]
    fn the_group_and_folder_declare_their_props_and_events() {
        let group = TabGroupWidget;
        assert!(group.accepts_children());
        assert_eq!(group.events(), &[("toggle", "boolean")]);
        let props = group.props_type();
        assert!(props.starts_with("{ ") && props.ends_with(" }"), "{props}");
        for field in ["title?: string", "open?: boolean", "icon?: string | null"] {
            assert!(props.contains(field), "{props} declares {field}");
        }
        let folder = PinnedFolderWidget;
        assert!(!folder.accepts_children());
        assert!(folder.events().is_empty());
        let props = folder.props_type();
        for field in [
            "members?: Array<{ url?: string;",
            "open?: boolean",
            "width?: number",
        ] {
            assert!(props.contains(field), "{props} declares {field}");
        }
    }
}
