use super::{
    App, DispatchEventResult, MouseButton, Pixels, PlatformInput, Point, SingleSubscriberSet,
    Subscription, Window,
};
use crate::{Interactivity, MouseDownEvent, PressureStage};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

#[allow(missing_docs)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlClick {
    Pressed(u16),
    Released { tag: u16, dispatched: bool },
    Cancelled,
}

impl Interactivity {
    pub(crate) fn control_click_tag(&self) -> Option<u16> {
        use accesskit::Role::*;
        if self.aria.disabled || self.aria.busy {
            return None;
        }
        let fallback = match self.override_role.unwrap_or(Unknown) {
            TextInput | MultilineTextInput | SearchInput | DateInput | DateTimeInput
            | WeekInput | MonthInput | TimeInput | EmailInput | NumberInput | PasswordInput
            | PhoneNumberInput | UrlInput | EditableComboBox | SpinButton | Slider | WebView
            | RootWebArea | Iframe | IframePresentational | EmbeddedObject | Document | PdfRoot => {
                return None;
            }
            Button | DefaultButton => 65001,
            Tab => 65002,
            MenuItem | MenuItemCheckBox | MenuItemRadio => 65003,
            CheckBox | RadioButton | Switch => 65004,
            Link => 65005,
            _ => 65000,
        };
        Some(self.aria.control_click.unwrap_or(fallback))
    }
}

type Observer = Box<dyn FnMut(ControlClick, &mut Window, &mut App)>;
type Target = RefCell<Option<MouseDownEvent>>;

struct Press {
    tag: u16,
    target: Weak<Target>,
    origin: Point<Pixels>,
    release: Option<bool>,
}

pub(super) struct ControlClicks {
    observers: SingleSubscriberSet<Observer>,
    press: Option<Press>,
    previous: Option<Weak<Target>>,
    accepting: bool,
}

impl Window {
    #[allow(missing_docs)]
    pub fn on_control_click(
        &self,
        callback: impl FnMut(ControlClick, &mut Window, &mut App) + 'static,
    ) -> Subscription {
        self.control_clicks
            .get_or_init(|| {
                Box::new(ControlClicks {
                    observers: SingleSubscriberSet::new(),
                    press: None,
                    previous: None,
                    accepting: false,
                })
            })
            .observers
            .insert(Box::new(callback))
    }

    fn send_control_click(&mut self, event: ControlClick, cx: &mut App) {
        if let Some(state) = self.control_clicks.get() {
            state.observers.clone().retain(|callback| {
                callback(event, self, cx);
                true
            });
        }
    }

    pub(super) fn cancel_control_click(&mut self, cx: &mut App) {
        if let Some(state) = self.control_clicks.get_mut() {
            state.accepting = false;
            let pending = state.press.take().is_some();
            if state.previous.take().is_some() || pending {
                self.send_control_click(ControlClick::Cancelled, cx);
            }
        }
    }

    pub(crate) fn control_pressed(
        &mut self,
        tag: Option<u16>,
        target: &Rc<Target>,
        origin: Point<Pixels>,
    ) {
        if let Some(state) = self.control_clicks.get_mut()
            && std::mem::take(&mut state.accepting)
            && let Some(tag) = tag
        {
            state.press = Some(Press {
                tag,
                target: Rc::downgrade(target),
                origin,
                release: None,
            });
        }
    }

    pub(crate) fn control_released(
        &mut self,
        tag: Option<u16>,
        target: &Rc<Target>,
        dispatched: bool,
    ) {
        if let Some(state) = self.control_clicks.get_mut()
            && state.accepting
            && let Some(press) = &mut state.press
            && Some(press.tag) == tag
            && (!dispatched || press.release.is_some())
            && press.target.as_ptr() == Rc::as_ptr(target)
        {
            press.release = Some(dispatched);
        }
    }

    pub(crate) fn dispatch_platform_event(
        &mut self,
        event: PlatformInput,
        cx: &mut App,
    ) -> DispatchEventResult {
        let result = self.dispatch_with_control_clicks(event, cx);
        self.recover_stalled_frames(cx);
        result
    }

