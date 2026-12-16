use futures::channel::oneshot;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement, PromptResponse, Render, SharedString, Styled, Subscription, Window, div,
    prelude::*,
};

use crate::host::TextPrompt;
use crate::look::{Palette, ui_font};
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::controls::{ButtonKind, PushButton, text_field_box};
use crate::primitives::sheets::{Dialog, dialog_title};
use crate::primitives::text_input::{InputEvent, InputStyle, TextInput};
use crate::primitives::tokens::{SheetSize, line_height, space, type_size};
use crate::scale::px;

pub const CONFIRMED: usize = 0;
pub const CANCELLED: usize = 1;

pub struct TextPromptView {
    title: SharedString,
    message: SharedString,
    confirm: SharedString,
    field: Entity<TextInput>,
    answer: Option<oneshot::Sender<Option<String>>>,
    p: Palette,
    _field_events: Subscription,
}

impl TextPromptView {
    pub fn new(
        prompt: &TextPrompt,
        p: Palette,
        answer: oneshot::Sender<Option<String>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let value = prompt.value.clone();
        let label = SharedString::from(prompt.title.clone());
        let field = cx.new(|cx| {
            let mut field = TextInput::new(prompt.placeholder.clone(), cx);
            field.set_style(InputStyle::palette(&p), cx);
            field.set_label(label);
            if !value.is_empty() {
                field.set_text(value, true, cx);
            }
            field
        });
        let field_events = cx.subscribe(&field, |view, _, event: &InputEvent, cx| match event {
            InputEvent::Submit(_) => view.confirm(cx),
            InputEvent::Cancel => view.cancel(cx),
            _ => {}
        });
        TextPromptView {
            title: prompt.title.clone().into(),
            message: prompt.message.clone().into(),
            confirm: prompt.confirm.clone().into(),
            field,
            answer: Some(answer),
            p,
            _field_events: field_events,
        }
    }

    pub fn field(&self) -> &Entity<TextInput> {
        &self.field
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let text = entered(self.field.read(cx).text());
        self.answer_with(text, CONFIRMED, cx);
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.answer_with(None, CANCELLED, cx);
    }

    fn answer_with(&mut self, text: Option<String>, choice: usize, cx: &mut Context<Self>) {
        if let Some(answer) = self.answer.take() {
            let _ = answer.send(text);
        }
        cx.emit(PromptResponse(choice));
    }
}

impl EventEmitter<PromptResponse> for TextPromptView {}

impl Focusable for TextPromptView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.read(cx).focus_handle(cx)
    }
}

impl Render for TextPromptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.p;
        let (width, _) = crate::scale::logical_size(window.viewport_size());
        let available = width * 0.9;
        let narrow = available < SheetSize::S.width();
        let cancel = window.handler_for(&cx.entity(), |view: &mut Self, _, cx| view.cancel(cx));
        let submit = window.handler_for(&cx.entity(), |view: &mut Self, _, cx| view.confirm(cx));
        let buttons = [
            (
                CANCELLED,
                SharedString::new_static("Cancel"),
                ButtonKind::Plain,
            ),
            (CONFIRMED, self.confirm.clone(), ButtonKind::Primary),
        ]
        .into_iter()
        .map(|(index, label, kind)| {
            div()
                .debug_selector(move || format!("text-prompt-action-{index}"))
                .when(!narrow, |row| row.flex_1())
                .flex()
                .flex_col()
                .child(
                    PushButton::new(("text-prompt-action", index), label, &p)
                        .kind(kind)
                        .height(super::BUTTON_HEIGHT)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if index == CONFIRMED {
                                view.confirm(cx);
                            } else {
                                view.cancel(cx);
                            }
                        })),
                )
        });
        let dialog = Dialog::sheet(("text-prompt", cx.entity_id()), SheetSize::S, &p)
            .max_width(available)
            .when(narrow, |dialog| dialog.pad(space::L))
            .on_dismiss(cancel)
            .on_submit(submit)
            .child(dialog_title(self.title.clone(), None, None, &p))
            .when(!self.message.is_empty(), |dialog| {
                dialog.child(
                    div()
                        .mt(px(space::M))
                        .w_full()
                        .whitespace_normal()
                        .text_size(px(type_size::body()))
                        .line_height(px(line_height::PROSE_BODY))
                        .child(self.message.clone()),
                )
            })
            .child(
                text_field_box(&self.field, &p, false)
                    .debug_selector(|| "text-prompt-field".into())
                    .mt(px(space::M))
                    .w_full()
                    .child(div().flex_1().min_w_0().child(self.field.clone())),
            )
            .child(
                div()
                    .mt(px(space::XL))
                    .flex()
                    .flex_none()
                    .when(narrow, |row| row.flex_col())
                    .gap(px(space::M))
                    .children(buttons),
            );
        div()
            .id("text-prompt")
            .occlude()
            .a11y(Role::AlertDialog, self.title.clone())
            .size_full()
            .font_family(ui_font())
            .child(dialog)
    }
}

