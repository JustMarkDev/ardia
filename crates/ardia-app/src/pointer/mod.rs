use std::time::Instant;

use crate::peek_links::{KEY_COMMAND, KEY_CONTROL, KEY_OPTION, KEY_SHIFT};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointerButton {
    Left = 0,
    Right = 1,
    Middle = 2,
    Back = 3,
    Forward = 4,
}

impl PointerButton {
    pub const ALL: [PointerButton; 5] = [
        PointerButton::Left,
        PointerButton::Right,
        PointerButton::Middle,
        PointerButton::Back,
        PointerButton::Forward,
    ];

    pub fn from_number(number: i64) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|button| button.number() == number)
    }

    pub const fn number(self) -> i64 {
        self as i64
    }

    const fn slot(self) -> usize {
        self as usize
    }

    pub fn page_direction(self) -> Option<PageDirection> {
        match self {
            PointerButton::Back => Some(PageDirection::Back),
            PointerButton::Forward => Some(PageDirection::Forward),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageDirection {
    Back,
    Forward,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerPhase {
    Down,
    Drag,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerKey {
    Shift,
    Alt,
    Platform,
    Control,
}

impl PointerKey {
    pub const ALL: [PointerKey; 4] = [
        PointerKey::Shift,
        PointerKey::Alt,
        PointerKey::Platform,
        PointerKey::Control,
    ];

    const fn link_bit(self) -> u8 {
        match self {
            PointerKey::Shift => KEY_SHIFT,
            PointerKey::Alt => KEY_OPTION,
            PointerKey::Platform => KEY_COMMAND,
            PointerKey::Control => KEY_CONTROL,
        }
    }

    const fn stored_name(self) -> &'static str {
        match self {
            PointerKey::Shift => "shift",
            PointerKey::Alt => "option",
            PointerKey::Platform => "command",
            PointerKey::Control => "control",
        }
    }

    fn shortcut_bit(self) -> u64 {
        ardia_ui::keybindings::MOUSE_MODIFIER_FLAGS
            .iter()
            .find(|(name, _)| *name == self.stored_name())
            .map_or(0, |(_, bit)| *bit)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PointerKeys(u8);

impl PointerKeys {
    pub const NONE: PointerKeys = PointerKeys(0);

    pub fn of(held: impl Fn(PointerKey) -> bool) -> Self {
        PointerKey::ALL
            .into_iter()
            .fold(Self::NONE, |keys, key| keys.with(key, held(key)))
    }

    pub const fn with(self, key: PointerKey, held: bool) -> Self {
        if held {
            PointerKeys(self.0 | key.link_bit())
        } else {
            PointerKeys(self.0 & !key.link_bit())
        }
    }

    pub const fn holds(self, key: PointerKey) -> bool {
        self.0 & key.link_bit() != 0
    }

    pub fn shortcut_flags(self) -> u64 {
        PointerKey::ALL
            .into_iter()
            .filter(|key| self.holds(*key))
            .fold(0, |flags, key| flags | key.shortcut_bit())
    }

    pub fn from_shortcut_flags(flags: u64) -> Self {
        Self::of(|key| flags & key.shortcut_bit() != 0)
    }

    pub const fn link_keys(self) -> u8 {
        self.0
    }
}

pub fn note_button(phase: PointerPhase, button: PointerButton, keys: PointerKeys, at: Instant) {
    match (phase, button) {
        (PointerPhase::Down, PointerButton::Left) => crate::peek_links::note_mouse_down(),
        (PointerPhase::Up, PointerButton::Left) => {
            crate::peek_links::note_mouse_up(keys.link_keys(), at)
        }
        (PointerPhase::Drag, _) => {}
        _ => crate::link_clicks::note_input(at),
    }
}

pub fn note_input(at: Instant) {
    crate::link_clicks::note_input(at);
}

pub fn focus_lost() {
    crate::mouse_gestures::cancel();
    crate::mouse_shortcuts::focus_lost();
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Claim<T> {
    Shortcut,
    Page(T),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClaimVerdict<C, T> {
    Pass,
    Swallow,
    Run(C),
    Navigate(T, PageDirection),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointerClaims<T> {
    slots: [Option<Claim<T>>; 5],
}

impl<T> Default for PointerClaims<T> {
    fn default() -> Self {
        PointerClaims {
            slots: [None, None, None, None, None],
        }
    }
}

impl<T> PointerClaims<T> {
    pub fn holds(&self, button: PointerButton) -> bool {
        self.slots[button.slot()].is_some()
    }

    pub fn is_idle(&self) -> bool {
        self.slots.iter().all(Option::is_none)
    }

    pub fn focus_lost(&mut self) {
        self.slots = [None, None, None, None, None];
    }

    pub fn feed<C>(
        &mut self,
        phase: PointerPhase,
        button: PointerButton,
        command: impl FnOnce() -> Option<C>,
        lands_on: impl FnOnce() -> Option<T>,
        shown: impl FnOnce(&T) -> bool,
    ) -> ClaimVerdict<C, T> {
        let slot = &mut self.slots[button.slot()];
        match phase {
            PointerPhase::Down => {
                *slot = None;
                if let Some(found) = command() {
                    *slot = Some(Claim::Shortcut);
                    return ClaimVerdict::Run(found);
                }
                if button.page_direction().is_none() {
                    return ClaimVerdict::Pass;
                }
                match lands_on() {
                    Some(page) => {
                        *slot = Some(Claim::Page(page));
                        ClaimVerdict::Swallow
                    }
                    None => ClaimVerdict::Pass,
                }
            }
            PointerPhase::Drag if slot.is_some() => ClaimVerdict::Swallow,
            PointerPhase::Drag => ClaimVerdict::Pass,
            PointerPhase::Up => match (slot.take(), button.page_direction()) {
                (Some(Claim::Page(page)), Some(direction)) if shown(&page) => {
                    ClaimVerdict::Navigate(page, direction)
                }
                (Some(_), _) => ClaimVerdict::Swallow,
                (None, _) => ClaimVerdict::Pass,
            },
        }
    }
}

#[cfg(any(test, kani))]
pub(crate) mod model {
    use super::{ClaimVerdict, PointerButton, PointerClaims, PointerPhase};

    pub const SYMBOLS: u8 = 23;
    const BUTTONS: [PointerButton; 3] = [
        PointerButton::Right,
        PointerButton::Middle,
        PointerButton::Back,
    ];

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Shadow {
        Idle,
        Shortcut,
        Page(u8),
    }

    #[derive(Clone, Copy, Debug)]
    enum Step {
        Down {
            button: PointerButton,
            bound: bool,
            lands: bool,
        },
        Drag(PointerButton),
        Up {
            button: PointerButton,
            shown: bool,
        },
        FocusLost,
    }

    fn step(symbol: u8) -> Step {
        let symbol = symbol % SYMBOLS;
        match symbol {
            0..=11 => Step::Down {
                button: BUTTONS[usize::from(symbol / 4)],
                bound: symbol & 1 != 0,
                lands: symbol & 2 != 0,
            },
            12..=14 => Step::Drag(BUTTONS[usize::from(symbol - 12)]),
            15..=20 => Step::Up {
                button: BUTTONS[usize::from((symbol - 15) / 2)],
                shown: (symbol - 15) & 1 != 0,
            },
            _ => Step::FocusLost,
        }
    }

    pub fn check<const N: usize>(symbols: [u8; N]) {
        let mut claims = PointerClaims::<u8>::default();
        let mut shadow = [Shadow::Idle; 5];
        let mut presses = 0u8;
        for symbol in symbols {
            match step(symbol) {
                Step::Down {
                    button,
                    bound,
                    lands,
                } => {
                    presses = presses.wrapping_add(1);
                    let page = presses;
                    let verdict = claims.feed(
                        PointerPhase::Down,
                        button,
                        || bound.then_some(()),
                        || lands.then_some(page),
                        |_| unreachable!(),
                    );
                    let expected = if bound {
                        shadow[button as usize] = Shadow::Shortcut;
                        ClaimVerdict::Run(())
                    } else if lands && button.page_direction().is_some() {
                        shadow[button as usize] = Shadow::Page(page);
                        ClaimVerdict::Swallow
                    } else {
                        shadow[button as usize] = Shadow::Idle;
                        ClaimVerdict::Pass
                    };
                    assert_eq!(verdict, expected);
                }
                Step::Drag(button) => {
                    let verdict = claims.feed::<()>(
                        PointerPhase::Drag,
                        button,
                        || unreachable!(),
                        || unreachable!(),
                        |_| unreachable!(),
                    );
                    let claimed = shadow[button as usize] != Shadow::Idle;
                    assert_eq!(
                        verdict,
                        if claimed {
                            ClaimVerdict::Swallow
                        } else {
                            ClaimVerdict::Pass
                        }
                    );
                }
                Step::Up { button, shown } => {
                    let verdict = claims.feed::<()>(
                        PointerPhase::Up,
                        button,
                        || unreachable!(),
                        || unreachable!(),
                        |_| shown,
                    );
                    let expected = match shadow[button as usize] {
                        Shadow::Idle => ClaimVerdict::Pass,
                        Shadow::Shortcut => ClaimVerdict::Swallow,
                        Shadow::Page(page) => match button.page_direction() {
                            Some(direction) if shown => ClaimVerdict::Navigate(page, direction),
                            _ => ClaimVerdict::Swallow,
                        },
                    };
                    assert_eq!(verdict, expected);
                    shadow[button as usize] = Shadow::Idle;
                    assert!(!claims.holds(button));
                }
                Step::FocusLost => {
                    claims.focus_lost();
                    shadow = [Shadow::Idle; 5];
                    assert!(claims.is_idle());
                }
            }
            for button in PointerButton::ALL {
                assert_eq!(
                    claims.holds(button),
                    shadow[button as usize] != Shadow::Idle
                );
            }
        }
    }
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(6)]
fn pointer_claims_never_stick() {
    model::check::<4>(kani::any());
}

#[cfg(kani)]
#[kani::proof]
fn pointer_keys_round_trip() {
    let keys = PointerKeys::of(|_| kani::any());
    assert_eq!(
        PointerKeys::from_shortcut_flags(keys.shortcut_flags()),
        keys
    );
    assert_eq!(keys.link_keys() == 0, keys == PointerKeys::NONE);
}