    fn dispatch_with_control_clicks(
        &mut self,
        event: PlatformInput,
        cx: &mut App,
    ) -> DispatchEventResult {
        let Some(state) = self.control_clicks.get_mut() else {
            return self.dispatch_scoped_event(event, cx);
        };
        if state.press.is_none()
            && state.previous.is_none()
            && !matches!(event, PlatformInput::MouseDown(_))
        {
            return self.dispatch_scoped_event(event, cx);
        }
        let down = match &event {
            PlatformInput::MouseDown(event)
                if event.button == MouseButton::Left
                    && !event.first_mouse
                    && !event.modifiers.modified()
                    && state.press.is_none() =>
            {
                true
            }
            PlatformInput::MouseUp(event)
                if event.button == MouseButton::Left
                    && !event.modifiers.modified()
                    && state.press.as_ref().is_some_and(|p| {
                        (event.position - p.origin).magnitude() <= crate::DRAG_THRESHOLD
                    }) =>
            {
                false
            }
            PlatformInput::MouseMove(movement)
                if cx.active_drag.is_none()
                    && state.press.as_ref().is_none_or(|p| {
                        (movement.position - p.origin).magnitude() <= crate::DRAG_THRESHOLD
                    }) =>
            {
                return self.dispatch_scoped_event(event, cx);
            }
            PlatformInput::MousePressure(pressure) if pressure.stage != PressureStage::Force => {
                return self.dispatch_scoped_event(event, cx);
            }
            _ => {
                self.cancel_control_click(cx);
                return self.dispatch_scoped_event(event, cx);
            }
        };
        if state.observers.is_empty() || cx.active_drag.is_some() {
            self.cancel_control_click(cx);
            return self.dispatch_scoped_event(event, cx);
        }
        state.accepting = true;
        let result = self.dispatch_scoped_event(event, cx);
        let state = self.control_clicks.get_mut().unwrap();
        state.accepting = false;
        if cx.active_drag.is_some() {
            self.cancel_control_click(cx);
        } else if down && let Some(press) = &state.press {
            let tag = press.tag;
            if state
                .previous
                .take()
                .is_some_and(|old| !old.ptr_eq(&press.target))
            {
                self.send_control_click(ControlClick::Cancelled, cx);
            }
            self.send_control_click(ControlClick::Pressed(tag), cx);
        } else if !down
            && let Some(press) = &state.press
            && let Some(dispatched) = press.release
        {
            let tag = press.tag;
            state.previous = state.press.take().map(|p| p.target);
            self.send_control_click(ControlClick::Released { tag, dispatched }, cx);
        } else {
            self.cancel_control_click(cx);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::{ControlClick::*, *};
    use crate::{
        Context, InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, Modifiers,
        ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, TestAppContext,
        div, point, px,
    };
    use accesskit::Role;

    struct Targets;

    impl Render for Targets {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let target = |id: &'static str, left: f32| {
                div()
                    .id(id)
                    .absolute()
                    .left(px(left))
                    .top(px(0.))
                    .size(px(28.))
                    .on_click(|_, _, _| {})
            };
            div()
                .size_full()
                .child(target("a", 0.).role(Role::Button))
                .child(target("b", 30.).role(Role::Button))
                .child(
                    target("blocked", 60.).observe_control_click(9).child(
                        div()
                            .size_full()
                            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                    ),
                )
                .child(target("off", 90.).aria_disabled(true))
                .child(target("text", 120.).role(Role::TextInput))
                .child(target("page", 150.).role(Role::WebView))
                .child(target("busy", 180.).aria_busy(true))
        }
    }

    #[crate::test]
    fn control_click_reports_matched_delivery_and_interception(cx: &mut TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| Targets);
        let events = Rc::new(RefCell::new(Vec::new()));
        let here = |x| point(px(x), px(10.));
        cx.simulate_click(here(10.), Modifiers::none());
        let subscription = cx.update(|window, _| {
            assert!(window.control_clicks.get().is_none());
            let events = events.clone();
            window.on_control_click(move |event, _, _| events.borrow_mut().push(event))
        });
        for x in [10., 10., 40., 70.] {
            cx.simulate_click(here(x), Modifiers::none());
        }
        let success = Released {
            tag: 65001,
            dispatched: true,
        };
        assert_eq!(
            events.take(),
            [
                Pressed(65001),
                success,
                Pressed(65001),
                success,
                Cancelled,
                Pressed(65001),
                success,
                Cancelled,
                Pressed(9),
                Released {
                    tag: 9,
                    dispatched: false
                }
            ]
        );
        drop(subscription);
        cx.simulate_click(here(10.), Modifiers::none());
        assert!(events.borrow().is_empty());
    }

    #[crate::test]
    fn control_click_ignores_non_actions_and_cancels_interrupted_presses(cx: &mut TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| Targets);
        let events = Rc::new(RefCell::new(Vec::new()));
        let (handle, _subscription) = cx.update(|window, _| {
            let events = events.clone();
            (
                window.window_handle(),
                window.on_control_click(move |event, _, _| events.borrow_mut().push(event)),
            )
        });
        let at = point(px(10.), px(10.));
        let none = Modifiers::none();
        for x in [100., 130., 160., 190., 220.] {
            cx.simulate_click(point(px(x), px(10.)), none);
        }
        cx.simulate_mouse_down(at, MouseButton::Right, none);
        cx.simulate_mouse_up(at, MouseButton::Right, none);
        cx.simulate_click(
            at,
            Modifiers {
                control: true,
                ..none
            },
        );
        cx.simulate_event(MouseDownEvent {
            position: at,
            first_mouse: true,
            ..Default::default()
        });
        cx.simulate_mouse_up(at, MouseButton::Left, none);
        assert!(events.borrow().is_empty());
        for cause in 0..3 {
            cx.simulate_mouse_down(at, MouseButton::Left, none);
            match cause {
                0 => cx.simulate_mouse_move(point(px(18.), px(12.)), MouseButton::Left, none),
                1 => cx.simulate_event(KeyDownEvent {
                    keystroke: Keystroke::parse("a").unwrap(),
                    is_held: false,
                    prefer_character_input: true,
                }),
                _ => cx.test_window(handle).simulate_active_status_change(false),
            }
            cx.simulate_mouse_up(at, MouseButton::Left, none);
            assert_eq!(events.take(), [Pressed(65001), Cancelled]);
        }
    }
}
