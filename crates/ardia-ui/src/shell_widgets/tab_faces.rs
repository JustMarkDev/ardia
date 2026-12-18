use ardia_shell::{NativeWidget, WidgetContext};
use ardia_state::settings::{MinimalismPinnedIcons, Settings};
use ardia_state::unread::Unread;
use ardia_theme::IconTheme;
use ardia_theme::layout::sidebar;
use gpui::{
    AnyElement, App, IntoElement, ParentElement, SharedString, Styled, Window, div, prelude::*,
};

use crate::look::Look;
use crate::primitives::controls::spinner;
use crate::primitives::favicon::{Favicon, favicon_of, pinned_site_mark};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::theme_bridge::hsla;
use crate::primitives::unread::{tile_unread, unread_count};
use crate::scale::px;
use crate::sidebar::{pinned_grid, row_look, strip_layout, tab_row, tab_strip, tile_letters};
use crate::window::chrome_look::{self, ChromeLook};

use super::{clip, favicon_element, finite, styled};

pub const MAX_FACE_URL_BYTES: usize = 8 * 1024;
pub const MAX_FACE_TITLE_BYTES: usize = 1024;
pub const MAX_FACE_DEPTH: f32 = 8.0;
pub const FACE_WIDTH_RANGE: (f32, f32) = (16.0, 2048.0);
pub(super) const SHELL_TILE_GLASS_GROUP: u64 = 0x5049_4e4e_4544;

macro_rules! tab_face_props {
    ($($extra:literal),*) => {
        concat!(
            "{ url?: string; title?: string; favicon?: string | null; icon?: string | null; active?: boolean; discarded?: boolean; asleep?: boolean; unloaded?: boolean; audible?: boolean; muted?: boolean; unreadCount?: number; hoverable?: boolean; width?: number; id?: string; pinKind?: \"tile\" | \"row\" | null; homeUrl?: string | null",
            $("; ", $extra,)*
            " }"
        )
    };
}

#[derive(Clone)]
pub(super) struct TabFace {
    pub(super) url: SharedString,
    pinned: SharedString,
    pub(super) title: SharedString,
    pub(super) favicon: Favicon,
    custom_icon: bool,
    pub(super) active: bool,
    selected: bool,
    pub(super) sleeping: bool,
    pub(super) unloaded: bool,
    audible: bool,
    muted: bool,
    loading: bool,
    unread: Option<Unread>,
    pub(super) hoverable: bool,
}

impl TabFace {
    pub(super) fn of(props: &serde_json::Value) -> TabFace {
        Self::from_props(props, "")
    }

    pub(super) fn tile(props: &serde_json::Value) -> TabFace {
        let pinned = match props.get("pinKind").and_then(serde_json::Value::as_str) {
            Some("tile") => props.get("homeUrl").and_then(serde_json::Value::as_str),
            _ => None,
        };
        Self::from_props(props, clip(pinned.unwrap_or(""), MAX_FACE_URL_BYTES))
    }

    fn from_props(props: &serde_json::Value, pinned: &str) -> TabFace {
        let text = |name: &str| props.get(name).and_then(serde_json::Value::as_str);
        let flag = |name: &str| props.get(name).and_then(serde_json::Value::as_bool);
        let url = clip(text("url").unwrap_or(""), MAX_FACE_URL_BYTES);
        let title = shown_title(
            url,
            clip(text("title").unwrap_or("").trim(), MAX_FACE_TITLE_BYTES),
        );
        let icon = text("icon");
        let shown = text("favicon");
        let favicon = text("id")
            .filter(|_| !pinned.is_empty())
            .and_then(|id| pinned_site_mark(id, pinned, url, shown, icon))
            .unwrap_or_else(|| favicon_of(url, shown, icon, &title));
        TabFace {
            url: SharedString::from(url.to_owned()),
            pinned: SharedString::from(pinned.to_owned()),
            favicon,
            title: SharedString::from(title),
            custom_icon: icon.is_some_and(|icon| !icon.trim().is_empty()),
            active: flag("active").unwrap_or(false),
            selected: flag("selected").unwrap_or(false),
            sleeping: flag("asleep").unwrap_or(false) || flag("discarded").unwrap_or(false),
            unloaded: flag("unloaded").unwrap_or(false),
            audible: flag("audible").unwrap_or(false),
            muted: flag("muted").unwrap_or(false),
            loading: flag("loading").unwrap_or(false),
            unread: props
                .get("unreadCount")
                .and_then(serde_json::Value::as_f64)
                .filter(|count| count.is_finite() && *count >= 1.0)
                .and_then(|count| ardia_state::unread::unread_count(count as u64, false)),
            hoverable: flag("hoverable").unwrap_or(true),
        }
    }

