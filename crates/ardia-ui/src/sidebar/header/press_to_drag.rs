use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, ClickEvent, DispatchPhase, Div, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, Window,
};

const PRESS_DRAG_SLOP: f32 = 3.0;

#[derive(Clone, Copy, Debug)]
struct HeldPress {
    at: [f32; 2],
    serial: u64,
    dragged: bool,
    released: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PressToDrag(Rc<Cell<Option<HeldPress>>>);

impl PartialEq for PressToDrag {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl PressToDrag {
    fn press(&self, event: &MouseDownEvent, window: &Window) {
        let (x, y) = crate::scale::logical_point(event.position);
        self.0.set(Some(HeldPress {
            at: [x, y],
            serial: window.mouse_down_serial(),
            dragged: false,
            released: false,
        }));
    }

    fn moved(&self, event: &MouseMoveEvent, window: &Window) {
        let Some(held) = self.0.get() else {
            return;
        };
        if held.released
            || held.serial != window.mouse_down_serial()
            || event.pressed_button != Some(MouseButton::Left)
        {
            self.0.set(None);
            return;
        }
        let (x, y) = crate::scale::logical_point(event.position);
        if held.dragged
            || window.is_fullscreen()
            || (x - held.at[0]).hypot(y - held.at[1]) < PRESS_DRAG_SLOP
        {
            return;
        }
        self.0.set(Some(HeldPress {
            dragged: true,
            ..held
        }));
        super::move_window_after_drag(window);
    }

    fn released(&self) {
        if let Some(held) = self.0.get() {
            self.0.set(Some(HeldPress {
                released: true,
                ..held
            }));
        }
    }

    fn is_click(&self, event: &ClickEvent) -> bool {
        let held = self.0.take();
        !(matches!(event, ClickEvent::Mouse(_)) && held.is_some_and(|held| held.dragged))
    }

    pub fn drags_window(
        &self,
        field: Stateful<Div>,
        click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let press = self.clone();
        let taken = self.clone();
        field
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                press.press(event, window);
                cx.stop_propagation();
            })
            .on_click(move |event, window, cx| {
                if taken.is_click(event) {
                    click(event, window, cx);
                }
            })
            .child(self.watch())
    }

    fn watch(&self) -> impl IntoElement + use<> {
        let press = self.clone();
        gpui::canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                window.on_mouse_event({
                    let press = press.clone();
                    move |event: &MouseMoveEvent, phase, window, _| {
                        if phase == DispatchPhase::Bubble {
                            press.moved(event, window);
                        }
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        press.released();
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }
}
