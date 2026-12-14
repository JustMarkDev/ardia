use ardia_state::Action;
use ardia_state::actions::ProfilePatch;
use ardia_state::settings::SettingsPatch;
use ardia_theme::ProfileColor;
use ardia_theme::tokens::{radius, space};
use gpui::{
    AnyElement, Context, Entity, FontWeight, IntoElement, ParentElement, SharedString, Styled,
    Subscription, Window, div, img, prelude::*,
};

use super::OnboardingWindowView;
use super::flow::{QuestionId, Step};
use super::parts::{self, BUTTON_HEIGHT};
use super::setup_code::{self, SetupChoices};
use super::source::app_icon;
use crate::primitives::text_input::{InputEvent, InputStyle, TextInput, focus_input};
use crate::scale::px;

pub const CODE_FIELD_HEIGHT: f32 = 44.0;
pub const LINES_CARD_WIDTH: f32 = 260.0;

pub enum SetupCode {
    Entering {
        input: Entity<TextInput>,
        error: Option<&'static str>,
        _subscription: Subscription,
    },
    Applied(Vec<String>),
}

impl OnboardingWindowView {
    pub(crate) fn open_setup_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ink = self.ink();
        let input = cx.new(|cx| {
            let mut input = TextInput::new(format!("{}…", setup_code::SETUP_CODE_PREFIX), cx);
            input.set_label("Setup code");
            input.set_style(
                InputStyle {
                    text: ink.title,
                    placeholder: ink.steps,
                    caret: ink.title,
                    selection: ink.tile_border_selected,
                    ..InputStyle::default()
                },
                cx,
            );
            input
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Changed { .. } => {
                    if let Some(SetupCode::Entering { error, .. }) = &mut this.setup_code {
                        *error = None;
                    }
                    cx.notify();
                }
                InputEvent::Submit(_) if !input.read(cx).text().trim().is_empty() => {
                    this.apply_setup_code(window, cx);
                }
                _ => {}
            },
        );
        focus_input(&input, window, cx);
        self.setup_code = Some(SetupCode::Entering {
            input,
            error: None,
            _subscription: subscription,
        });
        cx.notify();
    }

    pub(crate) fn close_setup_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.setup_code = None;
        window.focus(&self.focus_handle_of(), cx);
        cx.notify();
    }

    pub(crate) fn apply_setup_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(SetupCode::Entering { input, .. }) = &self.setup_code else {
            return;
        };
        let text = input.read(cx).text().to_owned();
        match setup_code::decode(&text) {
            Ok(choices) => {
                self.apply_choices(&choices);
                let lines = setup_code::describe(&choices);
                self.adopt_choices(&choices, lines.clone());
                self.setup_code = Some(SetupCode::Applied(lines));
                window.focus(&self.focus_handle_of(), cx);
            }
            Err(problem) => {
                if let Some(SetupCode::Entering { error, .. }) = &mut self.setup_code {
                    *error = Some(problem);
                }
            }
        }
        cx.notify();
    }

    fn apply_choices(&mut self, choices: &SetupChoices) {
        let settings = choices.settings.clone();
        if !settings.is_empty() {
            self.host.dispatch(Action::UpdateSettings {
                patch: SettingsPatch(settings.into_iter().collect()),
                from_sync: false,
            });
        }
        if let Some(color) = choices
            .color
            .as_deref()
            .and_then(|key| ProfileColor::ALL.into_iter().find(|c| c.key() == key))
        {
            self.host.dispatch(Action::UpdateProfile {
                profile: self.profile(),
                patch: ProfilePatch {
                    color: Some(color),
                    theme: Some(None),
                    ..ProfilePatch::default()
                },
            });
        }
        let pins: Vec<String> = choices
            .pins
            .clone()
            .unwrap_or_default()
            .into_iter()
            .filter(|pin| super::copy::PINNABLE_SITES.iter().any(|s| s.id == pin))
            .collect();
        if !pins.is_empty() {
            self.pin_sites(&pins);
        }
        self.refresh_state();
    }

    fn adopt_choices(&mut self, choices: &SetupChoices, lines: Vec<String>) {
        for key in choices.settings.keys() {
            self.flow.draft.remove(key);
            self.flow.baseline.remove(key);
        }
        if choices.color.is_some() {
            self.flow.color_baseline = None;
            self.look_baseline = None;
        }
        self.flow.adopt_setup_code(
            choices
                .preset
                .as_deref()
                .and_then(super::flow::Source::from_key),
        );
        if let Some(pins) = &choices.pins {
            self.flow.extras.pins = Some(pins.clone());
        }
        self.flow.picked.retain(|(q, _)| *q != QuestionId::Source);
        self.flow.picked.push((QuestionId::Source, lines));
        self.save_progress();
    }

    pub(crate) fn setup_code_section(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ink = self.ink();
        match self.setup_code.as_ref()? {
            SetupCode::Applied(_) => Some(super::screens::section_layout(
                "Setup code applied",
                None,
                Vec::new(),
                &ink,
            )),
            SetupCode::Entering { input, error, .. } => {
                let input = input.clone();
                let error = *error;
                let focus_click = cx.listener(move |_, _: &gpui::ClickEvent, window, cx| {
                    focus_input(&input, window, cx)
                });
                let field_input = match self.setup_code.as_ref() {
                    Some(SetupCode::Entering { input, .. }) => input.clone(),
                    _ => return None,
                };
                let field = parts::panel(&ink)
                    .id("onboarding-setup-code-field")
                    .h(px(CODE_FIELD_HEIGHT))
                    .px(px(space::XL))
                    .bg(ink.row)
                    .when(error.is_some(), |this| {
                        this.border_color(ink.tile_border_selected)
                    })
                    .flex()
                    .items_center()
                    .font_family(crate::look::mono_font())
                    .cursor_text()
                    .on_click(focus_click)
                    .child(div().flex_1().child(field_input));
                let mut body = vec![field.into_any_element()];
                if let Some(error) = error {
                    body.push(
                        div()
                            .text_size(px(crate::primitives::tokens::type_size::small()))
                            .text_color(ink.title)
                            .child(SharedString::from(error))
                            .into_any_element(),
                    );
                }
                Some(super::screens::section_layout(
                    "Paste your setup code from ardia.dev",
                    None,
                    body,
                    &ink,
                ))
            }
        }
    }

    pub(crate) fn setup_code_actions(&mut self, cx: &mut Context<Self>) -> Option<Vec<AnyElement>> {
        let ink = self.ink();
        match self.setup_code.as_ref()? {
            SetupCode::Applied(_) => {
                let go_on = self.listen(cx, |this, window, cx| {
                    this.setup_code = None;
                    let before = this.flow.section_index(&this.context());
                    this.flow.go_to(Step::SearchPrivacy, 0);
                    this.flow.settle(&this.context());
                    this.after_step(before, window, cx);
                });
                let review = self.listen(cx, |this, window, cx| {
                    this.setup_code = None;
                    let before = this.flow.section_index(&this.context());
                    this.flow.mode = super::flow::SetupMode::Custom;
                    this.flow.go_to(Step::Layout, 0);
                    this.after_step(before, window, cx);
                });
                Some(vec![
                    parts::back_button("onboarding-setup-back", &ink, None),
                    parts::primary_button(
                        "onboarding-setup-continue",
                        "Continue",
                        true,
                        false,
                        &ink,
                        go_on,
                    ),
                    parts::secondary_button(
                        "onboarding-setup-review",
                        "Review Each Step",
                        false,
                        &ink,
                        review,
                    ),
                ])
            }
            SetupCode::Entering { input, .. } => {
                let empty = input.read(cx).text().trim().is_empty();
                let back = self.listen(cx, |this, window, cx| this.close_setup_code(window, cx));
                let apply = self.listen(cx, |this, window, cx| this.apply_setup_code(window, cx));
                Some(vec![
                    parts::back_button("onboarding-setup-back", &ink, Some(back)),
                    parts::primary_button(
                        "onboarding-setup-apply",
                        "Apply Code",
                        false,
                        empty,
                        &ink,
                        apply,
                    ),
                ])
            }
        }
    }

    pub(crate) fn setup_code_link(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let ink = self.ink();
        let open = self.listen(cx, |this, window, cx| this.open_setup_code(window, cx));
        div()
            .id("onboarding-setup-code-link")
            .debug_selector(|| "onboarding-setup-code-link".into())
            .ml_auto()
            .h(px(BUTTON_HEIGHT))
            .flex()
            .items_center()
            .cursor_pointer()
            .text_size(px(crate::primitives::tokens::type_size::body()))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink.subtitle)
            .hover(move |s| s.text_color(ink.title))
            .on_click(open)
            .child(crate::i18n::t("Have a setup code?"))
            .into_any_element()
    }

    pub(crate) fn setup_lines(&self, heading: &str, lines: &[String]) -> AnyElement {
        let ink = self.ink();
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(space::XXXL))
            .child(img(app_icon()).size(px(72.)))
            .child(
                div()
                    .w(px(LINES_CARD_WIDTH))
                    .p(px(space::XL))
                    .rounded(px(radius::sheet()))
                    .bg(ink.card)
                    .flex()
                    .flex_col()
                    .gap(px(space::M))
                    .child(
                        div()
                            .text_size(px(crate::primitives::tokens::type_size::caption()))
                            .line_height(px(crate::primitives::tokens::line_height::caption()))
                            .text_color(ink.subtitle)
                            .child(SharedString::from(heading.to_owned())),
                    )
                    .children(lines.iter().map(|line| {
                        div()
                            .flex()
                            .flex_row()
                            .items_start()
                            .gap(px(space::M))
                            .child(parts::check_ring(true, true, &ink))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(crate::primitives::tokens::type_size::small()))
                                    .line_height(px(17.))
                                    .text_color(ink.title)
                                    .child(crate::settings::rows::shown_keys(line)),
                            )
                    })),
            )
            .into_any_element()
    }

    pub(crate) fn setup_code_preview(&self) -> Option<AnyElement> {
        match self.setup_code.as_ref()? {
            SetupCode::Applied(lines) => Some(self.setup_lines("From your code:", lines)),
            SetupCode::Entering { .. } => {
                let lines: Vec<String> =
                    setup_code::BRINGS.iter().map(|l| (*l).to_owned()).collect();
                Some(self.setup_lines("A code brings over:", &lines))
            }
        }
    }
}
