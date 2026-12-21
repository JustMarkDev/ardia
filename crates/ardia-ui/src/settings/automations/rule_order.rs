use std::cmp::Ordering;

use ardia_state::air_traffic::AirTrafficConfig;
use gpui::{
    AnyElement, App, Context, Hsla, IntoElement, ParentElement, Pixels, Point, Render, RenderOnce,
    SharedString, StyleRefinement, Styled, Window, div, prelude::*,
};

use crate::look::Palette;
use crate::primitives::icons::{Icon, symbol_icon};
use crate::primitives::tokens::space;
use crate::primitives::tokens::typography::TextRole;
use crate::scale::px;
use crate::settings::SettingsWindowView;

use super::parts::command;
use super::rules::{config, store};

pub fn moved(config: &AirTrafficConfig, id: &str, up: bool) -> Option<AirTrafficConfig> {
    let from = config.rules.iter().position(|r| r.id == id)?;
    let to = if up { from.checked_sub(1)? } else { from + 1 };
    if to >= config.rules.len() {
        return None;
    }
    let mut next = config.clone();
    next.rules.swap(from, to);
    Some(next)
}

pub fn move_rule(view: &SettingsWindowView, argument: &str) {
    let Some((id, direction)) = argument.rsplit_once('=') else {
        return;
    };
    if let Some(config) = moved(&config(view), id, direction == "up") {
        store(view, config);
    }
}

pub fn place_rule(view: &SettingsWindowView, argument: &str) {
    let Some((id, index)) = argument.rsplit_once('=') else {
        return;
    };
    let Ok(index) = index.parse() else {
        return;
    };
    let mut config = config(view);
    if config.place(id, index) {
        store(view, config);
    }
}

pub fn handle(p: &Palette) -> impl IntoElement {
    symbol_icon("line.3.horizontal", Icon::LineThree, 13., p.text_tertiary)
}

#[derive(Clone)]
pub struct RuleDrag {
    id: String,
    index: usize,
    title: SharedString,
    grab: Point<Pixels>,
    p: Palette,
}

impl Render for RuleDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.p;
        TextRole::Body
            .apply(div())
            .ml(self.grab.x - px(24.))
            .mt(self.grab.y - px(15.))
            .max_w(px(420.))
            .px(px(space::L))
            .py(px(space::S))
            .rounded(px(crate::primitives::tokens::radius::panel()))
            .bg(p.popover_fill)
            .border(px(1.))
            .border_color(p.popover_border)
            .shadow(crate::primitives::tokens::shadows(
                &crate::primitives::tokens::shadow::POPOVER,
                p.dark,
            ))
            .text_color(p.text)
            .truncate()
            .child(self.title.clone())
    }
}

fn drop_line(style: StyleRefinement, from: usize, to: usize, color: Hsla) -> StyleRefinement {
    let line = px(2.);
    match from.cmp(&to) {
        Ordering::Less => style.border_b(line).border_color(color),
        Ordering::Greater => style.border_t(line).border_color(color),
        Ordering::Equal => style,
    }
}

pub fn cancel_drag(window: &mut Window, cx: &mut App) -> bool {
    cx.active_drag_value::<RuleDrag>().is_some() && cx.stop_active_drag(window)
}

#[derive(IntoElement)]
struct DropTarget {
    id: String,
    index: usize,
    accent: Hsla,
}

impl RenderOnce for DropTarget {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, index, accent } = self;
        if cx.active_drag_value::<RuleDrag>().is_none() {
            return gpui::Empty.into_any_element();
        }
        div()
            .id(SharedString::from(format!("rule-drop:{id}")))
            .debug_selector(move || format!("rule-drop:{id}"))
            .absolute()
            .inset_0()
            .drag_over::<RuleDrag>(move |style, drag, _, _| {
                drop_line(style, drag.index, index, accent)
            })
            .into_any_element()
    }
}

pub fn draggable(
    view: &SettingsWindowView,
    id: &str,
    index: usize,
    title: SharedString,
    row: AnyElement,
) -> AnyElement {
    let p = view.look.p;
    let emit = view.emit.clone();
    div()
        .id(SharedString::from(format!("rule-drag:{id}")))
        .relative()
        .cursor_grabbing()
        .hover(|style| style.cursor_grab())
        .child(row)
        .child(DropTarget {
            id: id.to_owned(),
            index,
            accent: p.accent,
        })
        .on_drag(
            RuleDrag {
                id: id.to_owned(),
                index,
                title,
                grab: Point::default(),
                p,
            },
            |drag, grab, _, cx| {
                let mut ghost = drag.clone();
                ghost.grab = grab;
                cx.new(|_| ghost)
            },
        )
        .on_drop(move |drag: &RuleDrag, window, cx| {
            emit.send(
                command("rulePlace", &format!("{}={index}", drag.id)),
                window,
                cx,
            )
        })
        .into_any_element()
}
