use std::collections::HashMap;

use crate::primitives::a11y::Accessible;
use crate::scale::px;
use ardia_state::tabs::Tab;
pub use ardia_state::tile_letters::{MAX, MAX_LENGTH, clean_tile_letters};
use ardia_state::{BrowserState, TabId};
use gpui::{
    AnchoredPositionMode, AnyElement, App, Bounds, Context, Entity, FontWeight, Hsla, IntoElement,
    MouseButton, ParentElement, Pixels, Render, RenderOnce, Styled, Window, anchored, canvas,
    deferred, div, point, prelude::*,
};

use crate::look::Palette;
use crate::msg::{Emit, Msg};
use crate::primitives::controls::{shadow, text_field_box};
use crate::primitives::text_input::{InputEvent, InputStyle, TextInput};
use crate::primitives::theme_bridge::hsla;
use crate::primitives::tokens::space;
use crate::window::chrome::Chrome;

pub const WIDTH: f32 = 236.0;
pub const PAD: f32 = ardia_theme::tokens::space::M;
pub const GAP: f32 = ardia_theme::tokens::space::M;
pub const ANCHOR_GAP: f32 = ardia_theme::tokens::space::S;
pub const WINDOW_MARGIN: f32 = ardia_theme::tokens::space::M;
pub const RADIUS: f32 = ardia_theme::tokens::radius::PANEL;
const SECOND_LEVEL: [&str; 9] = ["co", "com", "net", "org", "gov", "edu", "ac", "ne", "or"];
const SECOND_LEVEL_GO: &str = "go";

fn is_letter(ch: char) -> bool {
    ch.is_alphabetic() && !matches!(ch as u32, 0x115F | 0x1160 | 0x3164 | 0xFFA0)
}

fn first_letter(text: &str) -> Option<String> {
    text.chars()
        .find(|c| is_letter(*c))
        .map(|c| c.to_uppercase().collect())
}

fn site_name(host: &str) -> String {
    let labels: Vec<&str> = host.split('.').filter(|l| !l.is_empty()).collect();
    if labels.len() < 2 {
        return host.to_owned();
    }
    let second = labels[labels.len() - 2];
    let suffix =
        if labels.len() > 2 && (SECOND_LEVEL.contains(&second) || second == SECOND_LEVEL_GO) {
            2
        } else {
            1
        };
    labels
        .get(labels.len() - 1 - suffix)
        .map_or_else(|| host.to_owned(), |l| (*l).to_owned())
}

pub fn tile_letter_of(url: &str, title: &str) -> String {
    let host = if url.is_empty() {
        String::new()
    } else {
        site_name(&ardia_state::omnibox::url::display_host(
            &ardia_state::omnibox::url::host_of(url),
        ))
    };
    let from_host = host
        .chars()
        .next()
        .filter(|c| is_letter(*c))
        .and_then(|_| first_letter(&host));
    from_host
        .or_else(|| first_letter(title))
        .unwrap_or_else(|| "•".to_owned())
}

fn site_letter_of(tab: &Tab) -> String {
    pinned_site_letter(
        &tab.url,
        tab.pin_home(),
        tab.custom_title.as_deref().unwrap_or(&tab.title),
    )
}

pub fn pinned_site_letter(url: &str, pinned: &str, title: &str) -> String {
    let site = if ardia_state::omnibox::url::host_of(pinned).is_empty() {
        url
    } else {
        pinned
    };
    tile_letter_of(site, title)
}

pub fn tile_letters_of(tab: &Tab) -> String {
    tab.tile_letters
        .as_deref()
        .and_then(clean_tile_letters)
        .unwrap_or_else(|| site_letter_of(tab))
}

pub fn letters_face(letters: String) -> gpui::Div {
    div()
        .debug_selector(|| format!("tile-letter-face:{letters}"))
        .child(letters)
}

pub fn tab_letters_face(tab: &Tab) -> gpui::Div {
    letters_face(tile_letters_of(tab))
}

pub fn shows_tile_letters(state: &BrowserState, tab: &Tab) -> bool {
    state.settings.minimalism_mode
        && state.settings.minimalism_pinned_icons
            == ardia_state::settings::MinimalismPinnedIcons::Letters
        && tab.pin.as_ref().is_some_and(|p| p.is_tile())
}

