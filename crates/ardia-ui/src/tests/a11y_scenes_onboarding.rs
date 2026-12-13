use std::sync::Arc;

use ardia_state::windows::WindowKind;
use gpui::{TestAppContext, WindowHandle};

use super::a11y_scenes::{Node, tree};
use crate::mock::MockUiHost;
use crate::onboarding::OnboardingWindowView;
use crate::onboarding::flow::QuestionId;
use crate::{UiHost, bind_global_keybindings, open_onboarding_window};

pub fn onboarding_window(
    cx: &mut TestAppContext,
) -> (Arc<MockUiHost>, WindowHandle<OnboardingWindowView>) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| open_onboarding_window(shared, cx))
        .expect("onboarding opens")
        .downcast::<OnboardingWindowView>()
        .expect("an onboarding window");
    cx.run_until_parked();
    (host, handle)
}

pub fn show_question(
    cx: &mut TestAppContext,
    handle: WindowHandle<OnboardingWindowView>,
    question: QuestionId,
) {
    handle
        .update(cx, |view, _, cx| {
            view.flow.mode = crate::onboarding::flow::SetupMode::Custom;
            let (step, sub, _) = view
                .flow
                .sections(&view.context())
                .into_iter()
                .find(|(_, _, id)| *id == question)
                .unwrap_or_else(|| panic!("{question:?} is asked"));
            view.flow.go_to(step, sub);
            cx.notify();
        })
        .expect("open");
    cx.run_until_parked();
}

pub fn spoken_on(
    cx: &mut TestAppContext,
    handle: WindowHandle<OnboardingWindowView>,
    question: QuestionId,
) -> Vec<Node> {
    show_question(cx, handle, question);
    tree(cx, handle.into())
}

pub fn intro(cx: &mut TestAppContext) -> Vec<Node> {
    let (_, handle) = onboarding_window(cx);
    handle
        .update(cx, |view, _, cx| {
            view.flow.go_to(crate::onboarding::Step::Intro, 0);
            cx.notify();
        })
        .expect("open");
    cx.run_until_parked();
    tree(cx, handle.into())
}

pub fn setup_code_entry(cx: &mut TestAppContext) -> Vec<Node> {
    let (_, handle) = onboarding_window(cx);
    show_question(cx, handle, QuestionId::Source);
    handle
        .update(cx, |view, window, cx| view.open_setup_code(window, cx))
        .expect("open");
    cx.run_until_parked();
    tree(cx, handle.into())
}

pub fn option_checks(cx: &mut TestAppContext) -> Vec<Node> {
    let (_, handle) = onboarding_window(cx);
    let mut nodes = spoken_on(cx, handle, QuestionId::TabsMore);
    nodes.extend(spoken_on(cx, handle, QuestionId::Default));
    nodes
}

pub fn option_radios_and_segments(cx: &mut TestAppContext) -> Vec<Node> {
    let (_, handle) = onboarding_window(cx);
    let mut nodes = spoken_on(cx, handle, QuestionId::Source);
    for question in [
        QuestionId::Appearance,
        QuestionId::Frame,
        QuestionId::TabsMore,
        QuestionId::LookMore,
        QuestionId::Engine,
        QuestionId::Pins,
    ] {
        nodes.extend(spoken_on(cx, handle, question));
    }
    nodes
}

pub fn primary_and_back(cx: &mut TestAppContext) -> Vec<Node> {
    let (_, handle) = onboarding_window(cx);
    let mut nodes = spoken_on(cx, handle, QuestionId::Appearance);
    nodes.extend(spoken_on(cx, handle, QuestionId::Outro));
    nodes
}