pub fn prompt_text(
    window: &mut Window,
    cx: &mut App,
    prompt: &TextPrompt,
) -> oneshot::Receiver<Option<String>> {
    let (answer, reply) = oneshot::channel();
    let prompt = prompt.clone();
    window.defer(cx, move |window, cx| {
        let p = super::window_palette(window, cx);
        let view = cx.new(|cx| TextPromptView::new(&prompt, p, answer, cx));
        drop(window.prompt_with_view(view, cx));
    });
    reply
}

fn entered(typed: &str) -> Option<String> {
    let typed = typed.trim();
    (!typed.is_empty()).then(|| typed.to_owned())
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};

    use super::*;
    use crate::primitives::text_input::bindings;

    struct Page;

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full()
        }
    }

    fn rename(value: &str) -> TextPrompt {
        TextPrompt {
            title: "Rename Folder".into(),
            message: String::new(),
            value: value.into(),
            placeholder: "Folder".into(),
            confirm: "Update".into(),
        }
    }

    fn shown(
        cx: &mut TestAppContext,
        prompt: TextPrompt,
    ) -> (&mut VisualTestContext, oneshot::Receiver<Option<String>>) {
        cx.update(|cx| cx.bind_keys(bindings()));
        let (_, cx) = cx.add_window_view(|_, _| Page);
        let reply = cx.update(|window, cx| prompt_text(window, cx, &prompt));
        cx.run_until_parked();
        (cx, reply)
    }

    fn answered(
        cx: &mut VisualTestContext,
        mut reply: oneshot::Receiver<Option<String>>,
    ) -> Option<Option<String>> {
        cx.run_until_parked();
        reply.try_recv().ok().flatten()
    }

    #[gpui::test]
    fn typing_over_the_selected_value_and_pressing_return_answers_the_new_text(
        cx: &mut TestAppContext,
    ) {
        let (cx, reply) = shown(cx, rename("Work"));
        assert!(cx.update(|window, _| window.has_active_prompt()));
        cx.simulate_input("Projects");
        cx.simulate_keystrokes("enter");
        assert_eq!(answered(cx, reply), Some(Some("Projects".into())));
        assert!(!cx.update(|window, _| window.has_active_prompt()));
    }

    #[gpui::test]
    fn escape_cancels_without_an_answer(cx: &mut TestAppContext) {
        let (cx, reply) = shown(cx, rename("Work"));
        cx.simulate_input("Projects");
        cx.simulate_keystrokes("escape");
        assert_eq!(answered(cx, reply), Some(None));
        assert!(!cx.update(|window, _| window.has_active_prompt()));
    }

    #[gpui::test]
    fn the_cancel_button_cancels_and_the_confirm_button_answers(cx: &mut TestAppContext) {
        let (cx, reply) = shown(cx, rename("Work"));
        let cancel = cx
            .debug_bounds("text-prompt-action-1")
            .expect("cancel button painted");
        cx.simulate_click(cancel.center(), gpui::Modifiers::none());
        assert_eq!(answered(cx, reply), Some(None));

        let reply = cx.update(|window, cx| prompt_text(window, cx, &rename("Work")));
        cx.run_until_parked();
        let confirm = cx
            .debug_bounds("text-prompt-action-0")
            .expect("confirm button painted");
        cx.simulate_click(confirm.center(), gpui::Modifiers::none());
        assert_eq!(answered(cx, reply), Some(Some("Work".into())));
    }

    #[gpui::test]
    fn a_blank_answer_is_no_answer_and_spaces_around_one_are_dropped(cx: &mut TestAppContext) {
        let (cx, reply) = shown(cx, rename("Work"));
        cx.simulate_keystrokes("backspace space enter");
        assert_eq!(answered(cx, reply), Some(None));

        let reply = cx.update(|window, cx| prompt_text(window, cx, &rename("Work")));
        cx.run_until_parked();
        cx.simulate_input("  Projects  ");
        cx.simulate_keystrokes("enter");
        assert_eq!(answered(cx, reply), Some(Some("Projects".into())));
    }
}
