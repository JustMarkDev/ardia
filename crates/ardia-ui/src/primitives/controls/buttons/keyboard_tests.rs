use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Context, FocusHandle, Keystroke, Modifiers, Render, TestAppContext, VisualTestContext};

use super::*;
use crate::primitives::controls::Toggle;

type Presses = Rc<RefCell<Vec<&'static str>>>;

struct Probe {
    p: Palette,
    root: FocusHandle,
    presses: Presses,
}

fn logs(
    presses: &Presses,
    name: &'static str,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<> {
    let presses = presses.clone();
    move |_, _, _| presses.borrow_mut().push(name)
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = &self.p;
        let toggled = self.presses.clone();
        div()
            .track_focus(&self.root)
            .size_full()
            .flex()
            .gap(px(space::XL))
            .p(px(space::XL))
            .child(
                IconButton::new("icon", Icon::Plus, p)
                    .selector("probe-icon")
                    .label("Add")
                    .on_click(logs(&self.presses, "icon")),
            )
            .child(IconButton::new("inert", Icon::Plus, p).label("Inert"))
            .child(
                IconButton::new("off", Icon::Plus, p)
                    .label("Off")
                    .disabled(true)
                    .on_click(logs(&self.presses, "off")),
            )
            .child(CloseButton::new("close", p).on_click(logs(&self.presses, "close")))
            .child(
                StepperButton::new("stepper", Icon::Plus, "Increase", p)
                    .on_click(logs(&self.presses, "stepper")),
            )
            .child(PillButton::new("pill", "Pill", p).on_click(logs(&self.presses, "pill")))
            .child(
                PillButton::new("off-pill", "Off", p)
                    .disabled(true)
                    .on_click(logs(&self.presses, "off-pill")),
            )
            .child(
                Toggle::new("toggle", false, p)
                    .label("Switch")
                    .on_toggle(move |_, _, _| toggled.borrow_mut().push("toggle")),
            )
            .child(Toggle::new("off-toggle", false, p).disabled(true))
    }
}

fn palette() -> Palette {
    let state = ardia_state::BrowserState::from_session(
        ardia_state::persistence::session::SessionData::fresh(
            ardia_state::persistence::session::LoadOptions::default(),
        ),
        0,
    );
    crate::look::Look::new(&state, "missing", gpui::WindowAppearance::Light).p
}

fn open(cx: &mut TestAppContext) -> (VisualTestContext, Presses) {
    let presses = Presses::default();
    let shared = presses.clone();
    let p = palette();
    let window = cx.add_window(move |_, cx| Probe {
        p,
        root: cx.focus_handle(),
        presses: shared,
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    visual.update(|window, cx| {
        let root = window
            .root::<Probe>()
            .flatten()
            .map(|probe| probe.read(cx).root.clone());
        if let Some(root) = root {
            window.focus(&root, cx);
        }
    });
    visual.run_until_parked();
    (visual, presses)
}

fn tab(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.focus_next(cx));
    visual.run_until_parked();
}

fn press(visual: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).expect("a key");
    visual.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    visual.simulate_event(gpui::KeyUpEvent { keystroke });
    visual.run_until_parked();
}

#[gpui::test]
fn tab_reaches_every_shared_button_and_enter_or_space_presses_it(cx: &mut TestAppContext) {
    let (mut visual, presses) = open(cx);
    assert!(visual.debug_bounds("focus-ring").is_none());
    let order = ["icon", "close", "stepper", "pill", "toggle", "icon"];
    for (step, name) in order.into_iter().enumerate() {
        tab(&mut visual);
        assert_eq!(
            visual.update(|window, _| window.debug_bounds_count("focus-ring")),
            1,
            "the focused {name} draws exactly one focus ring"
        );
        if matches!(name, "close" | "stepper") {
            let ring = visual.debug_bounds("focus-ring").expect("focus ring");
            visual.update(|window, _| {
                let scale = window.scale_factor();
                let near = |a: f32, b: gpui::Pixels| (a / scale - f32::from(b)).abs() < 0.75;
                assert!(
                    window.rendered_scene().quads.iter().any(|quad| {
                        near(quad.bounds.origin.x.0, ring.origin.x)
                            && near(quad.bounds.origin.y.0, ring.origin.y)
                            && near(quad.bounds.size.width.0, ring.size.width)
                            && near(quad.bounds.size.height.0, ring.size.height)
                            && quad.corner_radii.top_left.0 / scale
                                == radius::control() + FOCUS_RING_WIDTH
                    }),
                    "{name} focus follows the control corner"
                );
            });
        }
        press(&mut visual, if step % 2 == 0 { "enter" } else { "space" });
        assert_eq!(
            presses.borrow().last().copied(),
            Some(name),
            "Tab step {step} lands on {name} and the key presses it"
        );
    }
    assert_eq!(presses.borrow().len(), order.len());
    assert!(
        !presses
            .borrow()
            .iter()
            .any(|name| ["off", "off-pill"].contains(name)),
        "disabled buttons are never tab stops"
    );
}

#[gpui::test]
fn a_modified_activation_key_does_not_press_the_focused_button(cx: &mut TestAppContext) {
    let (mut visual, presses) = open(cx);
    tab(&mut visual);
    press(&mut visual, "shift-enter");
    press(&mut visual, "ctrl-space");
    assert!(presses.borrow().is_empty());
}

#[gpui::test]
fn pointer_presses_never_focus_a_shared_button_or_draw_its_ring(cx: &mut TestAppContext) {
    let (mut visual, presses) = open(cx);
    let at = visual
        .debug_bounds("probe-icon")
        .expect("the icon button is drawn")
        .center();
    visual.simulate_click(at, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(presses.borrow().as_slice(), ["icon"]);
    visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("focus-ring").is_none(),
        "pointer presses never draw the keyboard focus ring"
    );
    press(&mut visual, "enter");
    assert_eq!(
        presses.borrow().as_slice(),
        ["icon"],
        "a clicked button does not take keyboard focus"
    );
}