    fn tile_letter(&self) -> String {
        tile_letters::pinned_site_letter(&self.url, &self.pinned, &self.title)
    }

    fn shown_unread(&self, settings: &Settings) -> Option<&Unread> {
        self.unread.as_ref().filter(|_| {
            !self.url.is_empty() && ardia_state::unread::is_unread_shown(settings, &self.url)
        })
    }

    fn speaker(&self) -> Option<Icon> {
        if self.muted {
            Some(Icon::SpeakerSlash)
        } else if self.audible {
            Some(Icon::Speaker)
        } else {
            None
        }
    }
}

fn shown_title(url: &str, title: &str) -> String {
    let mut tab = ardia_state::tabs::Tab::new(
        ardia_state::TabId::new("shell-face"),
        ardia_state::WindowId::new("shell-face"),
        ardia_state::ProfileId::default_profile(),
        url,
        0,
    );
    tab.title = title.to_owned();
    crate::window::chrome::display_title(&tab)
}

pub(super) fn face_width(cx: &WidgetContext<'_>, fallback: f32) -> f32 {
    let (low, high) = FACE_WIDTH_RANGE;
    finite(cx.prop_f64("width"), low, high, fallback)
}

pub(super) fn named(id: &gpui::ElementId, part: &str) -> gpui::ElementId {
    SharedString::from(format!("{id:?}-{part}")).into()
}

pub(super) fn window_look(window: &Window) -> Option<ChromeLook> {
    chrome_look::of(window.window_handle().window_id())
}

pub(super) fn unstyled(cx: &WidgetContext<'_>) -> AnyElement {
    styled(div(), cx.style).into_any_element()
}

pub(super) fn face_glyph(
    face: &TabFace,
    look: &Look,
    side: f32,
    cx: &WidgetContext<'_>,
) -> AnyElement {
    favicon_element(&face.favicon, side, &look.p, cx.image_loader)
}

pub struct PinnedTileWidget;

impl NativeWidget for PinnedTileWidget {
    fn props_type(&self) -> &str {
        tab_face_props!("selected?: boolean")
    }

    fn doc(&self) -> Option<&str> {
        Some(
            "Draws a pinned tab tile exactly as the sidebar's pinned grid does, in the window's current theme, from plain tab data. Pass a tab from `ardia/tabs` straight in: a tile whose tab has left its `homeUrl` keeps that site's letter and icon, as the sidebar's tiles do. `width` is in sidebar points and defaults to the grid's minimum tile width.",
        )
    }

    fn render(&self, cx: WidgetContext<'_>, window: &mut Window, _: &mut App) -> AnyElement {
        let Some(kit) = window_look(window) else {
            return unstyled(&cx);
        };
        let face = TabFace::tile(cx.props);
        let width = face_width(&cx, pinned_grid::MIN_TILE);
        let tile = tile_element(&face, &kit, cx.id.clone(), width, &cx, false)
            .debug_selector(|| "shell-pinned-tile".to_owned());
        styled(tile, cx.style).into_any_element()
    }
}

pub(super) fn tile_style(kit: &ChromeLook) -> pinned_grid::TileStyle {
    pinned_grid::TileStyle {
        quiet: kit.minimalism,
        tokens: row_look::tokens_for(kit.look.ink()),
        mode: kit.settings.shown_selected_top_app(),
    }
}

pub(super) fn tile_element(
    face: &TabFace,
    kit: &ChromeLook,
    id: gpui::ElementId,
    width: f32,
    cx: &WidgetContext<'_>,
    under_folder_badge: bool,
) -> gpui::Stateful<gpui::Div> {
    let look = kit.look.ink();
    let style = tile_style(kit);
    let theme = IconTheme::Default;
    let selection =
        (face.active && !style.quiet).then(|| pinned_grid::selected_face(theme, look, style.mode));
    let bare = !kit.settings.closed_top_app_tiles && face.unloaded;
    let marks = row_look::marks_for(&kit.settings, face.unloaded, face.sleeping, bare);
    let glyph =
        if style.quiet && kit.settings.minimalism_pinned_icons != MinimalismPinnedIcons::Logos {
            pinned_grid::letter_face(
                look,
                style.tokens,
                face.tile_letter(),
                width,
                face.active,
                face.sleeping,
            )
        } else {
            pinned_grid::tile_glyph(
                look,
                width,
                pinned_grid::TileGlyph {
                    favicon: &face.favicon,
                    selection,
                    custom_icon: face.custom_icon,
                    dimmed: marks.icon_dimmed(),
                    tab: None,
                },
                face_glyph(face, look, look.icon_points(16.), cx),
                None,
            )
        };
    pinned_grid::tile_face(
        id,
        width,
        look,
        style,
        pinned_grid::TileState {
            seat: None,
            active: face.active,
            selected: face.selected && !face.active,
            bare,
            hover: if face.hoverable { None } else { Some(false) },
            selection,
            theme,
            glass_group: SHELL_TILE_GLASS_GROUP,
            backdrop: None,
            transition: None,
        },
    )
    .child(glyph)
    .children(tile_status(face, look, kit, under_folder_badge))
}

