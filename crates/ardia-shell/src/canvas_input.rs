use std::cell::Cell;

use gpui::{
    Bounds, Entity, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Window,
};
use serde_json::json;

use crate::WidgetEmitter;
use crate::materialize::modifiers_payload;

pub fn canvas_pointer(
    bounds: Bounds<Pixels>,
    position: Point<Pixels>,
    button: MouseButton,
    count: usize,
    modifiers: gpui::Modifiers,
    pressed: bool,
) -> serde_json::Value {
    let local = position - bounds.origin;
    json!({
        "x": f32::from(local.x),
        "y": f32::from(local.y),
        "width": f32::from(bounds.size.width),
        "height": f32::from(bounds.size.height),
        "button": match button {
            MouseButton::Right => "right",
            MouseButton::Middle => "middle",
            _ => "left",
        },
        "clickCount": count,
        "modifiers": modifiers_payload(modifiers),
        "pressed": pressed,
    })
}

pub fn canvas_listeners(
    window: &mut Window,
    hitbox: gpui::Hitbox,
    bounds: Bounds<Pixels>,
    emitter: WidgetEmitter,
    drag: Entity<Cell<Option<(MouseButton, usize)>>>,
    count_down: fn(&str, &MouseDownEvent, &Window) -> usize,
) {
    let name = format!("shell-canvas:{}", drag.entity_id());
    let down = emitter.clone();
    let down_drag = drag.clone();
    let target = hitbox.id;
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, app| {
        if phase.bubble()
            && target.is_hovered(window)
            && !matches!(event.button, MouseButton::Navigate(_))
        {
            let count = count_down(&name, event, window);
            down_drag.read(app).set(Some((event.button, count)));
            if down.listens("pointerDown") {
                down.emit(
                    "pointerDown",
                    &canvas_pointer(
                        bounds,
                        event.position,
                        event.button,
                        count,
                        event.modifiers,
                        true,
                    ),
                );
            }
        }
    });
    if emitter.listens("pointerMove") {
        let moves = emitter.clone();
        let move_drag = drag.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, app| {
            let state = move_drag.read(app);
            let held = state
                .get()
                .filter(|(button, _)| Some(*button) == event.pressed_button);
            state.set(held);
            let captured = event.dragging() && held.is_some();
            if (captured && phase.capture())
                || (!captured && phase.bubble() && target.is_hovered(window))
            {
                moves.emit(
                    "pointerMove",
                    &canvas_pointer(
                        bounds,
                        event.position,
                        event.pressed_button.unwrap_or_default(),
                        held.map_or(0, |(_, clicks)| clicks),
                        event.modifiers,
                        event.pressed_button.is_some(),
                    ),
                );
            }
        });
    }
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, app| {
        if phase.capture() && !matches!(event.button, MouseButton::Navigate(_)) {
            let state = drag.read(app);
            let press = state.get().filter(|(button, _)| *button == event.button);
            if press.is_some() {
                state.set(None);
            }
            let captured = event.button == MouseButton::Left && press.is_some();
            if (captured || target.is_hovered(window)) && emitter.listens("pointerUp") {
                emitter.emit(
                    "pointerUp",
                    &canvas_pointer(
                        bounds,
                        event.position,
                        event.button,
                        press.map_or(0, |(_, clicks)| clicks),
                        event.modifiers,
                        false,
                    ),
                );
            }
        }
    });
}
