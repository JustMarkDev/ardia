use std::{cell::Cell, rc::Rc};

use crate::{
    AnyWindowHandle, AppContext as _, Context, InputEvent as _, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Pixels, PlatformInput, Point, Render, StatefulInteractiveElement as _, Styled as _,
    TestAppContext, Window, div, point, px,
};

const PRESS: Point<Pixels> = point(px(10.), px(10.));
const LIFT: Point<Pixels> = point(px(25.), px(20.));
const OVER_TARGET: Point<Pixels> = point(px(250.), px(40.));

struct Ghost;

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(40.)).occlude()
    }
}

struct Board {
    dropped: Rc<Cell<usize>>,
}

impl Render for Board {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let dropped = self.dropped.clone();
        div()
            .size_full()
            .child(
                div()
                    .id("source")
                    .absolute()
                    .left(px(0.))
                    .top(px(0.))
                    .size(px(40.))
                    .on_drag((), |_, _, _, cx| cx.new(|_| Ghost)),
            )
            .child(
                div()
                    .id("target")
                    .absolute()
                    .left(px(200.))
                    .top(px(0.))
                    .size(px(100.))
                    .on_drop(move |_: &(), _, _| dropped.set(dropped.get() + 1)),
            )
    }
}

fn drag_move(position: Point<Pixels>) -> PlatformInput {
    MouseMoveEvent {
        position,
        pressed_button: Some(MouseButton::Left),
        modifiers: Default::default(),
    }
    .to_platform_input()
}

fn lift(window: &mut Window, cx: &mut crate::App) {
    window.draw(cx).clear(cx);
    window.dispatch_event(
        MouseDownEvent {
            position: PRESS,
            button: MouseButton::Left,
            modifiers: Default::default(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
        cx,
    );
    window.dispatch_event(drag_move(LIFT), cx);
    assert!(
        cx.has_active_drag(),
        "moving past the press starts the drag"
    );
}

fn release(window: &mut Window, cx: &mut crate::App, at: Point<Pixels>) {
    window.dispatch_event(
        MouseUpEvent {
            position: at,
            button: MouseButton::Left,
            modifiers: Default::default(),
            click_count: 1,
        }
        .to_platform_input(),
        cx,
    );
}

fn painted_ghost(window: &Window) -> Option<Point<Pixels>> {
    let frame = &window.rendered_frame;
    frame
        .hitboxes
        .get(frame.drag_preview_hitboxes.clone())?
        .first()
        .map(|hitbox| hitbox.bounds.origin)
}

fn open_board(cx: &mut TestAppContext) -> (AnyWindowHandle, Rc<Cell<usize>>) {
    let dropped = Rc::new(Cell::new(0));
    let window = cx
        .add_window({
            let dropped = dropped.clone();
            move |_, _| Board { dropped }
        })
        .into();
    (window, dropped)
}

#[crate::test]
fn a_drag_move_that_finds_a_frame_owed_wakes_the_frame_source_again(cx: &mut TestAppContext) {
    let (window, _) = open_board(cx);
    let frames = cx.test_window(window);
    cx.update_window(window, |_, window, cx| {
        lift(window, cx);
        assert!(window.invalidator.is_dirty(), "the lift still owes a frame");
        let owed = frames.frame_wake_count();
        window.dispatch_event(drag_move(point(px(80.), px(30.))), cx);
        assert!(
            frames.frame_wake_count() > owed,
            "a drag move must wake the frame source even when the last wake never drew"
        );
    })
    .unwrap();
}

#[crate::test]
fn a_drop_that_finds_a_frame_owed_wakes_the_frame_source_again(cx: &mut TestAppContext) {
    let (window, dropped) = open_board(cx);
    let frames = cx.test_window(window);
    cx.update_window(window, |_, window, cx| {
        lift(window, cx);
        window.draw(cx).clear(cx);
        window.dispatch_event(drag_move(OVER_TARGET), cx);
        let owed = frames.frame_wake_count();
        release(window, cx, OVER_TARGET);
        assert_eq!(dropped.get(), 1);
        assert!(!cx.has_active_drag());
        assert!(
            frames.frame_wake_count() > owed,
            "the drop must wake the frame source so the landing draws"
        );
    })
    .unwrap();
}

#[crate::test]
fn cancelling_a_drag_that_finds_a_frame_owed_wakes_the_frame_source_again(cx: &mut TestAppContext) {
    let (window, _) = open_board(cx);
    let frames = cx.test_window(window);
    cx.update_window(window, |_, window, cx| {
        lift(window, cx);
        let owed = frames.frame_wake_count();
        assert!(cx.stop_active_drag(window));
        assert!(
            frames.frame_wake_count() > owed,
            "a cancelled drag must wake the frame source so the ghost goes away"
        );
    })
    .unwrap();
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Move,
    Refresh,
    Draw,
}

const STEPS: [Step; 3] = [Step::Move, Step::Refresh, Step::Draw];
const DEPTH: usize = 6;

fn every_schedule() -> Vec<Vec<Step>> {
    let mut level = vec![Vec::new()];
    let mut all = level.clone();
    for _ in 0..DEPTH {
        level = level
            .iter()
            .flat_map(|schedule: &Vec<Step>| {
                STEPS.iter().map(move |step| {
                    let mut next = schedule.clone();
                    next.push(*step);
                    next
                })
            })
            .collect();
        all.extend(level.iter().cloned());
    }
    all
}

fn walk(cx: &mut TestAppContext, schedule: &[Step]) {
    let (window, _) = open_board(cx);
    let frames = cx.test_window(window);
    cx.update_window(window, |_, window, cx| {
        lift(window, cx);
        let grab = cx
            .active_drag
            .as_ref()
            .map(|drag| drag.cursor_offset)
            .unwrap();
        let mut pointer = LIFT;
        for (index, step) in schedule.iter().enumerate() {
            match step {
                Step::Move => {
                    pointer = point(px(60. + 10. * index as f32), px(20. + 5. * index as f32));
                    let before = frames.frame_wake_count();
                    window.dispatch_event(drag_move(pointer), cx);
                    assert!(
                        window.invalidator.is_dirty() && frames.frame_wake_count() > before,
                        "{schedule:?} step {index}: a drag move left a frame owed without waking the frame source"
                    );
                }
                Step::Refresh => window.refresh(),
                Step::Draw => {
                    window.draw(cx).clear(cx);
                    assert_eq!(
                        painted_ghost(window),
                        Some(pointer - grab),
                        "{schedule:?} step {index}: the ghost was painted away from the pointer"
                    );
                }
            }
        }
        let before = frames.frame_wake_count();
        release(window, cx, pointer);
        assert!(!cx.has_active_drag(), "{schedule:?}: the release ends the drag");
        assert!(
            frames.frame_wake_count() > before,
            "{schedule:?}: the release left the landing frame unrequested"
        );
        window.draw(cx).clear(cx);
        assert_eq!(
            painted_ghost(window),
            None,
            "{schedule:?}: the ghost outlived the drag"
        );
        window.remove_window();
    })
    .unwrap();
}

#[crate::test]
fn every_drag_schedule_keeps_the_ghost_on_the_pointer_and_the_frame_source_awake(
    cx: &mut TestAppContext,
) {
    let schedules = every_schedule();
    assert_eq!(schedules.len(), (3usize.pow(DEPTH as u32 + 1) - 1) / 2);
    for schedule in &schedules {
        walk(cx, schedule);
    }
}
