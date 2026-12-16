#[cfg(target_os = "linux")]
mod prompt;
#[cfg(target_os = "linux")]
pub use prompt::install_prompt_builder;
mod text_prompt;
pub use text_prompt::{TextPromptView, prompt_text};

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Bounds, Context, FocusHandle, FontWeight, IntoElement, KeyDownEvent,
    ParentElement, Pixels, Render, SharedString, Styled, Subscription, TitlebarOptions, Window,
    WindowBounds, WindowHandle, WindowOptions, div, point, prelude::*, size,
};

use crate::look::{Look, Palette};
use crate::primitives::controls::{ButtonKind, PushButton};
use crate::primitives::tokens::{line_height, radius, space, type_size};
use crate::scale::px;

pub const WIDTH: f32 = 260.0;
pub const INSET: f32 = space::XXL;
pub const TITLE_GAP: f32 = space::S;
pub const PARAGRAPH_GAP: f32 = space::M;
pub const BUTTONS_TOP: f32 = space::XL;
pub const BUTTON_GAP: f32 = space::M;
pub const BUTTON_HEIGHT: f32 = 28.0;
pub const FOCUS_RING: f32 = 2.0;
pub const FIRST_HEIGHT: f32 = 360.0;
pub const TOP_FRACTION: f32 = 0.18;
pub const DISPLAY_EDGE: f32 = 48.0;
pub const LEAST_HEIGHT: f32 = 280.0;
pub const LEAST_DETAIL: f32 = 48.0;
pub const NO_DISPLAY_MOST_HEIGHT: f32 = 560.0;
pub const MOST_HEIGHT: f32 = 640.0;
pub const WINDOW_TITLE: &str = "Ardia";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlertButton {
    pub label: SharedString,
    pub kind: ButtonKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlertSpec {
    pub title: SharedString,
    pub detail: SharedString,
    pub buttons: Vec<AlertButton>,
    pub default: usize,
    pub cancel: usize,
}

impl AlertSpec {
    pub fn paragraphs(&self) -> Vec<SharedString> {
        self.detail
            .split("\n\n")
            .map(str::trim)
            .filter(|paragraph| !paragraph.is_empty())
            .map(|paragraph| SharedString::from(paragraph.to_owned()))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterChoice {
    Close,
    StayOpen,
}

pub type ChoiceHandler = Box<dyn FnMut(usize, &mut App) -> AfterChoice>;

pub struct AlertView {
    spec: AlertSpec,
    focus: FocusHandle,
    focused: usize,
    keyboard_moved: bool,
    answered: bool,
    on_choice: Option<ChoiceHandler>,
    button_bounds: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    content_height: Rc<RefCell<Option<Pixels>>>,
    most_height: Option<Pixels>,
    detail_cap: Rc<Cell<Option<Pixels>>>,
    p: Palette,
    _released: Subscription,
}

impl AlertView {
    pub fn new(
        spec: AlertSpec,
        p: Palette,
        on_choice: ChoiceHandler,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let focused = spec.default.min(spec.buttons.len().saturating_sub(1));
        let released = cx.on_release(|view, cx| view.cancel(cx));
        AlertView {
            spec,
            focus,
            focused,
            keyboard_moved: false,
            answered: false,
            on_choice: Some(on_choice),
            button_bounds: Rc::default(),
            content_height: Rc::default(),
            most_height: None,
            detail_cap: Rc::default(),
            p,
            _released: released,
        }
    }

    pub fn most_height(mut self, height: Pixels) -> Self {
        self.most_height = Some(height);
        self
    }

    pub fn detail_cap(&self) -> Option<Pixels> {
        self.detail_cap.get()
    }

    pub fn spec(&self) -> &AlertSpec {
        &self.spec
    }

    pub fn focused(&self) -> usize {
        self.focused
    }

    pub fn answered(&self) -> bool {
        self.answered
    }

    pub fn button_bounds(&self) -> Vec<Bounds<Pixels>> {
        self.button_bounds.borrow().clone()
    }

    pub fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.answered || index >= self.spec.buttons.len() {
            return;
        }
        let Some(mut on_choice) = self.on_choice.take() else {
            return;
        };
        let after = on_choice(index, cx);
        match after {
            AfterChoice::StayOpen => {
                self.on_choice = Some(on_choice);
                cx.notify();
            }
            AfterChoice::Close => {
                self.answered = true;
                window.remove_window();
            }
        }
    }

    pub fn cancel(&mut self, cx: &mut App) {
        if self.answered {
            return;
        }
        self.answered = true;
        let cancel = self.spec.cancel;
        if let Some(mut on_choice) = self.on_choice.take() {
            on_choice(cancel, cx);
        }
    }

    fn move_focus(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = self.spec.buttons.len();
        if count == 0 {
            return;
        }
        self.focused = if forward {
            (self.focused + 1) % count
        } else {
            (self.focused + count - 1) % count
        };
        self.keyboard_moved = true;
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
            return;
        }
        match keystroke.key.as_str() {
            "enter" | "space" => self.choose(self.focused, window, cx),
            "escape" => self.choose(self.spec.cancel, window, cx),
            "tab" => self.move_focus(!modifiers.shift, cx),
            "left" | "up" => self.move_focus(false, cx),
            "right" | "down" => self.move_focus(true, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    pub fn content_height(&self) -> Option<Pixels> {
        *self.content_height.borrow()
    }
}

impl Render for AlertView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.p;
        let paragraphs = self.spec.paragraphs();
        let buttons = self
            .spec
            .buttons
            .iter()
            .enumerate()
            .map(|(index, button)| {
                let ring = self.keyboard_moved && index == self.focused;
                div()
                    .w_full()
                    .p(px(FOCUS_RING))
                    .rounded(px(radius::control() + FOCUS_RING))
                    .border(px(FOCUS_RING))
                    .border_color(if ring {
                        p.form_accent
                    } else {
                        gpui::transparent_black()
                    })
                    .child(
                        div().w_full().flex().flex_col().child(
                            PushButton::new(("alert-button", index), button.label.clone(), &p)
                                .kind(button.kind)
                                .height(BUTTON_HEIGHT)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.choose(index, window, cx)
                                })),
                        ),
                    )
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        let button_bounds = self.button_bounds.clone();
        let content_height = self.content_height.clone();
        let most_height = self.most_height;
        let detail_cap = self.detail_cap.clone();
        let capping = self.detail_cap.clone();
        let view_id = cx.entity_id();
        let column = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .p(px(INSET))
            .child(
                div()
                    .w_full()
                    .text_center()
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(type_size::body()))
                    .line_height(px(line_height::body()))
                    .text_color(p.text)
                    .child(self.spec.title.clone()),
            )
            .on_children_prepainted(move |bounds, _, cx| {
                let (Some(most), [title, detail, buttons]) = (most_height, bounds.as_slice())
                else {
                    return;
                };
                let column = buttons.bottom() - title.top() + px(INSET) * 2.0;
                let around = column - detail.size.height;
                let cap = (most - around).max(px(LEAST_DETAIL));
                if detail.size.height > cap + gpui::px(0.5) && capping.get() != Some(cap) {
                    capping.set(Some(cap));
                    cx.defer(move |cx| cx.notify(view_id));
                }
            })
            .child(
                div()
                    .id("alert-detail")
                    .w_full()
                    .overflow_y_scroll()
                    .min_h_0()
                    .when_some(detail_cap.get(), |detail, cap| detail.max_h(cap))
                    .mt(px(TITLE_GAP))
                    .flex()
                    .flex_col()
                    .gap(px(PARAGRAPH_GAP))
                    .text_center()
                    .text_size(px(type_size::caption()))
                    .line_height(px(line_height::caption()))
                    .text_color(p.text)
                    .children(
                        paragraphs
                            .into_iter()
                            .map(|paragraph| div().w_full().whitespace_normal().child(paragraph)),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .mt(px(BUTTONS_TOP - FOCUS_RING))
                    .flex()
                    .flex_col()
                    .gap(px(BUTTON_GAP - 2.0 * FOCUS_RING))
                    .on_children_prepainted(move |bounds, _, _| {
                        *button_bounds.borrow_mut() = bounds;
                    })
                    .children(buttons),
            );
        div()
            .key_context("Alert")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .size_full()
            .bg(p.panel)
            .on_children_prepainted(move |bounds, window, _| {
                let Some(column) = bounds.first() else { return };
                let height =
                    most_height.map_or(column.size.height, |most| column.size.height.min(most));
                if content_height.replace(Some(height)) == Some(height) {
                    return;
                }
                window.on_next_frame(move |window, _| {
                    let viewport = window.viewport_size();
                    if (viewport.height - height).abs() > gpui::px(1.0) {
                        window.resize(size(viewport.width, height));
                    }
                });
            })
            .child(column)
    }
}

pub fn window_palette(window: &Window, cx: &App) -> Palette {
    if let Some(Some(view)) = window.root::<crate::settings::SettingsWindowView>() {
        view.read(cx).look.p
    } else if let Some(Some(view)) = window.root::<crate::BrowserWindowView>() {
        view.read(cx).look.p
    } else if let Some(Some(view)) = window.root::<crate::little_ardia::LittleArdiaWindowView>() {
        view.read(cx).look.p
    } else if let Some(Some(view)) = window.root::<crate::import::ImportWindowView>() {
        view.read(cx).look.p
    } else if let Some(Some(view)) = window.root::<crate::onboarding::OnboardingWindowView>() {
        view.read(cx).look.p
    } else {
        default_palette(window.appearance())
    }
}

pub fn default_palette(appearance: gpui::WindowAppearance) -> Palette {
    Look::new(&ardia_state::BrowserState::default(), "", appearance).p
}

pub fn placement(cx: &App) -> (Bounds<Pixels>, Pixels) {
    let width = px(WIDTH);
    let Some(display) = cx.primary_display() else {
        let bounds = Bounds::centered(None, size(width, px(FIRST_HEIGHT)), cx);
        return (bounds, gpui::px(NO_DISPLAY_MOST_HEIGHT));
    };
    placement_in(display.visible_bounds())
}

fn placement_in(area: Bounds<Pixels>) -> (Bounds<Pixels>, Pixels) {
    let width = px(WIDTH).min(area.size.width);
    let least = gpui::px(LEAST_HEIGHT).min(area.size.height);
    let top = (area.origin.y + area.size.height * TOP_FRACTION).min(area.bottom() - least);
    let left = area.origin.x + (area.size.width - width) / 2.0;
    let most = (area.bottom() - top - gpui::px(DISPLAY_EDGE))
        .min(px(MOST_HEIGHT))
        .max(least);
    let first = px(FIRST_HEIGHT).min(most);
    (Bounds::new(point(left, top), size(width, first)), most)
}

pub fn window_options(bounds: Bounds<Pixels>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from(WINDOW_TITLE)),
            ..TitlebarOptions::default()
        }),
        focus: true,
        show: true,
        kind: crate::window::floating_kind(),
        is_resizable: false,
        is_minimizable: false,
        app_id: Some(crate::window::WindowClass::Main.app_id()),
        ..WindowOptions::default()
    }
}

