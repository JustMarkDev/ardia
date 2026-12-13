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

const DELETE: usize = 0;
const CANCEL: usize = 1;

pub(crate) fn try_show(
    prompt: &crate::host::ConfirmationPrompt<'_>,
    window: &mut Window,
    cx: &mut App,
    title: &str,
) -> Option<futures::channel::oneshot::Receiver<usize>> {
    let warning = prompt.detail?;
    if prompt.level != gpui::PromptLevel::Critical
        || warning != super::DELETE_PROFILE_WARNING
        || prompt.buttons[DELETE].label().as_ref() != super::DELETE_PROFILE
    {
        return None;
    }
    let view = cx.new(|cx| DeleteProfile {
        focus: cx.focus_handle(),
        focus_cancel_on_open: true,
        title: title.into(),
        warning: warning.into(),
        cancel: prompt.buttons[CANCEL].label().clone(),
        delete: prompt.buttons[DELETE].label().clone(),
    });
    Some(window.prompt_with_view(view, cx))
}

struct DeleteProfile {
    focus: FocusHandle,
    focus_cancel_on_open: bool,
    title: SharedString,
    warning: SharedString,
    cancel: SharedString,
    delete: SharedString,
}

impl EventEmitter<PromptResponse> for DeleteProfile {}

impl Focusable for DeleteProfile {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DeleteProfile {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = if let Some(Some(view)) = window.root::<crate::settings::SettingsWindowView>() {
            view.read(cx).look.p
        } else if let Some(Some(view)) = window.root::<crate::BrowserWindowView>() {
            view.read(cx).look.p
        } else {
            crate::alert::default_palette(window.appearance())
        };
        if std::mem::take(&mut self.focus_cancel_on_open) {
            let focus = self.focus.clone();
            window.defer(cx, move |window, cx| {
                if focus.is_focused(window) {
                    window.focus_next_in(&focus, cx);
                }
            });
        }
        let cancel =
            |_: &mut Self, _: &mut Window, cx: &mut Context<Self>| cx.emit(PromptResponse(CANCEL));
        let button = |id: &'static str, label, kind, answer| {
            div()
                .debug_selector(move || id.into())
                .flex_1()
                .flex()
                .flex_col()
                .child(
                    PushButton::new(id, label, &p)
                        .kind(kind)
                        .height(crate::alert::BUTTON_HEIGHT)
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(PromptResponse(answer)))),
                )
        };
        let dialog = Dialog::sheet("delete-profile", SheetSize::Xs, &p)
            .on_dismiss(window.handler_for(&cx.entity(), cancel))
            .on_submit(window.handler_for(&cx.entity(), cancel))
            .child(
                div()
                    .id("delete-profile-title")
                    .debug_selector(|| "delete-profile-title".into())
                    .w_full()
                    .max_h(window.viewport_size().height * 0.4)
                    .overflow_y_scroll()
                    .whitespace_normal()
                    .child(dialog_title(self.title.clone(), None, None, &p)),
            )
            .child(
                div()
                    .debug_selector(|| "delete-profile-warning".into())
                    .mt(px(space::M))
                    .w_full()
                    .whitespace_normal()
                    .text_size(px(type_size::body()))
                    .line_height(px(line_height::PROSE_BODY))
                    .child(crate::i18n::shared(self.warning.clone())),
            )
            .child(
                div()
                    .mt(px(space::XL))
                    .flex()
                    .gap(px(space::M))
                    .child(button(
                        "profile-cancel",
                        self.cancel.clone(),
                        ButtonKind::Plain,
                        CANCEL,
                    ))
                    .child(button(
                        "profile-delete",
                        self.delete.clone(),
                        ButtonKind::Destructive,
                        DELETE,
                    )),
            );
        div()
            .id("delete-profile-prompt")
            .occlude()
            .a11y(Role::AlertDialog, self.title.clone())
            .track_focus(&self.focus)
            .size_full()
            .font_family(ui_font())
            .child(dialog)
    }
}
