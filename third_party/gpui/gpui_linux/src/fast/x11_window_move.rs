use x11rb::{
    connection::Connection as _,
    protocol::{
        xinput,
        xproto::{self, ConnectionExt as _},
    },
};

use crate::fast::window_move_gate::{MOVE_SLOP, MoveGate, MoveRequest};
use crate::linux::X11WindowStatePtr;

pub(crate) const HYPRLAND_XWM_NAME: &[u8] = b"Hyprland :D";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Press {
    device: xinput::DeviceId,
    button: u32,
    pointer: (i32, i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Follow {
    press: Press,
    origin: (i32, i32),
    placed: (i32, i32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct WindowMove {
    last_press: Option<Press>,
    following: Option<Follow>,
    gate: MoveGate,
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Pass,
    Hold,
    Place((i32, i32)),
    End,
}

fn step(follow: Follow, device: xinput::DeviceId, button_mask: u32, pointer: (i32, i32)) -> Step {
    if device != follow.press.device {
        return Step::Pass;
    }
    if button_mask & (1 << follow.press.button) == 0 {
        return Step::End;
    }
    let origin = (
        follow.origin.0 + pointer.0 - follow.press.pointer.0,
        follow.origin.1 + pointer.1 - follow.press.pointer.1,
    );
    if origin == follow.placed {
        Step::Hold
    } else {
        Step::Place(origin)
    }
}

fn root_point(x: xinput::Fp1616, y: xinput::Fp1616) -> (i32, i32) {
    (x >> 16, y >> 16)
}

const LEFT_BUTTON: u32 = 1;

fn can_move_window(button: u32) -> bool {
    (1..=3).contains(&button)
}

fn replaces_pending(pending: Option<Press>, button: u32) -> bool {
    can_move_window(button)
        && !pending.is_some_and(|press| press.button == LEFT_BUTTON && button != LEFT_BUTTON)
}

pub(crate) fn pressed(window: &X11WindowStatePtr, event: &xinput::ButtonPressEvent) {
    let mut state = window.state.borrow_mut();
    if state.fast_window_move.following.is_some()
        || !replaces_pending(state.fast_window_move.last_press, event.detail)
    {
        return;
    }
    let pointer = root_point(event.root_x, event.root_y);
    state.fast_window_move.last_press = Some(Press {
        device: event.deviceid,
        button: event.detail,
        pointer,
    });
    let slop = MOVE_SLOP * state.scale_factor;
    state
        .fast_window_move
        .gate
        .pressed((pointer.0 as f32, pointer.1 as f32), slop);
}

pub(crate) fn deferred(window: &X11WindowStatePtr) -> bool {
    let mut state = window.state.borrow_mut();
    state.fast_window_move.following.is_none()
        && state.fast_window_move.gate.request() == MoveRequest::Armed
}

pub(crate) fn disarm(window: &X11WindowStatePtr) {
    window.state.borrow_mut().fast_window_move.gate.released();
}

pub(crate) fn dragged_past_slop(window: &X11WindowStatePtr, event: &xinput::MotionEvent) -> bool {
    let mut state = window.state.borrow_mut();
    let Some(press) = state.fast_window_move.last_press else {
        return false;
    };
    if event.deviceid != press.device {
        return false;
    }
    let mask = event.button_mask.first().copied().unwrap_or(0);
    let pointer = root_point(event.root_x, event.root_y);
    state.fast_window_move.gate.moved(
        (pointer.0 as f32, pointer.1 as f32),
        mask & (1 << press.button) != 0,
    )
}

pub(crate) fn started(window: &X11WindowStatePtr) -> bool {
    let window_move = window.state.borrow().fast_window_move;
    if window_move.following.is_some() {
        return true;
    }
    let Some(press) = window_move.last_press else {
        return false;
    };
    let Some(root) = window
        .xcb
        .get_geometry(window.x_window)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|geometry| geometry.root)
    else {
        return false;
    };
    if !window_manager_ignores_moves(window, root) {
        return false;
    }
    let Some(origin) = window
        .xcb
        .translate_coordinates(window.x_window, root, 0, 0)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
    else {
        return false;
    };
    let origin = (i32::from(origin.dst_x), i32::from(origin.dst_y));
    window.state.borrow_mut().fast_window_move.following = Some(Follow {
        press,
        origin,
        placed: origin,
    });
    true
}

pub(crate) fn moved(window: &X11WindowStatePtr, event: &xinput::MotionEvent) -> bool {
    let Some(follow) = window.state.borrow().fast_window_move.following else {
        return false;
    };
    let mask = event.button_mask.first().copied().unwrap_or(0);
    match step(
        follow,
        event.deviceid,
        mask,
        root_point(event.root_x, event.root_y),
    ) {
        Step::Pass => false,
        Step::Hold => true,
        Step::End => {
            ended(window);
            false
        }
        Step::Place(origin) => {
            if let Some(follow) = window
                .state
                .borrow_mut()
                .fast_window_move
                .following
                .as_mut()
            {
                follow.placed = origin;
            }
            window
                .xcb
                .configure_window(
                    window.x_window,
                    &xproto::ConfigureWindowAux::new().x(origin.0).y(origin.1),
                )
                .ok();
            window.xcb.flush().ok();
            true
        }
    }
}

pub(crate) fn released(window: &X11WindowStatePtr, event: &xinput::ButtonReleaseEvent) {
    let window_move = window.state.borrow().fast_window_move;
    let initiating = |press: Press| press.device == event.deviceid && press.button == event.detail;
    match window_move.following {
        Some(follow) if initiating(follow.press) => ended(window),
        Some(_) => {}
        None => {
            if window_move.last_press.is_some_and(initiating) {
                ended(window);
            }
        }
    }
}

pub(crate) fn unmapped(window: &X11WindowStatePtr) {
    ended(window);
}

fn ended(window: &X11WindowStatePtr) {
    window.state.borrow_mut().fast_window_move = WindowMove::default();
}

fn window_manager_ignores_moves(window: &X11WindowStatePtr, root: xproto::Window) -> bool {
    let xcb = &window.xcb;
    let atom = |name: &[u8]| {
        xcb.intern_atom(false, name)
            .ok()?
            .reply()
            .ok()
            .map(|reply| reply.atom)
    };
    let (Some(check), Some(name), Some(utf8)) = (
        atom(b"_NET_SUPPORTING_WM_CHECK"),
        atom(b"_NET_WM_NAME"),
        atom(b"UTF8_STRING"),
    ) else {
        return false;
    };
    ignores_moves(
        root,
        |of| {
            xcb.get_property(false, of, check, xproto::AtomEnum::WINDOW, 0, 1)
                .ok()?
                .reply()
                .ok()?
                .value32()?
                .next()
        },
        |manager| {
            xcb.get_property(false, manager, name, utf8, 0, 64)
                .ok()?
                .reply()
                .ok()
                .map(|reply| reply.value)
        },
    )
}

fn ignores_moves(
    root: xproto::Window,
    supporting: impl Fn(xproto::Window) -> Option<xproto::Window>,
    name: impl Fn(xproto::Window) -> Option<Vec<u8>>,
) -> bool {
    let manager = supporting(root).filter(|&manager| supporting(manager) == Some(manager));
    match manager {
        None => true,
        Some(manager) => name(manager).is_some_and(|name| name == HYPRLAND_XWM_NAME),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRESS: Press = Press {
        device: 2,
        button: 1,
        pointer: (150, 120),
    };
    const FOLLOW: Follow = Follow {
        press: PRESS,
        origin: (100, 100),
        placed: (100, 100),
    };
    const HELD: u32 = 1 << 1;

    struct Display {
        checks: Vec<(xproto::Window, xproto::Window)>,
        names: Vec<(xproto::Window, &'static [u8])>,
    }

    impl Display {
        fn ignores_moves_on(&self, root: xproto::Window) -> bool {
            ignores_moves(
                root,
                |of| {
                    self.checks
                        .iter()
                        .find(|(window, _)| *window == of)
                        .map(|(_, check)| *check)
                },
                |of| {
                    self.names
                        .iter()
                        .find(|(window, _)| *window == of)
                        .map(|(_, name)| name.to_vec())
                },
            )
        }
    }

    const SCREEN_0: xproto::Window = 0x100;
    const SCREEN_1: xproto::Window = 0x200;

    #[test]
    fn each_screen_answers_for_its_own_window_manager() {
        let display = Display {
            checks: vec![(SCREEN_1, 0x201), (0x201, 0x201)],
            names: vec![(0x201, b"Openbox")],
        };
        assert!(display.ignores_moves_on(SCREEN_0));
        assert!(!display.ignores_moves_on(SCREEN_1));
        let display = Display {
            checks: vec![
                (SCREEN_0, 0x101),
                (0x101, 0x101),
                (SCREEN_1, 0x201),
                (0x201, 0x201),
            ],
            names: vec![(0x101, b"Openbox"), (0x201, HYPRLAND_XWM_NAME)],
        };
        assert!(!display.ignores_moves_on(SCREEN_0));
        assert!(display.ignores_moves_on(SCREEN_1));
    }

    #[test]
    fn only_hyprlands_xwayland_manager_is_passed_over() {
        let named = |name: &'static [u8]| Display {
            checks: vec![(SCREEN_0, 0x101), (0x101, 0x101)],
            names: vec![(0x101, name)],
        };
        assert!(named(HYPRLAND_XWM_NAME).ignores_moves_on(SCREEN_0));
        assert!(!named(b"Hyprland").ignores_moves_on(SCREEN_0));
        assert!(!named(b"KWin").ignores_moves_on(SCREEN_0));
    }

    #[test]
    fn a_stale_check_window_means_no_window_manager() {
        let display = Display {
            checks: vec![(SCREEN_0, 0x101)],
            names: vec![],
        };
        assert!(display.ignores_moves_on(SCREEN_0));
    }

    #[test]
    fn a_check_window_that_does_not_name_itself_means_no_window_manager() {
        let display = Display {
            checks: vec![(SCREEN_0, 0x101), (0x101, 0x102)],
            names: vec![(0x101, b"Openbox")],
        };
        assert!(display.ignores_moves_on(SCREEN_0));
    }

    #[test]
    fn another_button_never_replaces_a_pending_left_press() {
        let left = Some(PRESS);
        assert!(!replaces_pending(left, 2));
        assert!(!replaces_pending(left, 3));
        assert!(replaces_pending(left, LEFT_BUTTON));
        let right = Some(Press { button: 3, ..PRESS });
        assert!(replaces_pending(right, LEFT_BUTTON));
        assert!(replaces_pending(None, 2));
    }

    #[test]
    fn only_pointer_buttons_replace_the_press_that_can_move_the_window() {
        assert!((1..=3).all(can_move_window));
        assert!(
            [0, 4, 5, 6, 7, 8, 9, 31, 32, 255]
                .into_iter()
                .all(|button| !can_move_window(button))
        );
    }

    #[test]
    fn the_grabbed_point_stays_under_the_pointer() {
        assert_eq!(step(FOLLOW, 2, HELD, (250, 200)), Step::Place((200, 180)));
        assert_eq!(step(FOLLOW, 2, HELD, (90, 20)), Step::Place((40, 0)));
    }

    #[test]
    fn a_motion_that_leaves_the_window_where_it_is_places_nothing() {
        assert_eq!(step(FOLLOW, 2, HELD, (150, 120)), Step::Hold);
    }

    #[test]
    fn another_pointer_never_moves_the_window() {
        assert_eq!(step(FOLLOW, 9, HELD, (400, 400)), Step::Pass);
    }

    #[test]
    fn the_move_ends_once_the_pressed_button_is_up() {
        assert_eq!(step(FOLLOW, 2, 1 << 3, (400, 400)), Step::End);
        assert_eq!(step(FOLLOW, 2, 0, (400, 400)), Step::End);
    }

    #[test]
    fn another_button_held_with_it_keeps_the_move() {
        assert_eq!(
            step(FOLLOW, 2, HELD | 1 << 3, (250, 200)),
            Step::Place((200, 180))
        );
    }
}