pub fn menu_items(
    state: &BrowserState,
    tab: &Tab,
) -> Vec<crate::popovers::context_menu::MenuEntry> {
    use crate::popovers::context_menu::MenuItem;
    use crate::primitives::icons::Icon;
    if !shows_tile_letters(state, tab) {
        return Vec::new();
    }
    let mut out = vec![
        MenuItem::new("letters", "Change Letters…")
            .icon(Icon::TextFormat)
            .msg(Msg::TileLetters(Some(tab.id.clone())))
            .entry(),
    ];
    if tab.tile_letters.is_some() {
        out.push(
            MenuItem::new("resetLetters", "Reset Letters")
                .icon(Icon::Undo)
                .msg(Msg::Count("tile_letters_reset"))
                .msg(Msg::Store(ardia_state::Action::SetTileLetters {
                    tab: tab.id.clone(),
                    letters: None,
                }))
                .entry(),
        );
    }
    out
}

pub fn letters_hint(draft: &str, site_letter: &str) -> String {
    match (!draft.trim().is_empty())
        .then(|| clean_tile_letters(draft))
        .flatten()
    {
        Some(shown) => format!("The tile shows “{shown}”."),
        None if site_letter.is_empty() => {
            format!("Up to {MAX}. Leave it empty for the site’s letter.")
        }
        None => format!("Up to {MAX}. Leave it empty for the site’s letter, “{site_letter}”."),
    }
}

pub fn place(anchor: Option<(f32, f32, f32, f32)>, room: (f32, f32), height: f32) -> (f32, f32) {
    let (x, y, w, h) = anchor.unwrap_or((room.0 / 2.0, WINDOW_MARGIN, 0.0, 0.0));
    let left = (x + w / 2.0 - WIDTH / 2.0)
        .min(room.0 - WINDOW_MARGIN - WIDTH)
        .max(WINDOW_MARGIN);
    let below = y + h + ANCHOR_GAP;
    let above = y - ANCHOR_GAP - height;
    let preferred = if below + height > room.1 - WINDOW_MARGIN && above >= WINDOW_MARGIN {
        above
    } else {
        below
    };
    let top = preferred
        .min(room.1 - WINDOW_MARGIN - height)
        .max(WINDOW_MARGIN);
    (top, left)
}

crate::window::forget::window_state! {
    static OPEN: HashMap<String, TabId>;
    static ANCHORS: HashMap<(String, TabId), Bounds<Pixels>>;
}

pub fn open(window: &str, tab: Option<TabId>) {
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        match tab {
            Some(tab) => {
                o.insert(window.to_owned(), tab);
            }
            None => {
                o.remove(window);
            }
        }
    });
}

pub fn open_tab(window: &str) -> Option<TabId> {
    OPEN.with(|o| o.borrow().get(window).cloned())
}