pub fn open_alert(
    cx: &mut App,
    spec: AlertSpec,
    on_choice: impl FnMut(usize, &mut App) -> AfterChoice + 'static,
    on_closed: impl FnOnce(&mut App) + 'static,
) -> anyhow::Result<WindowHandle<AlertView>> {
    open_alert_with(cx, spec, default_palette, on_choice, on_closed)
}

pub fn open_alert_with(
    cx: &mut App,
    spec: AlertSpec,
    palette: impl FnOnce(gpui::WindowAppearance) -> Palette + 'static,
    on_choice: impl FnMut(usize, &mut App) -> AfterChoice + 'static,
    on_closed: impl FnOnce(&mut App) + 'static,
) -> anyhow::Result<WindowHandle<AlertView>> {
    #[cfg(target_os = "linux")]
    anyhow::ensure!(!cx.displays().is_empty(), "an alert needs a display");
    anyhow::ensure!(!spec.buttons.is_empty(), "an alert needs a button");
    anyhow::ensure!(
        spec.default < spec.buttons.len() && spec.cancel < spec.buttons.len(),
        "an alert's default and cancel buttons must be among its buttons"
    );
    let (bounds, most) = placement(cx);
    let on_choice: ChoiceHandler = Box::new(on_choice);
    let handle = cx.open_window(window_options(bounds), move |window, cx| {
        let p = palette(window.appearance());
        let view = cx.new(|cx| {
            let view = AlertView::new(spec, p, on_choice, window, cx).most_height(most);
            cx.on_release(move |_, cx| cx.defer(on_closed)).detach();
            view
        });
        let closing = view.downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            if let Some(view) = closing.upgrade() {
                view.update(cx, |view, cx| view.cancel(cx));
            }
            true
        });
        view
    })?;
    cx.activate(true);
    Ok(handle)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    use super::*;

    fn spec() -> AlertSpec {
        AlertSpec {
            title: "Title".into(),
            detail: "First.\n\nSecond.\n\n".into(),
            buttons: vec![
                AlertButton {
                    label: "Quit".into(),
                    kind: ButtonKind::Primary,
                },
                AlertButton {
                    label: "Continue".into(),
                    kind: ButtonKind::Destructive,
                },
                AlertButton {
                    label: "Copy".into(),
                    kind: ButtonKind::Plain,
                },
            ],
            default: 0,
            cancel: 0,
        }
    }

    type Picks = Rc<RefCell<Vec<usize>>>;

    fn open(cx: &mut TestAppContext) -> (gpui::Entity<AlertView>, VisualTestContext, Picks) {
        open_with(cx, spec(), None)
    }

    fn open_with(
        cx: &mut TestAppContext,
        spec: AlertSpec,
        most: Option<Pixels>,
    ) -> (gpui::Entity<AlertView>, VisualTestContext, Picks) {
        let picks: Picks = Rc::default();
        let recorded = picks.clone();
        let (view, cx) = cx.add_window_view(move |window, cx| {
            let view = AlertView::new(
                spec,
                default_palette(gpui::WindowAppearance::Light),
                Box::new(move |index, _| {
                    recorded.borrow_mut().push(index);
                    if index == 2 {
                        AfterChoice::StayOpen
                    } else {
                        AfterChoice::Close
                    }
                }),
                window,
                cx,
            );
            match most {
                Some(most) => view.most_height(most),
                None => view,
            }
        });
        cx.run_until_parked();
        let visual = cx.clone();
        (view, visual, picks)
    }

    #[gpui::test]
    fn a_long_detail_scrolls_and_keeps_the_buttons_inside_the_window(cx: &mut TestAppContext) {
        let long = SharedString::from(
            std::iter::repeat_n("a folder name that wraps across many lines", 400)
                .collect::<Vec<_>>()
                .join(" "),
        );
        let most = gpui::px(LEAST_HEIGHT + 40.0);
        let (view, mut cx, picks) = open_with(
            cx,
            AlertSpec {
                detail: long,
                ..spec()
            },
            Some(most),
        );
        cx.run_until_parked();
        let (cap, height, buttons) = view.read_with(&cx, |view, _| {
            (
                view.detail_cap(),
                view.content_height(),
                view.button_bounds(),
            )
        });
        assert!(cap.is_some(), "the detail is capped");
        let height = height.expect("measured");
        assert!(height <= most, "{height:?} fits in {most:?}");
        assert_eq!(buttons.len(), 3);
        assert!(
            buttons.iter().all(|button| button.bottom() <= height),
            "every button stays inside the window: {buttons:?} in {height:?}"
        );
        cx.simulate_click(buttons[1].center(), Modifiers::none());
        assert_eq!(*picks.borrow(), vec![1]);
    }

    #[gpui::test]
    fn the_window_opens_inside_the_display_and_never_grows_past_it(cx: &mut TestAppContext) {
        let (bounds, most, area) = cx.update(|cx| {
            let (bounds, most) = placement(cx);
            let area = cx.primary_display().map(|display| display.visible_bounds());
            (bounds, most, area)
        });
        let area = area.expect("the test platform has a display");
        assert!(most <= px(MOST_HEIGHT));
        assert!(bounds.size.height <= most);
        assert!(bounds.left() >= area.left() && bounds.right() <= area.right());
        assert!(
            bounds.top() + most <= area.bottom(),
            "{bounds:?} grown to {most:?} stays inside {area:?}"
        );
    }

    #[test]
    fn a_short_work_area_contains_the_whole_alert() {
        let area = Bounds::new(point(px(30.0), px(40.0)), size(px(880.0), gpui::px(320.0)));
        let (bounds, most) = placement_in(area);
        assert_eq!(most, gpui::px(LEAST_HEIGHT));
        assert!(bounds.top() >= area.top());
        assert!(bounds.top() + most <= area.bottom());
    }

    #[gpui::test]
    fn a_short_detail_is_not_capped(cx: &mut TestAppContext) {
        let (view, cx, _) = open_with(cx, spec(), Some(gpui::px(600.0)));
        assert_eq!(view.read_with(&cx, |view, _| view.detail_cap()), None);
    }

    #[gpui::test]
    fn removing_the_window_answers_cancel(cx: &mut TestAppContext) {
        let picks: Picks = Rc::default();
        let recorded = picks.clone();
        let window = cx.add_window(move |window, cx| {
            AlertView::new(
                spec(),
                default_palette(gpui::WindowAppearance::Light),
                Box::new(move |index, _| {
                    recorded.borrow_mut().push(index);
                    AfterChoice::Close
                }),
                window,
                cx,
            )
        });
        cx.run_until_parked();
        window
            .update(cx, |_, window, _| window.remove_window())
            .expect("open");
        cx.run_until_parked();
        assert_eq!(*picks.borrow(), vec![0]);
    }

    #[gpui::test]
    fn an_alert_paints_with_the_palette_it_is_given(cx: &mut TestAppContext) {
        let dark = default_palette(gpui::WindowAppearance::Dark);
        let light = default_palette(gpui::WindowAppearance::Light);
        assert_ne!(dark.panel, light.panel);
        let handle = cx
            .update(|cx| {
                open_alert_with(cx, spec(), move |_| dark, |_, _| AfterChoice::Close, |_| {})
            })
            .expect("opened");
        cx.run_until_parked();
        let painted = handle.read_with(cx, |view, _| view.p.panel).expect("open");
        assert_eq!(painted, dark.panel);
    }

    #[test]
    fn the_detail_splits_into_paragraphs() {
        assert_eq!(
            spec().paragraphs(),
            vec![SharedString::from("First."), SharedString::from("Second.")]
        );
    }

    #[gpui::test]
    fn enter_picks_the_default_and_closes(cx: &mut TestAppContext) {
        let (view, mut cx, picks) = open(cx);
        cx.simulate_keystrokes("enter");
        assert_eq!(*picks.borrow(), vec![0]);
        assert!(view.read_with(&cx, |view, _| view.answered()));
    }

    #[gpui::test]
    fn escape_picks_the_cancel_button(cx: &mut TestAppContext) {
        let (_, mut cx, picks) = open(cx);
        cx.simulate_keystrokes("escape");
        assert_eq!(*picks.borrow(), vec![0]);
    }

    #[gpui::test]
    fn enter_and_space_press_the_focused_button(cx: &mut TestAppContext) {
        let (view, mut cx, picks) = open(cx);
        assert_eq!(view.read_with(&cx, |view, _| view.focused()), 0);
        cx.simulate_keystrokes("tab tab");
        assert_eq!(view.read_with(&cx, |view, _| view.focused()), 2);
        cx.simulate_keystrokes("space");
        assert_eq!(*picks.borrow(), vec![2]);
        assert!(!view.read_with(&cx, |view, _| view.answered()));
        cx.simulate_keystrokes("shift-tab enter");
        assert_eq!(*picks.borrow(), vec![2, 1]);
        assert!(view.read_with(&cx, |view, _| view.answered()));
    }

    #[gpui::test]
    fn clicks_pick_each_button_and_copy_stays_open(cx: &mut TestAppContext) {
        let (view, mut cx, picks) = open(cx);
        let bounds = view.read_with(&cx, |view, _| view.button_bounds());
        assert_eq!(bounds.len(), 3, "every button is laid out");
        assert!(
            bounds
                .windows(2)
                .all(|pair| pair[0].bottom() <= pair[1].top()),
            "the buttons stack top to bottom in their order"
        );
        cx.simulate_click(bounds[2].center(), Modifiers::none());
        cx.simulate_click(bounds[2].center(), Modifiers::none());
        assert_eq!(*picks.borrow(), vec![2, 2]);
        cx.simulate_click(bounds[1].center(), Modifiers::none());
        assert_eq!(*picks.borrow(), vec![2, 2, 1]);
        assert!(view.read_with(&cx, |view, _| view.answered()));
    }

    #[gpui::test]
    fn closing_the_window_answers_cancel_once(cx: &mut TestAppContext) {
        let (view, mut cx, picks) = open(cx);
        view.update(&mut cx, |view, cx| view.cancel(cx));
        view.update(&mut cx, |view, cx| view.cancel(cx));
        assert_eq!(*picks.borrow(), vec![0]);
    }
}