fn tile_status(
    face: &TabFace,
    look: &Look,
    kit: &ChromeLook,
    under_folder_badge: bool,
) -> Option<AnyElement> {
    let speaker = face.speaker();
    let unread = face
        .shown_unread(&kit.settings)
        .filter(|_| kit.settings.show_top_app_badges);
    if speaker.is_none() && unread.is_none() {
        return None;
    }
    let (box_w, box_h) = row_look::TILE_STATUS_BOX;
    let corners = row_look::tile_status_corners(under_folder_badge);
    Some(
        div()
            .absolute()
            .inset_0()
            .when_some(speaker, |this, glyph| {
                this.child(
                    row_look::at_tile_corner(div().absolute(), corners.speaker)
                        .w(px(box_w))
                        .h(px(box_h))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(
                            glyph,
                            row_look::TILE_STATUS_SPEAKER,
                            look.p.text_secondary,
                        )),
                )
            })
            .when_some(unread, |this, unread| {
                this.child(tile_unread(unread, look.p.dark))
            })
            .into_any_element(),
    )
}

pub struct TabRowWidget;

impl NativeWidget for TabRowWidget {
    fn props_type(&self) -> &str {
        tab_face_props!("selected?: boolean", "loading?: boolean", "depth?: number")
    }

    fn doc(&self) -> Option<&str> {
        Some(
            "Draws a sidebar tab row exactly as the vertical tab list does, in the window's current theme, from plain tab data. Pass a tab from `ardia/tabs` straight in. `depth` indents the row like a nested group. Without `width` the row fills its container.",
        )
    }

    fn render(&self, cx: WidgetContext<'_>, window: &mut Window, _: &mut App) -> AnyElement {
        let Some(kit) = window_look(window) else {
            return unstyled(&cx);
        };
        let face = TabFace::of(cx.props);
        let look = kit.look.ink();
        let quiet = kit.minimalism;
        let depth = finite(cx.prop_f64("depth"), 0.0, MAX_FACE_DEPTH, 0.0).floor();
        let selected = face.selected && !face.active;
        let fill = row_look::row_fill_for(look, quiet, face.active, selected);
        let glow = if fill.glow {
            row_look::selected_glow_for(look, &kit.settings, quiet)
        } else {
            Vec::new()
        };
        let marks = row_look::marks_for(&kit.settings, face.unloaded, face.sleeping, false)
            .lifted(face.active);
        let lift = row_look::favicon_lift(look, &face.favicon);
        let ink = if face.active {
            look.p.text_selected
        } else {
            look.p.text_tab
        };
        let title_ink = marks.title_ink(row_look::title_color_for(look, quiet, face.active));
        let side = row_look::icon_size_for(look, quiet);
        let unread = face.shown_unread(&kit.settings);
        let row = tab_row::paint_row(
            tab_row::row_frame(cx.id.clone(), depth * sidebar::GROUP_INDENT),
            fill,
            glow,
            face.hoverable,
            None,
        )
        .debug_selector(|| "shell-tab-row".to_owned())
        .map(|row| match cx.prop_f64("width") {
            Some(_) => row.w(px(face_width(&cx, 0.0))),
            None => row.w_full(),
        })
        .child(
            div()
                .flex_none()
                .relative()
                .when(marks.icon_dimmed(), |this| {
                    this.opacity(marks.icon_opacity(&lift))
                })
                .children(row_look::favicon_chip(&lift, side))
                .child(face_glyph(&face, look, side, &cx)),
        )
        .children(face.speaker().map(|glyph| {
            let (w, h) = tab_row::STATUS_GLYPH_FRAME;
            div()
                .flex_none()
                .ml(px(-tab_row::TITLE_GAP + tab_row::STATUS_GAP))
                .w(px(look.points(w)))
                .h(px(look.icon_points(h)))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(
                    glyph,
                    look.points(crate::primitives::tokens::icon_size::L),
                    look.p.text_tab,
                ))
        }))
        .child(tab_row::row_title_label(
            face.title.clone(),
            title_ink,
            look,
            quiet,
        ))
        .when(face.loading || unread.is_some(), |row| {
            row.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .when(face.loading, |this| {
                        this.child(
                            div()
                                .flex_none()
                                .mr(px(row_look::SPACE_XXS))
                                .child(spinner(sidebar::SPINNER_SIZE, look.p.text_secondary)),
                        )
                    })
                    .when_some(unread, |this, unread| {
                        this.child(
                            div()
                                .flex_none()
                                .ml(px(crate::primitives::unread::UNREAD_INLINE_GAP))
                                .child(unread_count(unread, Some(ink), look.p.dark)),
                        )
                    }),
            )
        });
        styled(row, cx.style).into_any_element()
    }
}

