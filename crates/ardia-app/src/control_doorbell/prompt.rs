use std::collections::HashMap;
use std::sync::Arc;

use crate::control_doorbell::{PromptResult, Question, TITLE, shown_window_unavailable};
use crate::coordinator::AppCoordinator;

struct OpenPrompt {
    coordinator: std::sync::Weak<AppCoordinator>,
    window: gpui::AnyWindowHandle,
    fallback: Option<gpui::EntityId>,
}

thread_local! {
    static OPEN_PROMPTS: std::cell::RefCell<HashMap<u64, OpenPrompt>> =
        std::cell::RefCell::new(HashMap::new());
}

fn settle_open_prompt(ask: u64, result: PromptResult) {
    let opened = OPEN_PROMPTS.with(|open| open.borrow_mut().remove(&ask));
    if let Some(coordinator) = opened.and_then(|open| open.coordinator.upgrade()) {
        coordinator.answer_control_peer(ask, result);
    }
}

fn prompt_buttons(question: &Question) -> Vec<gpui::PromptButton> {
    let cancel = question.cancel_choice();
    question
        .titles()
        .into_iter()
        .enumerate()
        .map(|(index, title)| {
            if index == cancel {
                gpui::PromptButton::cancel(title)
            } else {
                gpui::PromptButton::new(title)
            }
        })
        .collect()
}

pub fn present(
    coordinator: &Arc<AppCoordinator>,
    question: Question,
    window: Option<ardia_state::WindowId>,
    cx: &mut gpui::App,
) {
    let ask = question.ask;
    let policy = coordinator.control_policy();
    let parent = (!shown_window_unavailable(coordinator.config().background, &policy))
        .then_some(window)
        .flatten()
        .and_then(|window| coordinator.gpui_window(&window));
    let buttons = prompt_buttons(&question);
    let message = question.message();
    let asked = parent.and_then(|handle| {
        handle
            .update(cx, |_, window, cx| {
                let previous = window.active_prompt_id();
                let answer = window.prompt(
                    gpui::PromptLevel::Warning,
                    TITLE,
                    Some(&message),
                    &buttons,
                    cx,
                );
                let fallback = window.active_prompt_id().filter(|id| Some(*id) != previous);
                (answer, handle, fallback)
            })
            .ok()
    });
    let Some((answer, window, fallback)) = asked else {
        let _counting = question.asked_under.enter();
        coordinator.answer_control_peer(ask, PromptResult::Unshown);
        return;
    };
    OPEN_PROMPTS.with(|open| {
        open.borrow_mut().insert(
            ask,
            OpenPrompt {
                coordinator: Arc::downgrade(coordinator),
                window,
                fallback,
            },
        );
    });
    let count = buttons.len();
    let carried = question.asked_under;
    cx.spawn(async move |_| {
        let choice = answer.await.ok().filter(|index| *index < count);
        let _counting = carried.enter();
        settle_open_prompt(ask, PromptResult::Chose(choice));
    })
    .detach();
}

pub fn dismiss(ask: u64, cx: &mut gpui::App) {
    if let Some(open) = OPEN_PROMPTS.with(|prompts| prompts.borrow_mut().remove(&ask)) {
        if let Some(id) = open.fallback {
            let _ = open
                .window
                .update(cx, |_, window, cx| window.dismiss_prompt(id, cx));
        }
        if let Some(coordinator) = open.coordinator.upgrade() {
            coordinator.answer_control_peer(ask, PromptResult::Chose(None));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_prompt_offers_the_mac_choices_with_the_last_one_as_cancel() {
        for remember in [true, false] {
            let question = Question {
                ask: 1,
                name: "ardia".into(),
                signed_by: "Not signed".into(),
                path: "/usr/bin/ardia".into(),
                identifier: "ardia".into(),
                remember,
                deadline: 0.0,
                asked_under: crate::counted::carried(),
            };
            let buttons = prompt_buttons(&question);
            let labels: Vec<&str> = buttons.iter().map(|b| b.label().as_ref()).collect();
            assert_eq!(labels, question.titles());
            let cancels: Vec<usize> = (0..buttons.len())
                .filter(|&index| buttons[index].is_cancel())
                .collect();
            assert_eq!(cancels, vec![question.cancel_choice()]);
        }
    }
}
