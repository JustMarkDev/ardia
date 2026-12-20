use std::time::{Duration, Instant};

use super::model::{SYMBOLS, check};
use super::{
    ClaimVerdict, PageDirection, PointerButton, PointerClaims, PointerKey, PointerKeys,
    PointerPhase, note_button,
};
use crate::control_scope::ControlScope;
use crate::peek_links::{
    GESTURE_LIFETIME, KEY_COMMAND, KEY_CONTROL, KEY_OPTION, KEY_SHIFT, last_mouse_up, refusal,
    spend_mouse_up,
};

#[test]
fn every_claim_sequence_up_to_four_events_leaves_no_button_stuck() {
    let symbols = u32::from(SYMBOLS);
    for code in 0..symbols.pow(4) {
        let mut rest = code;
        check::<4>(std::array::from_fn(|_| {
            let symbol = (rest % symbols) as u8;
            rest /= symbols;
            symbol
        }));
    }
}

#[test]
fn buttons_keep_the_numbers_the_shortcut_table_stores() {
    for button in PointerButton::ALL {
        assert_eq!(PointerButton::from_number(button.number()), Some(button));
    }
    assert_eq!(PointerButton::from_number(5), None);
    assert_eq!(PointerButton::from_number(-1), None);
    let stored: Vec<i64> = ardia_ui::keybindings::MOUSE_BUTTON_KEYS
        .iter()
        .map(|(number, _)| *number)
        .collect();
    assert_eq!(
        stored,
        [
            PointerButton::Middle.number(),
            PointerButton::Back.number(),
            PointerButton::Forward.number()
        ]
    );
}

#[test]
fn every_key_combination_maps_to_the_shortcut_and_link_formats() {
    for bits in 0u8..16 {
        let keys = PointerKeys::of(|key| {
            bits & (1 << PointerKey::ALL.iter().position(|k| *k == key).unwrap_or(0)) != 0
        });
        assert_eq!(
            PointerKeys::from_shortcut_flags(keys.shortcut_flags()),
            keys
        );
        let link = keys.link_keys();
        assert_eq!(link & KEY_SHIFT != 0, keys.holds(PointerKey::Shift));
        assert_eq!(link & KEY_OPTION != 0, keys.holds(PointerKey::Alt));
        assert_eq!(link & KEY_COMMAND != 0, keys.holds(PointerKey::Platform));
        assert_eq!(link & KEY_CONTROL != 0, keys.holds(PointerKey::Control));
    }
    assert_eq!(
        PointerKeys::NONE
            .with(PointerKey::Shift, true)
            .shortcut_flags(),
        1 << 17,
        "the shortcut table stores AppKit's device-independent bits"
    );
    assert_eq!(
        PointerKeys::from_shortcut_flags(!((1 << 17) | (1 << 18) | (1 << 19) | (1 << 20))),
        PointerKeys::NONE,
        "caps lock, the numeric pad and function never read as a modifier"
    );
}

#[test]
fn a_bound_button_runs_once_and_swallows_its_drag_and_release() {
    let mut claims = PointerClaims::<&str>::default();
    assert_eq!(
        claims.feed(
            PointerPhase::Down,
            PointerButton::Middle,
            || Some("newTab"),
            || None,
            |_| true
        ),
        ClaimVerdict::Run("newTab")
    );
    assert_eq!(
        claims.feed::<&str>(
            PointerPhase::Drag,
            PointerButton::Middle,
            || None,
            || None,
            |_| true
        ),
        ClaimVerdict::Swallow
    );
    assert_eq!(
        claims.feed::<&str>(
            PointerPhase::Up,
            PointerButton::Middle,
            || None,
            || None,
            |_| true
        ),
        ClaimVerdict::Swallow
    );
    assert!(claims.is_idle());
}

#[test]
fn a_bound_press_over_a_stale_page_press_never_navigates_on_a_later_orphan_release() {
    let mut claims = PointerClaims::<&str>::default();
    assert_eq!(
        claims.feed::<&str>(
            PointerPhase::Down,
            PointerButton::Back,
            || None,
            || Some("webkit"),
            |_| true
        ),
        ClaimVerdict::Swallow
    );
    assert_eq!(
        claims.feed(
            PointerPhase::Down,
            PointerButton::Back,
            || Some("back"),
            || Some("webkit"),
            |_| true
        ),
        ClaimVerdict::Run("back")
    );
    assert_eq!(
        claims.feed::<&str>(
            PointerPhase::Up,
            PointerButton::Back,
            || None,
            || None,
            |_| true
        ),
        ClaimVerdict::Swallow
    );
    assert_eq!(
        claims.feed::<&str>(
            PointerPhase::Up,
            PointerButton::Back,
            || None,
            || None,
            |_| true
        ),
        ClaimVerdict::Pass,
        "the first press's page claim died with the second press"
    );
}

