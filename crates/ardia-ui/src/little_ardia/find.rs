use ardia_state::tabs::FindState;
use ardia_state::{Action, TabId, Topics};
use ardia_theme::FieldSurface;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, AppContext, Context, Entity, IntoElement, ParentElement, Styled, Window, deferred,
    div,
};

use super::LittleArdiaWindowView;
use crate::HostCommand;
use crate::content::find_bar::{
    FindMemory, FindPane, ReplaceRow, find_bar, find_bar_rect, find_font,
};
use crate::msg::FindMsg;
use crate::primitives::text_input::{InputEvent, InputStyle, SubmitKind, TextInput};
use crate::scale::px;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;

pub struct LittleFind {
    pub input: Entity<TextInput>,
    pub replace: Entity<TextInput>,
    memory: FindMemory,
}

impl LittleFind {
    pub fn new(cx: &mut Context<LittleArdiaWindowView>) -> Self {
        LittleFind {
            input: cx.new(|cx| TextInput::new(crate::content::find_bar::FIND_PLACEHOLDER, cx)),
            replace: cx.new(|cx| TextInput::new(crate::content::find_bar::REPLACE_PLACEHOLDER, cx)),
            memory: FindMemory::default(),
        }
    }
}

pub fn little_find_bar(
    c: &Chrome,
    find: &LittleFind,
    tab: &ardia_state::tabs::Tab,
    page: Rect,
    toasts: Option<gpui::Stateful<gpui::Div>>,
) -> AnyElement {
    let corner_plate = crate::window::caption_buttons::page_corner_plate(c.layout);
    let bar = find_bar(
        c,
        FindPane {
            in_flow: toasts.is_some(),
            ..find
                .memory
                .pane(&tab.id, page, corner_plate, Some(&find.input))
        },
        &tab.live.find,
        Some(ReplaceRow {
            input: &find.replace,
            draft: None,
            note: c.host.replace_note(&tab.id),
        }),
    );
    let Some(toasts) = toasts else {
        return bar;
    };
    let top = find_bar_rect(page, corner_plate).y;
    div()
        .absolute()
        .left(px(page.x))
        .top(px(top))
        .w(px(page.w))
        .max_h(px((page.bottom() - top).max(0.)))
        .flex()
        .flex_col()
        .gap(px(ardia_theme::layout::panel::POPOVER_MARGIN))
        .child(bar)
        .child(deferred(toasts.relative().left_0().top_0().flex_none()).with_priority(2))
        .into_any_element()
}

pub fn toasts_under_find(
    toasts: gpui::Stateful<gpui::Div>,
    slide: f32,
    swipe_alpha: f32,
) -> gpui::Stateful<gpui::Div> {
    toasts
        .mb(px(slide))
        .when(swipe_alpha < 1.0, |toasts| toasts.opacity(swipe_alpha))
}

impl LittleArdiaWindowView {
    pub(super) fn redraw_for_replace_note(&self, cx: &mut Context<Self>) {
        if self
            .state
            .active_tab(self.window_id.as_str())
            .is_some_and(|tab| tab.live.find.open && tab.live.find.replace)
        {
            cx.notify();
        }
    }

    pub(super) fn sync_find(
        &mut self,
        little: &ardia_state::windows::BrowserWindow,
        cx: &mut Context<Self>,
    ) {
        let live = little.active_tab();
        let Some(draft) = self.find.memory.sync(
            &self.state,
            self.find.replace.read(cx).text(),
            live.cloned(),
            &little.tab_ids,
        ) else {
            return;
        };
        let query = live
            .and_then(|id| self.state.tab(id.as_str()))
            .map(|tab| tab.live.find.query.clone())
            .unwrap_or_default();
        self.find
            .input
            .update(cx, |input, cx| input.reset_text(query, cx));
        self.find
            .replace
            .update(cx, |input, cx| input.reset_text(draft, cx));
    }

    fn find_style(&self) -> InputStyle {
        InputStyle::command(&self.look, FieldSurface::PopoverField, find_font())
    }

    fn active_find(&self) -> Option<(TabId, FindState)> {
        self.state
            .active_tab(self.window_id.as_str())
            .filter(|tab| !tab.url.is_empty())
            .map(|tab| (tab.id.clone(), tab.live.find.clone()))
    }

