use std::cell::Cell;
use std::rc::Rc;

use ardia_shell::{NativeWidget, WidgetContext};
use gpui::{
    AnyElement, App, Bounds, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels,
    SharedString, StatefulInteractiveElement, Window, div, prelude::FluentBuilder,
};
use serde_json::json;

use crate::look::Look;
use crate::primitives::icons::{Icon, icon, symbol_icon};
use crate::scale::points;
use crate::sidebar::{hover_card, peek_backdrop};
use crate::window::chrome::{CardPage, TabHoverCard};

use super::clip;
use super::favicon_element;
use super::styled;
use super::tab_faces::{MAX_FACE_URL_BYTES, TabFace, named, tile_style, unstyled, window_look};

pub const MAX_CARD_ACTIONS: usize = 8;
pub const MAX_ACTION_ID_BYTES: usize = 256;
pub const MAX_ACTION_LABEL_BYTES: usize = 64;
pub const MAX_ACTION_ICON_BYTES: usize = 128;
const ACTION_GLYPH: f32 = 13.0;

#[derive(Debug, PartialEq)]
struct CardAction {
    id: SharedString,
    icon: Option<SharedString>,
    label: SharedString,
    active: bool,
}

impl CardAction {
    fn all(props: &serde_json::Value) -> Vec<CardAction> {
        props
            .get("actions")
            .and_then(serde_json::Value::as_array)
            .map(|actions| {
                actions
                    .iter()
                    .filter_map(CardAction::of)
                    .take(MAX_CARD_ACTIONS)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn of(action: &serde_json::Value) -> Option<CardAction> {
        let text = |name: &str| action.get(name).and_then(serde_json::Value::as_str);
        let id = clip(text("id")?, MAX_ACTION_ID_BYTES);
        if id.is_empty() {
            return None;
        }
        let icon = text("icon")
            .map(|icon| icon.trim())
            .map(|icon| icon.strip_prefix("symbol:").unwrap_or(icon))
            .map(|icon| clip(icon, MAX_ACTION_ICON_BYTES))
            .filter(|icon| !icon.is_empty());
        Some(CardAction {
            id: SharedString::from(id.to_owned()),
            icon: icon.map(|icon| SharedString::from(icon.to_owned())),
            label: SharedString::from(
                clip(text("label").unwrap_or("").trim(), MAX_ACTION_LABEL_BYTES).to_owned(),
            ),
            active: action
                .get("active")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
        })
    }
}

fn action_glyph(name: Option<&SharedString>, color: Hsla) -> AnyElement {
    match name.map(|name| (name, Icon::from_symbol(name))) {
        Some((_, Some(glyph))) => icon(glyph, ACTION_GLYPH, color).into_any_element(),
        Some((name, None)) => {
            symbol_icon(name.clone(), Icon::Globe, ACTION_GLYPH, color).into_any_element()
        }
        None => div().into_any_element(),
    }
}

fn home_url(props: &serde_json::Value) -> Option<&str> {
    props
        .get("homeUrl")
        .and_then(serde_json::Value::as_str)
        .map(|url| clip(url, MAX_FACE_URL_BYTES))
}

fn card_frame(
    bounds: Option<Bounds<Pixels>>,
    window: &Window,
) -> ([f32; 2], crate::window::layout::Rect) {
    let viewport = window.viewport_size();
    (
        [points(viewport.width), points(viewport.height)],
        peek_backdrop::measured_panel(bounds, [0.0, 0.0], hover_card::WIDTH),
    )
}

pub struct TabHoverCardWidget;

impl NativeWidget for TabHoverCardWidget {
    fn props_type(&self) -> &str {
        "{ url?: string; title?: string; favicon?: string | null; icon?: string | null; discarded?: boolean; asleep?: boolean; homeUrl?: string | null; actions?: Array<{ id: string; label?: string; icon?: string; active?: boolean }> }"
    }

    fn events(&self) -> &[(&'static str, &'static str)] {
        &[("action", "string")]
    }

    fn doc(&self) -> Option<&str> {
        Some(
            "Draws the tab hover card exactly as the sidebar shows it, in the window's current theme: the sidebar's backdrop, the title and address, the pinned line and the sleeping note. Pass a tab from `ardia/tabs` straight in; a `homeUrl` the tab has moved away from adds the pinned line as it does for pinned tabs. `actions` adds a row of buttons drawn like the stock card's pinned-tile buttons; `icon` takes an SF Symbol name such as `\"pin\"` or `\"bookmark.fill\"`, `active` tints it, and pressing a button emits `action` with its `id`. The card does not position, show or hide itself: put it where it belongs and show it on hover from your own layout.",
        )
    }

    fn render(&self, cx: WidgetContext<'_>, window: &mut Window, app: &mut App) -> AnyElement {
        let Some(kit) = window_look(window) else {
            return unstyled(&cx);
        };
        let look: &Look = kit.look.ink();
        let face = TabFace::of(cx.props);
        let card = TabHoverCard::of_page(
            CardPage {
                url: &face.url,
                title: face.title.clone(),
                home_url: home_url(cx.props),
                sleeping: face.sleeping,
            },
            face.favicon.clone(),
            look.icon_points(16.),
            kit.settings.show_full_url_in_tab_hover_menu,
            &look.p,
        );
        let style = tile_style(&kit);
        let (glass, ink) = (style.glass(look), style.ink(&look.p));
        let listens = cx.emitter.listens("action");
        let actions: Vec<AnyElement> = CardAction::all(cx.props)
            .into_iter()
            .enumerate()
            .map(|(at, action)| {
                let color = if action.active {
                    look.p.accent
                } else {
                    look.p.icon
                };
                let emitter = cx.emitter.clone();
                let id = action.id.clone();
                hover_card::action_face(
                    named(&cx.id, &format!("action-{at}")),
                    look,
                    glass,
                    ink,
                    action_glyph(action.icon.as_ref(), color),
                    action.label,
                )
                .debug_selector(move || format!("shell-tab-hover-card-action:{id}"))
                .when(listens, |this| {
                    let id = action.id.clone();
                    this.on_click(move |_, _, _| {
                        emitter.emit("action", &json!(id.as_ref()));
                    })
                })
                .into_any_element()
            })
            .collect();
        let favicon = favicon_element(
            &face.favicon,
            look.icon_points(16.),
            &look.p,
            cx.image_loader,
        );
        let body = card.body_with(favicon).when(!actions.is_empty(), |body| {
            body.child(hover_card::action_row(actions))
        });
        let measured = window
            .use_keyed_state(cx.id.clone(), app, |_, _| {
                Rc::new(Cell::new(None::<Bounds<Pixels>>))
            })
            .read(app)
            .clone();
        let (frame_window, frame) = card_frame(measured.get(), window);
        let panel = div()
            .id(cx.id.clone())
            .debug_selector(|| "shell-tab-hover-card".to_owned())
            .child(hover_card::bounds_probe(move |bounds| {
                measured.replace(Some(bounds))
            }));
        let card = crate::sidebar::peek_backdrop::hover_card_surface(
            panel,
            look,
            frame_window,
            frame,
            hover_card::painted_backdrop(&kit.window_key),
            body,
        );
        styled(card, cx.style).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_reads_its_buttons_from_plain_data_and_skips_the_ones_it_cannot_name() {
        let actions = CardAction::all(&json!({
            "actions": [
                { "id": "pin", "icon": "pin", "label": "Pin" },
                { "id": "mark", "icon": "symbol:bookmark.fill", "label": "Bookmark", "active": true },
                { "label": "No id" },
                { "id": "", "label": "Empty id" },
                "not an action",
                { "id": "bare" }
            ]
        }));
        assert_eq!(
            actions,
            vec![
                CardAction {
                    id: "pin".into(),
                    icon: Some("pin".into()),
                    label: "Pin".into(),
                    active: false,
                },
                CardAction {
                    id: "mark".into(),
                    icon: Some("bookmark.fill".into()),
                    label: "Bookmark".into(),
                    active: true,
                },
                CardAction {
                    id: "bare".into(),
                    icon: None,
                    label: "".into(),
                    active: false,
                },
            ]
        );
        assert!(CardAction::all(&json!({})).is_empty());
    }

    #[test]
    fn a_card_holds_a_bounded_row_of_bounded_buttons() {
        let many: Vec<_> = (0..MAX_CARD_ACTIONS * 2)
            .map(|at| json!({ "id": format!("a{at}"), "label": "x".repeat(MAX_ACTION_LABEL_BYTES * 2) }))
            .collect();
        let actions = CardAction::all(&json!({ "actions": many }));
        assert_eq!(actions.len(), MAX_CARD_ACTIONS);
        assert!(
            actions
                .iter()
                .all(|action| action.label.len() <= MAX_ACTION_LABEL_BYTES)
        );
        let long = CardAction::of(&json!({ "id": "é".repeat(MAX_ACTION_ID_BYTES) })).unwrap();
        assert!(long.id.len() <= MAX_ACTION_ID_BYTES);
        assert!(long.id.chars().all(|c| c == 'é'));
    }

    #[test]
    fn stock_card_button_icons_resolve_to_the_stock_glyphs() {
        for (name, glyph) in [
            ("pin", Icon::Pin),
            ("pin.slash", Icon::PinSlash),
            ("bookmark", Icon::Bookmark),
            ("bookmark.fill", Icon::BookmarkFill),
            ("rectangle.split.2x1", Icon::Split),
            ("pip", Icon::PictureInPicture),
            ("arrow.uturn.backward", Icon::Undo),
        ] {
            assert_eq!(Icon::from_symbol(name), Some(glyph), "{name}");
        }
    }

    #[test]
    fn the_card_declares_its_props_and_its_action_event() {
        let props = TabHoverCardWidget.props_type();
        for field in [
            "url?: string",
            "homeUrl?: string | null",
            "discarded?: boolean",
            "actions?: Array<{ id: string;",
        ] {
            assert!(props.contains(field), "{props} declares {field}");
        }
        assert_eq!(TabHoverCardWidget.events(), &[("action", "string")]);
        assert!(!TabHoverCardWidget.accepts_children());
    }
}