#[test]
fn losing_focus_mid_press_drops_every_claim() {
    let mut claims = PointerClaims::<&str>::default();
    claims.feed::<&str>(
        PointerPhase::Down,
        PointerButton::Forward,
        || None,
        || Some("webkit"),
        |_| true,
    );
    claims.feed(
        PointerPhase::Down,
        PointerButton::Middle,
        || Some("newTab"),
        || None,
        |_| true,
    );
    assert!(claims.holds(PointerButton::Forward) && claims.holds(PointerButton::Middle));
    claims.focus_lost();
    assert!(claims.is_idle());
    assert_eq!(
        claims.feed::<&str>(
            PointerPhase::Up,
            PointerButton::Forward,
            || None,
            || None,
            |_| true
        ),
        ClaimVerdict::Pass
    );
}

#[test]
fn page_presses_navigate_back_and_forward_only_while_the_page_is_shown() {
    let mut claims = PointerClaims::<&str>::default();
    for (button, direction) in [
        (PointerButton::Back, PageDirection::Back),
        (PointerButton::Forward, PageDirection::Forward),
    ] {
        claims.feed::<&str>(PointerPhase::Down, button, || None, || Some("p"), |_| true);
        assert_eq!(
            claims.feed::<&str>(PointerPhase::Up, button, || None, || None, |_| true),
            ClaimVerdict::Navigate("p", direction)
        );
        claims.feed::<&str>(PointerPhase::Down, button, || None, || Some("p"), |_| true);
        assert_eq!(
            claims.feed::<&str>(PointerPhase::Up, button, || None, || None, |_| false),
            ClaimVerdict::Swallow
        );
    }
    for button in [
        PointerButton::Left,
        PointerButton::Right,
        PointerButton::Middle,
    ] {
        assert_eq!(
            claims.feed::<&str>(PointerPhase::Down, button, || None, || Some("p"), |_| true),
            ClaimVerdict::Pass
        );
    }
}

#[derive(Clone, Copy, Debug)]
enum Click {
    Press,
    Release(u8),
    Drag,
    RightPress,
    Peek(u8),
}

const CLICKS: [Click; 13] = [
    Click::Press,
    Click::Release(0),
    Click::Release(1),
    Click::Release(2),
    Click::Release(3),
    Click::Drag,
    Click::RightPress,
    Click::Peek(0),
    Click::Peek(1),
    Click::Peek(2),
    Click::Peek(3),
    Click::Peek(4),
    Click::Peek(5),
];

fn keys_of(code: u8) -> PointerKeys {
    PointerKeys::NONE
        .with(PointerKey::Shift, code & 1 != 0)
        .with(PointerKey::Alt, code & 2 != 0)
}

fn wanted(code: u8) -> u8 {
    [
        KEY_SHIFT,
        KEY_OPTION,
        KEY_SHIFT | KEY_OPTION,
        KEY_SHIFT | KEY_COMMAND,
        KEY_CONTROL,
        KEY_OPTION | KEY_COMMAND,
    ][usize::from(code)]
}

#[test]
fn every_peek_click_sequence_accepts_one_matching_release_at_most_once() {
    let base = Instant::now();
    for code in 0..CLICKS.len().pow(4) {
        let mut rest = code;
        let clicks: [Click; 4] = std::array::from_fn(|_| {
            let click = CLICKS[rest % CLICKS.len()];
            rest /= CLICKS.len();
            click
        });
        ControlScope::fresh().run(|| {
            let mut fresh: Option<u8> = None;
            for (step, click) in clicks.into_iter().enumerate() {
                let at = base + Duration::from_millis(step as u64);
                match click {
                    Click::Press => {
                        note_button(PointerPhase::Down, PointerButton::Left, keys_of(0), at);
                        fresh = None;
                    }
                    Click::Release(code) => {
                        note_button(PointerPhase::Up, PointerButton::Left, keys_of(code), at);
                        fresh = Some(keys_of(code).link_keys());
                    }
                    Click::Drag => {
                        note_button(PointerPhase::Drag, PointerButton::Left, keys_of(1), at)
                    }
                    Click::RightPress => {
                        note_button(PointerPhase::Down, PointerButton::Right, keys_of(1), at)
                    }
                    Click::Peek(code) => {
                        let flag = wanted(code);
                        let accepted = refusal(&last_mouse_up(), flag, at).is_none();
                        assert_eq!(accepted, fresh == Some(flag), "{clicks:?} at step {step}");
                        if accepted {
                            spend_mouse_up();
                            fresh = None;
                        }
                    }
                }
            }
            let mouse = last_mouse_up();
            if let Some(at) = mouse.at {
                assert!(
                    refusal(
                        &mouse,
                        mouse.keys,
                        at + GESTURE_LIFETIME + Duration::from_millis(1)
                    )
                    .is_some(),
                    "a release never stays usable past its lifetime"
                );
            }
        });
    }
}