pub fn anchor_probe(window: &str, tab: &TabId) -> AnyElement {
    let key = (window.to_owned(), tab.clone());
    canvas(
        move |bounds, _, _| {
            ANCHORS.with(|a| a.borrow_mut().insert(key.clone(), bounds));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

pub struct LettersView {
    window_key: String,
    tab: TabId,
    site_letter: String,
    input: Entity<TextInput>,
    emit: Emit,
    p: Palette,
    panel: Hsla,
    panel_border: Hsla,
    shadow_alpha: f32,
    _events: gpui::Subscription,
}

impl LettersView {
    fn close(&self, window: &mut Window) {
        open(&self.window_key, None);
        window.refresh();
    }

    fn commit(&self, window: &mut Window, cx: &mut App) {
        let text = self.input.read(cx).text().to_owned();
        let letters = clean_tile_letters(&text);
        ardia_telemetry::counts::count(if letters.is_some() {
            "tile_letters_set"
        } else {
            "tile_letters_reset"
        });
        self.emit.send(
            Msg::Store(ardia_state::Action::SetTileLetters {
                tab: self.tab.clone(),
                letters,
            }),
            window,
            cx,
        );
        self.close(window);
    }
}

impl Render for LettersView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.p;
        let draft = self.input.read(cx).text().to_owned();
        let pill = |id: &'static str, title: &'static str, primary: bool| {
            let height = ardia_theme::tokens::pill_height::CHIP;
            let fill: Hsla = if primary { p.accent } else { p.control };
            let ink: Hsla = if primary { p.on_accent } else { p.text };
            div()
                .id(id)
                .a11y_button(title)
                .debug_selector(move || format!("tile-letters-{id}"))
                .h(px(height))
                .px(px(ardia_theme::tokens::space::L))
                .rounded(px(ardia_theme::tokens::capsule(height)))
                .bg(fill)
                .text_color(ink)
                .text_size(px(crate::primitives::tokens::type_size::small()))
                .font_weight(FontWeight::MEDIUM)
                .flex()
                .items_center()
                .cursor_pointer()
                .child(title)
        };
        crate::content::web_slot::page_hole_shell(div().id("tile-letters"), RADIUS)
            .debug_selector(|| "tile-letters".into())
            .occlude()
            .w(px(WIDTH))
            .p(px(PAD))
            .rounded(px(RADIUS))
            .bg(self.panel)
            .border(px(0.5))
            .border_color(self.panel_border)
            .shadow(vec![shadow(
                Hsla::black().opacity(self.shadow_alpha),
                8.,
                40.,
            )])
            .flex()
            .flex_col()
            .gap(px(GAP))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(crate::primitives::tokens::type_size::small()))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(crate::i18n::t("Tile Letters")),
            )
            .child(text_field_box(&self.input, &p, false).child(self.input.clone()))
            .child(
                div()
                    .debug_selector(|| format!("tile-letters-site:{}", self.site_letter))
                    .text_size(px(crate::primitives::tokens::type_size::caption()))
                    .text_color(p.text_tertiary)
                    .child(letters_hint(&draft, &self.site_letter)),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(space::S))
                    .child(
                        pill("cancel", "Cancel", false)
                            .on_click(cx.listener(|view, _, window, _| view.close(window))),
                    )
                    .child(
                        pill("done", "Done", true)
                            .on_click(cx.listener(|view, _, window, cx| view.commit(window, cx))),
                    ),
            )
    }
}

