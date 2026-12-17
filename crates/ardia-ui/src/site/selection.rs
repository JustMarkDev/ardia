use ardia_state::TabId;
use ardia_theme::tokens::space;
use gpui::{
    AnimationExt, AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Styled,
    TextRun, Window, div, font, prelude::*,
};

use crate::look::ui_font;
use crate::msg::Msg;
use crate::primitives::controls::{PUSH_GLYPH_BOX, PushButton};
use crate::primitives::icons::Icon;
use crate::primitives::tokens::type_size;
use crate::scale::px;
use crate::site::SiteMsg;
use crate::site::model::{self, PageSelection, SiteAnswer, selection_place_clear_of};
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;

pub fn search_label_width(window: &mut Window) -> f32 {
    label_width(window, crate::i18n::text("Search"))
}

fn label_width(window: &mut Window, text: SharedString) -> f32 {
    let style = font(ui_font());
    let run = TextRun {
        len: text.len(),
        font: style,
        color: crate::primitives::theme_bridge::hsla(ardia_theme::RgbaColor::BLACK),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    f32::from(
        window
            .text_system()
            .shape_line(
                text,
                px(type_size::body()),
                std::slice::from_ref(&run),
                None,
            )
            .width,
    )
}

pub fn bar_width(label: f32) -> f32 {
    space::XS * 2.0 + space::ML * 2.0 + PUSH_GLYPH_BOX + space::XS + label
}

#[derive(IntoElement)]
pub struct SelectionBar {
    body: AnyElement,
    selection: PageSelection,
    zoom: f32,
    page: Rect,
    corner_plate: Option<Rect>,
    key: SharedString,
}

impl RenderOnce for SelectionBar {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let width = bar_width(search_label_width(window));
        let plate = self.corner_plate.map(|plate| {
            Rect::new(
                plate.x - self.page.x,
                plate.y - self.page.y,
                plate.w,
                plate.h,
            )
        });
        let Some(place) = selection_place_clear_of(
            self.selection.rect,
            self.zoom,
            (self.page.w, self.page.h),
            width,
            plate,
        ) else {
            return div().into_any_element();
        };
        let lift = if place.above { 3.0 } else { -3.0 };
        div()
            .absolute()
            .left(px(self.page.x + place.x))
            .top(px(self.page.y + place.y))
            .child(
                div().child(self.body).with_animation(
                    gpui::ElementId::Name(self.key),
                    gpui::Animation::new(crate::primitives::tokens::duration::base())
                        .with_easing(|t| crate::primitives::tokens::Curve::Enter.ease(t)),
                    move |el, t| el.opacity(t).mt(px(lift * (1.0 - t))),
                ),
            )
            .into_any_element()
    }
}

pub fn selection_popover(
    c: &Chrome,
    tab: &TabId,
    zoom: f64,
    page: Rect,
    shown: Option<&(TabId, PageSelection)>,
) -> Option<AnyElement> {
    let (owner, selection) = shown?;
    if owner != tab || !c.state.settings.show_selection_search {
        return None;
    }
    let engine = c.state.default_search_engine().name;
    let quoted = model::quoted_selection(&selection.text);
    let text = selection.text.clone();
    let emit = c.emit.clone();
    let tab_id = tab.clone();
    let dismiss = {
        let emit = emit.clone();
        let tab_id = tab_id.clone();
        move |_: &gpui::ScrollEvent, window: &mut Window, cx: &mut App| {
            emit.send(
                Msg::Site(SiteMsg::Answer(
                    tab_id.clone(),
                    SiteAnswer::DismissSelection,
                )),
                window,
                cx,
            )
        }
    };
    let click = move |event: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
        let modifiers = event.modifiers();
        emit.send(
            Msg::Site(SiteMsg::Answer(
                tab_id.clone(),
                SiteAnswer::SearchSelection {
                    text: text.clone(),
                    platform: crate::keybindings::primary_held(&modifiers),
                    shift: modifiers.shift,
                    alt: modifiers.alt,
                },
            )),
            window,
            cx,
        )
    };
    let search = div().debug_selector(|| "selection-search".into()).child(
        PushButton::new("selection-search", "Search", c.p)
            .icon(Icon::Search)
            .tooltip(format!("Search {engine} for “{quoted}”"))
            .on_click(click),
    );
    let body =
        c.p.command_panel("selection-bar", ardia_theme::tokens::radius::card())
            .debug_selector(|| "selection-bar".into())
            .on_scroll(dismiss)
            .h(px(model::SELECTION_BAR_HEIGHT))
            .p(px(space::XS))
            .flex()
            .flex_row()
            .items_center()
            .child(search)
            .into_any_element();
    Some(
        SelectionBar {
            body,
            selection: selection.clone(),
            zoom: zoom as f32,
            page,
            corner_plate: crate::window::caption_buttons::page_corner_plate(c.layout),
            key: format!("selection-bar:{}:{}", selection.rect.x, selection.rect.y).into(),
        }
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_is_padded_around_the_search_button() {
        assert_eq!(bar_width(40.0), 4.0 * 2.0 + 10.0 * 2.0 + 13.0 + 4.0 + 40.0);
    }

    #[gpui::test]
    fn the_search_label_is_measured_in_the_language_it_shows(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let locale = crate::i18n::Locale::SimplifiedChinese;
        let shown = crate::i18n::lookup(locale, "Search").expect("Search is translated");
        let (measured, translated, english) = cx.update(|window, _| {
            crate::i18n::with_locale(locale, || {
                (
                    search_label_width(window),
                    label_width(window, SharedString::new_static(shown)),
                    label_width(window, SharedString::new_static("Search")),
                )
            })
        });
        assert_ne!(translated, english);
        assert_eq!(measured, translated);
    }
}