pub struct StripTabWidget;

impl NativeWidget for StripTabWidget {
    fn props_type(&self) -> &str {
        tab_face_props!()
    }

    fn doc(&self) -> Option<&str> {
        Some(
            "Draws a horizontal tab strip chip exactly as the top tab bar does, in the window's current theme, from plain tab data. Pass a tab from `ardia/tabs` straight in. `width` is in strip points and defaults to the widest chip; narrow inactive chips show only the favicon.",
        )
    }

    fn render(&self, cx: WidgetContext<'_>, window: &mut Window, _: &mut App) -> AnyElement {
        let Some(kit) = window_look(window) else {
            return unstyled(&cx);
        };
        let face = TabFace::of(cx.props);
        let width = face_width(&cx, strip_layout::MAX_CHIP);
        let look = if face.active {
            kit.look.surface()
        } else {
            kit.look.ink()
        };
        let p = &look.p;
        let compact = tab_strip::chip_compact(face.active, width);
        let marks = row_look::marks_for(&kit.settings, face.unloaded, face.sleeping, false)
            .lifted(face.active);
        let lift = if face.active {
            tab_strip::selected_chip_lift(look, &face.favicon, None, None, tab_strip::floating())
        } else {
            row_look::favicon_lift(look, &face.favicon)
        };
        let ink = marks.title_ink(if face.active {
            p.tab_selected_text
        } else {
            p.text_tab
        });
        let chip = tab_strip::chip_row(
            p,
            SharedString::from(format!("{:?}-chip", cx.id)),
            !face.active && face.hoverable,
            compact.then(|| (width - strip_layout::FAVICON) / 2.0),
        )
        .child(
            div()
                .flex_none()
                .relative()
                .when(marks.icon_dimmed(), |this| {
                    this.opacity(marks.icon_opacity(&lift))
                })
                .children(row_look::favicon_chip(&lift, strip_layout::FAVICON))
                .child(face_glyph(&face, look, strip_layout::FAVICON, &cx))
                .when_some(face.speaker().filter(|_| compact), |this, glyph| {
                    this.child(
                        tab_strip::speaker_badge_disc(hsla(look.theme.window_tint[0])).child(
                            div()
                                .size(px(strip_layout::AUDIO_BADGE - 2.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(tab_strip::speaker_badge_symbol(
                                    matches!(glyph, Icon::SpeakerSlash),
                                    p.text_tab,
                                )),
                        ),
                    )
                }),
        )
        .when_some(face.speaker().filter(|_| !compact), |this, glyph| {
            this.child(
                div()
                    .flex_none()
                    .ml(px(strip_layout::CHIP_LABEL_GAP))
                    .size(px(strip_layout::FAVICON))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(glyph, 11., p.text_tab)),
            )
        })
        .when(!compact, |this| {
            this.child(tab_strip::chip_title(face.title.clone(), ink, width))
        });
        let shell = tab_strip::chip_shell(cx.id.clone(), width)
            .debug_selector(|| "shell-strip-tab".to_owned())
            .when(face.active, |this| {
                this.child(tab_strip::selected_chip_shape(p, width, None, None))
            })
            .child(chip);
        styled(shell, cx.style).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::favicon::pinned_tile_face;
    use serde_json::json;

    #[test]
    fn a_plugin_tab_spreads_straight_into_a_face() {
        let face = TabFace::of(&json!({
            "id": "t1",
            "windowId": "w1",
            "url": "https://example.com/inbox",
            "title": "Inbox",
            "favicon": null,
            "active": true,
            "audible": true,
            "muted": false,
            "discarded": false,
            "unreadCount": 4,
            "lastActiveAt": 1
        }));
        assert_eq!(face.title.as_ref(), "Inbox");
        assert!(face.active);
        assert!(!face.selected);
        assert!(face.hoverable);
        assert_eq!(face.unread, Some(Unread::Count("4".to_owned())));
        assert!(matches!(face.speaker(), Some(Icon::Speaker)));
    }

    #[test]
    fn a_pinned_tile_keeps_its_pinned_sites_letter_and_icon_while_its_tab_is_elsewhere() {
        let notion = "https://www.notion.so/";
        let notion_icon = "https://www.notion.so/notion.ico";
        let google = "https://accounts.google.com/signin";
        let google_icon = "https://accounts.google.com/google.ico";
        let props = |id: &str, url: &str, favicon: Option<&str>| {
            json!({
                "id": id,
                "url": url,
                "title": "Sign in - Google Accounts",
                "favicon": favicon,
                "pinKind": "tile",
                "homeUrl": notion
            })
        };
        let mut drawn = ardia_state::tabs::Tab::new(
            ardia_state::TabId::new("tile-9023"),
            ardia_state::WindowId::from("win-1"),
            ardia_state::ProfileId::default_profile(),
            notion,
            0,
        );
        drawn.pin = Some(ardia_state::model::TabPin::TILE);
        drawn.pinned_url = Some(notion.to_owned());
        drawn.favicon = Some(notion_icon.to_owned());
        drawn.pinned_favicon = Some(
            ardia_state::tabs::PinnedFavicon {
                host: ardia_state::omnibox::url::host_of(notion),
                icon: Some(notion_icon.to_owned()),
            }
            .into(),
        );
        assert_eq!(pinned_tile_face(&drawn), None);
        let remembered = favicon_of(notion, Some(notion_icon), None, "");

        let home = props("tile-9023", notion, Some(notion_icon));
        assert_eq!(TabFace::tile(&home).tile_letter(), "N");
        assert_eq!(TabFace::tile(&home).favicon, TabFace::of(&home).favicon);
        let away = props("tile-9023", google, Some(google_icon));
        let tile = TabFace::tile(&away);
        assert_eq!(tile.tile_letter(), "N");
        assert_eq!(tile.favicon, remembered);
        assert_eq!(
            TabFace::of(&away).favicon,
            favicon_of(google, Some(google_icon), None, "")
        );

        let mut stale = away.clone();
        stale["homeUrl"] = json!("https://example.org/");
        assert_eq!(TabFace::tile(&stale).favicon, TabFace::of(&away).favicon);
        let loading = props("tile-9023", notion, None);
        assert_eq!(TabFace::tile(&loading).favicon, remembered);
        let returning = props("tile-9023", notion, Some(google_icon));
        assert_eq!(TabFace::tile(&returning).favicon, remembered);
        assert_eq!(
            TabFace::of(&returning).favicon,
            favicon_of(notion, Some(google_icon), None, "")
        );
        let unseen = props("tile-unseen", google, Some(google_icon));
        assert_eq!(TabFace::tile(&unseen).tile_letter(), "N");
        assert_eq!(TabFace::tile(&unseen).favicon, TabFace::of(&unseen).favicon);

        let mut row = away.clone();
        row["pinKind"] = json!("row");
        assert_eq!(TabFace::tile(&row).tile_letter(), "G");
        assert_eq!(TabFace::tile(&row).favicon, TabFace::of(&row).favicon);
        for home in [json!(null), json!(""), json!("about:blank")] {
            let mut unhomed = away.clone();
            unhomed["homeUrl"] = home;
            assert_eq!(TabFace::tile(&unhomed).tile_letter(), "G");
            assert_eq!(
                TabFace::tile(&unhomed).favicon,
                TabFace::of(&unhomed).favicon
            );
        }
    }

    #[test]
    fn faces_read_the_same_state_the_sidebar_shows() {
        let muted = TabFace::of(&json!({ "audible": false, "muted": true }));
        assert!(
            matches!(muted.speaker(), Some(Icon::SpeakerSlash)),
            "a muted tab shows the slashed speaker even when silent"
        );
        assert!(TabFace::of(&json!({})).speaker().is_none());
        assert_eq!(
            TabFace::of(&json!({ "unreadCount": 250 })).unread,
            Some(Unread::Count("99+".to_owned()))
        );
        for none in [json!(0), json!(0.5), json!(-3), json!("7")] {
            assert_eq!(TabFace::of(&json!({ "unreadCount": none })).unread, None);
        }
        assert!(!TabFace::of(&json!({ "hoverable": false })).hoverable);
    }

    #[test]
    fn a_face_reads_sleeping_and_unloaded_apart_like_the_sidebar() {
        let slept = TabFace::of(&json!({ "asleep": true, "discarded": false }));
        assert!(
            slept.sleeping && !slept.unloaded,
            "a slept pinned tab from ardia/tabs is asleep with discarded false"
        );
        let discarded = TabFace::of(&json!({ "discarded": true }));
        assert!(discarded.sleeping && !discarded.unloaded);
        let unloaded = TabFace::of(&json!({ "unloaded": true }));
        assert!(unloaded.unloaded && !unloaded.sleeping);
        let awake = TabFace::of(&json!({}));
        assert!(!awake.sleeping && !awake.unloaded);
        for face in [
            PinnedTileWidget.props_type(),
            TabRowWidget.props_type(),
            StripTabWidget.props_type(),
        ] {
            assert!(
                face.contains("asleep?: boolean; unloaded?: boolean"),
                "{face}"
            );
        }
    }

    #[test]
    fn a_face_hides_unread_counts_wherever_the_sidebar_would() {
        let mut settings = Settings::default();
        let face = TabFace::of(&json!({ "url": "https://mail.example/", "unreadCount": 2 }));
        settings.show_unread_counts = false;
        assert_eq!(
            face.shown_unread(&settings),
            None,
            "counts are switched off"
        );
        settings.show_unread_counts = true;
        assert_eq!(
            face.shown_unread(&settings),
            Some(&Unread::Count("2".to_owned()))
        );
        settings.unread_hidden_sites = vec!["mail.example".to_owned()];
        assert_eq!(face.shown_unread(&settings), None, "the site is hidden");
        settings.unread_hidden_sites.clear();
        let nowhere = TabFace::of(&json!({ "unreadCount": 2 }));
        assert_eq!(nowhere.shown_unread(&settings), None, "a face with no page");
    }

    #[test]
    fn an_untitled_face_names_itself_like_the_sidebar_and_long_text_is_clipped() {
        for (url, title) in [
            ("https://www.example.com/a/", "  "),
            ("https://example.com/a", ""),
            ("", ""),
            ("about:blank", "about:blank"),
            ("https://example.com/a", " Inbox\nUnread "),
        ] {
            let mut tab = ardia_state::tabs::Tab::new(
                ardia_state::TabId::new("t"),
                ardia_state::WindowId::new("w"),
                ardia_state::ProfileId::default_profile(),
                url,
                0,
            );
            tab.title = title.trim().to_owned();
            assert_eq!(
                TabFace::of(&json!({ "url": url, "title": title })).title,
                crate::window::chrome::tab_title(&tab),
                "{url:?} titled {title:?}"
            );
        }
        let untitled = TabFace::of(&json!({ "url": "https://example.com/a", "title": "  " }));
        assert_eq!(untitled.title.as_ref(), "example.com/a");
        assert_eq!(TabFace::of(&json!({})).title.as_ref(), "New Tab");
        let long = "é".repeat(MAX_FACE_TITLE_BYTES);
        let clipped = TabFace::of(&json!({ "title": long }));
        assert!(clipped.title.len() <= MAX_FACE_TITLE_BYTES);
        assert!(clipped.title.chars().all(|c| c == 'é'));
        let huge = format!("https://example.com/{}", "a".repeat(MAX_FACE_URL_BYTES));
        assert!(TabFace::of(&json!({ "url": huge })).url.len() <= MAX_FACE_URL_BYTES);
    }

    #[test]
    fn every_face_declares_the_shared_tab_props() {
        let faces: [&dyn NativeWidget; 3] = [&PinnedTileWidget, &TabRowWidget, &StripTabWidget];
        for face in faces {
            let props = face.props_type();
            for field in [
                "url?: string",
                "title?: string",
                "favicon?: string | null",
                "active?: boolean",
                "unreadCount?: number",
                "width?: number",
            ] {
                assert!(props.contains(field), "{props} declares {field}");
            }
            assert!(props.starts_with("{ ") && props.ends_with(" }"), "{props}");
            assert!(face.events().is_empty());
            assert!(!face.accepts_children());
        }
        assert!(TabRowWidget.props_type().contains("depth?: number"));
    }
}