pub fn tile_letters_panel(c: &Chrome) -> Option<AnyElement> {
    let key = c.window.id.as_str().to_owned();
    let tab_id = open_tab(&key)?;
    let tab = c.state.tab(tab_id.as_str())?.clone();
    let anchor = ANCHORS.with(|a| a.borrow().get(&(key.clone(), tab.id.clone())).copied());
    Some(
        LettersSlot {
            key,
            site_letter: site_letter_of(&tab),
            own: tab.tile_letters.clone().unwrap_or_default(),
            tab: tab.id.clone(),
            anchor,
            emit: c.emit.clone(),
            p: *c.p,
            panel: hsla(c.look.theme.roles.panel),
            panel_border: hsla(c.look.theme.roles.panel_border),
            shadow_alpha: c.look.theme.roles.panel_shadow_opacity,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct LettersSlot {
    key: String,
    tab: TabId,
    site_letter: String,
    own: String,
    anchor: Option<Bounds<Pixels>>,
    emit: Emit,
    p: Palette,
    panel: Hsla,
    panel_border: Hsla,
    shadow_alpha: f32,
}

impl RenderOnce for LettersSlot {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state_key = gpui::ElementId::Name(
            format!("tile-letters:{}:{}", self.key, self.tab.as_str()).into(),
        );
        let LettersSlot {
            key,
            tab,
            site_letter,
            own,
            anchor,
            emit,
            p,
            panel,
            panel_border,
            shadow_alpha,
        } = self;
        let view: Entity<LettersView> = window.use_keyed_state(state_key, cx, {
            let key = key.clone();
            move |window, cx| {
                let input = cx.new(|cx| {
                    let mut input = TextInput::new(site_letter.clone(), cx);
                    input.set_style(
                        InputStyle {
                            caret: p.text,
                            selection: p.row_selected,
                            ..InputStyle::palette(&p)
                        },
                        cx,
                    );
                    input.set_text(own, true, cx);
                    input
                });
                crate::primitives::text_input::focus_input(&input, window, cx);
                {
                    let events = cx.subscribe_in(
                        &input,
                        window,
                        |view: &mut LettersView, _, event: &InputEvent, window, cx| match event {
                            InputEvent::Submit(_) => view.commit(window, cx),
                            InputEvent::Cancel => view.close(window),
                            InputEvent::Changed { .. } => cx.notify(),
                            _ => {}
                        },
                    );
                    LettersView {
                        window_key: key,
                        tab,
                        site_letter,
                        input,
                        emit,
                        p,
                        panel,
                        panel_border,
                        shadow_alpha,
                        _events: events,
                    }
                }
            }
        });
        let room = (
            crate::scale::points(window.viewport_size().width),
            crate::scale::points(window.viewport_size().height),
        );
        let anchor_pts = anchor.map(|b| {
            (
                crate::scale::points(b.origin.x),
                crate::scale::points(b.origin.y),
                crate::scale::points(b.size.width),
                crate::scale::points(b.size.height),
            )
        });
        let (top, left) = place(anchor_pts, room, PANEL_HEIGHT);
        let scale = crate::scale::current();
        let scrim_key = key;
        deferred(
            crate::primitives::controls::PushButton::on_press(
                "tile-letters-scrim",
                "Cancel",
                move |w, _| {
                    open(&scrim_key, None);
                    w.refresh();
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .w(window.viewport_size().width)
            .h(window.viewport_size().height)
            .child(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(point(gpui::px(left * scale), gpui::px(top * scale)))
                    .child(view),
            ),
        )
        .with_priority(3)
    }
}

pub const PANEL_HEIGHT: f32 = 132.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_site_letter_comes_from_the_registrable_name() {
        assert_eq!(tile_letter_of("https://mail.google.com/", "Inbox"), "G");
        assert_eq!(tile_letter_of("https://www.bbc.co.uk/news", "News"), "B");
        assert_eq!(tile_letter_of("", "hello"), "H");
        assert_eq!(tile_letter_of("", "123"), "•");
    }

    #[test]
    fn a_tile_keeps_its_pinned_sites_letter_while_its_tab_is_on_another_site() {
        use ardia_state::model::TabPin;
        use ardia_state::{ProfileId, WindowId};
        let tile = |url: &str, pinned: Option<&str>| {
            let mut tab = Tab::new(
                TabId::new("t"),
                WindowId::new("w"),
                ProfileId::default_profile(),
                url,
                0,
            );
            tab.title = "Sign in - Google Accounts".into();
            tab.pin = Some(TabPin::Tile { folder: None });
            tab.pinned_url = pinned.map(str::to_owned);
            tab
        };
        let away = tile(
            "https://accounts.google.com/signin",
            Some("https://www.notion.so/"),
        );
        assert_eq!(tile_letters_of(&away), "N");
        assert_eq!(
            tile_letters_of(&tile(
                "https://www.notion.so/home",
                Some("https://www.notion.so/")
            )),
            "N"
        );
        assert_eq!(
            tile_letters_of(&tile("https://accounts.google.com/signin", Some(""))),
            "G",
            "a tile with no pinned address names the site its tab is on"
        );
        assert_eq!(
            tile_letters_of(&tile("https://accounts.google.com/signin", None)),
            "G"
        );
        assert_eq!(
            tile_letters_of(&tile("https://www.notion.so/home", Some("about:blank"))),
            "N",
            "a pinned address with no host leaves the letter to the site the tab is on"
        );
        let mut lettered = away;
        lettered.tile_letters = Some("wk".into());
        assert_eq!(tile_letters_of(&lettered), "WK");
        assert_eq!(
            site_letter_of(&lettered),
            "N",
            "the letter editor offers the pinned site's letter"
        );
    }

    #[test]
    fn letters_are_cleaned_to_two_visible_uppercase_clusters() {
        assert_eq!(clean_tile_letters("ab c"), Some("AB".into()));
        assert_eq!(clean_tile_letters("  "), None);
        assert_eq!(clean_tile_letters("x\u{200B}y"), Some("XY".into()));
        assert_eq!(clean_tile_letters("👍🏽ok"), Some("👍🏽O".into()));
    }

    #[test]
    fn the_hint_names_what_the_tile_will_show() {
        assert_eq!(letters_hint("gh", "G"), "The tile shows “GH”.");
        assert_eq!(
            letters_hint("", "G"),
            "Up to 2. Leave it empty for the site’s letter, “G”."
        );
    }

    #[test]
    fn the_panel_sits_under_its_tile_and_flips_above_near_the_bottom() {
        assert_eq!(
            place(Some((10., 60., 55., 41.)), (800., 600.), 132.),
            (107., 8.)
        );
        let (top, _) = place(Some((10., 500., 55., 41.)), (800., 600.), 132.);
        assert_eq!(top, 500. - 6. - 132.);
    }
}
