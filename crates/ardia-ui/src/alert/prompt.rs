use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, IntoElement, PromptResponse, Render,
    SharedString, Window, div, prelude::*,
};

use crate::look::ui_font;
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::controls::{ButtonKind, PushButton};
use crate::primitives::sheets::{Dialog, dialog_title};
use crate::primitives::tokens::{SheetSize, line_height, space, type_size};
use crate::scale::px;

pub fn install_prompt_builder(cx: &mut App) {
    cx.set_prompt_builder(|level, title, detail, actions, handle, window, cx| {
        let view = cx.new(|cx| WindowPrompt {
            focus: cx.focus_handle(),
            focus_on_open: true,
            title: title.into(),
            detail: detail.map(SharedString::from),
            level,
            actions: actions.to_vec(),
        });
        handle.with_view(view, window, cx)
    });
}

struct WindowPrompt {
    focus: FocusHandle,
    focus_on_open: bool,
    title: SharedString,
    detail: Option<SharedString>,
    level: gpui::PromptLevel,
    actions: Vec<gpui::PromptButton>,
}

impl EventEmitter<PromptResponse> for WindowPrompt {}

impl Focusable for WindowPrompt {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for WindowPrompt {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = if let Some(Some(view)) = window.root::<crate::settings::SettingsWindowView>() {
            view.read(cx).look.p
        } else if let Some(Some(view)) = window.root::<crate::BrowserWindowView>() {
            view.read(cx).look.p
        } else if let Some(Some(view)) = window.root::<crate::little_ardia::LittleArdiaWindowView>()
        {
            view.read(cx).look.p
        } else if let Some(Some(view)) = window.root::<crate::import::ImportWindowView>() {
            view.read(cx).look.p
        } else if let Some(Some(view)) = window.root::<crate::onboarding::OnboardingWindowView>() {
            view.read(cx).look.p
        } else {
            super::default_palette(window.appearance())
        };
        if std::mem::take(&mut self.focus_on_open) {
            let focus = self.focus.clone();
            window.defer(cx, move |window, cx| {
                if focus.is_focused(window) {
                    window.focus_next_in(&focus, cx);
                }
            });
        }
        let cancel = self.actions.iter().position(gpui::PromptButton::is_cancel);
        let dismiss = cancel.or_else(|| (self.actions.len() == 1).then_some(0));
        let (width, height) = crate::scale::logical_size(window.viewport_size());
        let available = width * 0.9;
        let compact = height < ardia_theme::layout::LITTLE_ARDIA_MIN_SIZE[1];
        let gap = if compact { space::XS } else { space::M };
        let narrow = available < SheetSize::S.width();
        let stacked = self.actions.len() > 2 || narrow;
        let order = cancel
            .into_iter()
            .chain((0..self.actions.len()).filter(|&i| Some(i) != cancel));
        let destructive = cancel.is_some() && self.level == gpui::PromptLevel::Critical;
        let buttons = order.map(|index| {
            let action = &self.actions[index];
            let kind = match action {
                gpui::PromptButton::Ok(_) if destructive => ButtonKind::Destructive,
                gpui::PromptButton::Ok(_) => ButtonKind::Primary,
                _ => ButtonKind::Plain,
            };
            div()
                .debug_selector(move || format!("prompt-action-{index}"))
                .when(!stacked, |row| row.flex_1())
                .flex()
                .flex_col()
                .child(
                    PushButton::new(("prompt-action", index), action.label().clone(), &p)
                        .kind(kind)
                        .when(!compact, |button| button.height(super::BUTTON_HEIGHT))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(PromptResponse(index)))),
                )
        });
        let dialog = Dialog::sheet(("window-prompt", cx.entity_id()), SheetSize::S, &p)
            .max_width(available)
            .when(narrow, |dialog| dialog.pad(space::L))
            .when(compact, |dialog| dialog.pad(space::S))
            .when_some(dismiss, |dialog, index| {
                let cancel = move |_: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                    cx.emit(PromptResponse(index));
                };
                dialog
                    .on_dismiss(window.handler_for(&cx.entity(), cancel))
                    .on_submit(window.handler_for(&cx.entity(), cancel))
            })
            .child(
                div()
                    .id("prompt-title")
                    .debug_selector(|| "prompt-title".into())
                    .w_full()
                    .flex_none()
                    .max_h(if compact {
                        px(line_height::title() * 2.)
                    } else {
                        window.viewport_size().height * 0.4
                    })
                    .overflow_y_scroll()
                    .whitespace_normal()
                    .child(dialog_title(self.title.clone(), None, None, &p)),
            )
            .children(self.detail.clone().map(|detail| {
                div()
                    .id("prompt-detail")
                    .debug_selector(|| "prompt-detail".into())
                    .mt(px(gap))
                    .w_full()
                    .min_h_0()
                    .overflow_y_scroll()
                    .whitespace_normal()
                    .text_size(px(type_size::body()))
                    .line_height(px(line_height::PROSE_BODY))
                    .child(crate::i18n::shared(detail))
            }))
            .child(
                div()
                    .mt(px(if compact { gap } else { space::XL }))
                    .flex()
                    .flex_none()
                    .when(stacked, |row| row.flex_col())
                    .gap(px(gap))
                    .children(buttons),
            );
        div()
            .id("window-prompt")
            .occlude()
            .a11y(Role::AlertDialog, self.title.clone())
            .track_focus(&self.focus)
            .size_full()
            .font_family(ui_font())
            .child(dialog)
    }
}