    pub(crate) fn use_selection_for_find(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = self.host.selection_for_find(tab.clone());
        cx.spawn_in(window, async move |view, cx| {
            let Some(query) = read
                .await
                .ok()
                .flatten()
                .and_then(|text| crate::content::find_bar::selection_query(&text))
            else {
                return;
            };
            let _ = view.update_in(cx, |view, window, cx| {
                if view.active_find().is_some_and(|(active, _)| active == tab) {
                    view.find(FindMsg::OpenWith(query), window, cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn find(&mut self, find: FindMsg, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab, state)) = self.active_find() else {
            return;
        };
        match find {
            FindMsg::Open | FindMsg::OpenReplace | FindMsg::OpenWith(_) => {
                if !state.open {
                    ardia_telemetry::counts::count("find_opens");
                }
                let query = match &find {
                    FindMsg::OpenWith(query) => query.clone(),
                    _ => state.query.clone(),
                };
                let replace = match &find {
                    FindMsg::OpenReplace => true,
                    FindMsg::OpenWith(_) => state.replace,
                    _ => false,
                };
                if state.open && state.replace && !replace {
                    ardia_telemetry::counts::count("find_replace_closed_by_find");
                }
                let fresh = query != state.query;
                self.host.dispatch(Action::SetFind {
                    tab: tab.clone(),
                    find: FindState {
                        open: true,
                        replace,
                        count: if fresh { None } else { state.count },
                        active: if fresh { 0 } else { state.active },
                        query: query.clone(),
                    },
                });
                self.find.memory.reveal_query(&tab);
                if !query.is_empty() {
                    self.host.send(HostCommand::FindInPage {
                        tab,
                        query: query.clone(),
                        forward: true,
                    });
                }
                self.sync(Topics::ALL, window, cx);
                let style = self.find_style();
                self.find
                    .replace
                    .update(cx, |input, cx| input.set_style(style, cx));
                self.find.input.update(cx, |input, cx| {
                    input.set_style(style, cx);
                    input.set_text(query, true, cx);
                });
                crate::window::keyboard_claim::focus_field(
                    &self.find.input,
                    &self.host,
                    window,
                    cx,
                );
                return;
            }
            FindMsg::Close => {
                self.host.send(HostCommand::StopFinding(tab.clone()));
                self.host.dispatch(Action::SetFind {
                    tab,
                    find: FindState {
                        open: false,
                        count: None,
                        active: 0,
                        ..state
                    },
                });
                self.refocus_page(window, cx);
            }
            FindMsg::Replace { all } => {
                if !state.query.is_empty() {
                    let replacement = self.find.replace.read(cx).text().to_owned();
                    self.host.send(HostCommand::ReplaceInPage {
                        tab,
                        query: state.query,
                        replacement,
                        all,
                    });
                }
            }
            FindMsg::Next | FindMsg::Previous if state.query.is_empty() => {
                self.find(FindMsg::OpenWith(String::new()), window, cx);
                return;
            }
            FindMsg::Next | FindMsg::Previous => {
                ardia_telemetry::counts::count("find_steps");
                self.host.send(HostCommand::FindInPage {
                    tab,
                    query: state.query,
                    forward: find == FindMsg::Next,
                });
            }
        }
        self.sync(Topics::ALL, window, cx);
    }

    pub(crate) fn on_find_input(
        &mut self,
        input: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Changed { .. } => {
                let Some((tab, state)) = self.active_find() else {
                    return;
                };
                let query = input.read(cx).text().to_owned();
                if query.is_empty() {
                    self.host.send(HostCommand::StopFinding(tab.clone()));
                }
                self.host.dispatch(Action::SetFind {
                    tab: tab.clone(),
                    find: FindState {
                        open: true,
                        count: None,
                        active: 0,
                        query: query.clone(),
                        ..state
                    },
                });
                if !query.is_empty() {
                    self.host.send(HostCommand::FindInPage {
                        tab,
                        query,
                        forward: true,
                    });
                }
                self.sync(Topics::ALL, window, cx);
            }
            InputEvent::Submit(SubmitKind::Shift) => self.find(FindMsg::Previous, window, cx),
            InputEvent::Submit(_) => self.find(FindMsg::Next, window, cx),
            InputEvent::Cancel => self.find(FindMsg::Close, window, cx),
            InputEvent::Up | InputEvent::Down | InputEvent::Tab => {}
        }
    }

    pub(crate) fn on_replace_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Submit(_) => self.find(FindMsg::Replace { all: false }, window, cx),
            InputEvent::Cancel => self.find(FindMsg::Close, window, cx),
            _ => {}
        }
    }
}
