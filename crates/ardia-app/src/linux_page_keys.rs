use std::collections::BTreeMap;

use ardia_engine::{KeyEvent, KeyEventKind, Modifiers};
use gpui::{Action, AnyWindowHandle, App};

#[derive(Debug, Default)]
pub struct PageHolds {
    next: u64,
    held: BTreeMap<u64, Modifiers>,
    active: Option<u64>,
}

impl PageHolds {
    pub fn take(&mut self, modifiers: Modifiers) -> u64 {
        self.next += 1;
        self.held.insert(self.next, modifiers.chord());
        self.next
    }

    pub fn release(&mut self, released: Modifiers) {
        for held in self.held.values_mut() {
            *held = Modifiers(held.0 & !released.0);
        }
    }

    pub fn activate(&mut self, hold: u64, window_active: bool) {
        if let Some(held) = self.held.get_mut(&hold) {
            if !window_active {
                *held = Modifiers::NONE;
            }
            self.active = Some(hold);
        }
    }

    pub fn finish(&mut self, hold: u64) {
        self.held.remove(&hold);
        if self.active == Some(hold) {
            self.active = None;
        }
    }

    pub fn active(&self) -> Option<Modifiers> {
        self.held.get(&self.active?).copied()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldStep {
    Activate { window_active: bool },
    Finish,
}

pub fn dispatch_page_shortcut(
    handle: AnyWindowHandle,
    action: Box<dyn Action>,
    cx: &mut App,
    step: impl Fn(HoldStep, &mut App) + Clone + 'static,
) {
    let activate = step.clone();
    cx.defer(move |cx| {
        let window_active = handle
            .update(cx, |_, window, _| window.is_window_active())
            .unwrap_or(false);
        activate(HoldStep::Activate { window_active }, cx);
    });
    if handle
        .update(cx, |_, window, cx| window.dispatch_action(action, cx))
        .is_err()
    {
        log::debug!("a page shortcut found its window closed");
    }
    cx.defer(move |cx| step(HoldStep::Finish, cx));
}

fn named_key(key_code: u16) -> Option<String> {
    Some(match key_code {
        0x41..=0x5A => char::from(key_code as u8 + 32).to_string(),
        0x30..=0x39 => char::from(key_code as u8).to_string(),
        0x60..=0x69 => char::from(key_code as u8 - 0x30).to_string(),
        0x08 => "backspace".to_owned(),
        0x09 => "tab".to_owned(),
        0x0D => "enter".to_owned(),
        0x1B => "escape".to_owned(),
        0x20 => "space".to_owned(),
        0x21 => "pageup".to_owned(),
        0x22 => "pagedown".to_owned(),
        0x23 => "end".to_owned(),
        0x24 => "home".to_owned(),
        0x25 => "left".to_owned(),
        0x26 => "up".to_owned(),
        0x27 => "right".to_owned(),
        0x28 => "down".to_owned(),
        0x2E => "delete".to_owned(),
        0x6A => "multiply".to_owned(),
        0x6B => "add".to_owned(),
        0x6D => "subtract".to_owned(),
        0x6E => "decimal".to_owned(),
        0x6F => "divide".to_owned(),
        0x70..=0x87 => format!("f{}", key_code - 0x6F),
        0xBA => ";".to_owned(),
        0xBB => "=".to_owned(),
        0xBC => ",".to_owned(),
        0xBD => "-".to_owned(),
        0xBE => ".".to_owned(),
        0xBF => "/".to_owned(),
        0xC0 => "`".to_owned(),
        0xDB => "[".to_owned(),
        0xDC => "\\".to_owned(),
        0xDD => "]".to_owned(),
        0xDE => "'".to_owned(),
        _ => return None,
    })
}

fn typed_key(event: &KeyEvent) -> Option<String> {
    let mut chars = event.characters_ignoring_modifiers.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if !c.is_control() && !c.is_whitespace() => {
            Some(c.to_lowercase().collect())
        }
        _ => None,
    }
}

fn prefix(modifiers: Modifiers, shift: bool) -> String {
    let mut out = String::with_capacity(20);
    for (on, name) in [
        (modifiers.contains(Modifiers::CONTROL), "ctrl-"),
        (modifiers.contains(Modifiers::OPTION), "alt-"),
        (shift, "shift-"),
        (modifiers.contains(Modifiers::COMMAND), "super-"),
    ] {
        if on {
            out.push_str(name);
        }
    }
    out
}

pub fn released_modifier(key_code: u16) -> Option<Modifiers> {
    match key_code {
        0x10 | 0xA0 | 0xA1 => Some(Modifiers::SHIFT),
        0x11 | 0xA2 | 0xA3 => Some(Modifiers::CONTROL),
        0x12 | 0xA4 | 0xA5 => Some(Modifiers::OPTION),
        0x5B | 0x5C => Some(Modifiers::COMMAND),
        _ => None,
    }
}

pub fn switcher_keys_held(binding: ardia_state::shortcuts::Modifiers, held: Modifiers) -> bool {
    let pressed = gpui::Modifiers {
        control: held.contains(Modifiers::CONTROL),
        alt: held.contains(Modifiers::OPTION),
        shift: held.contains(Modifiers::SHIFT),
        platform: held.contains(Modifiers::COMMAND),
        function: false,
    };
    ardia_ui::sidebar::tab_switcher::keys_held_in(
        ardia_state::shortcuts::Platform::Linux,
        binding,
        &pressed,
    )
}

pub fn keystrokes(event: &KeyEvent) -> Vec<String> {
    if event.kind != KeyEventKind::Down {
        return Vec::new();
    }
    let modifiers = event.modifiers;
    if event.key_code == 0x7B && modifiers.chord() == Modifiers::NONE {
        return vec!["f12".to_owned()];
    }
    if modifiers.intersection(Modifiers::CONTROL | Modifiers::OPTION | Modifiers::COMMAND)
        == Modifiers::NONE
    {
        return Vec::new();
    }
    let shift = modifiers.contains(Modifiers::SHIFT);
    let mut out: Vec<String> = Vec::with_capacity(3);
    let mut push = |keys: String| {
        if !out.contains(&keys) {
            out.push(keys);
        }
    };
    if let Some(key) = typed_key(event) {
        push(format!("{}{key}", prefix(modifiers, shift)));
        if shift && !key.chars().all(|c| c.is_alphanumeric()) {
            push(format!("{}{key}", prefix(modifiers, false)));
        }
    } else if let Some(key) = named_key(event.key_code) {
        push(format!("{}{key}", prefix(modifiers, shift)));
    }
    out
}

pub const CHROMIUM_FINDS_IN_LINUX_PAGES: &[&str] = &[
    "findInPage",
    "findNext",
    "findPrevious",
    "findAndReplace",
    "useSelectionForFind",
];

pub const CHROMIUM_RUNS_ON_LINUX_PAGES: &[&str] = &[
    "print",
    "printWithSystemDialog",
    "savePage",
    "taskManager",
    "caretBrowsing",
];

pub fn chromium_keeps_unhandled(command: &str) -> bool {
    CHROMIUM_FINDS_IN_LINUX_PAGES.contains(&command)
        || CHROMIUM_RUNS_ON_LINUX_PAGES.contains(&command)
}

pub fn unhandled_keystrokes(event: &KeyEvent) -> Vec<String> {
    let keys = keystrokes(event);
    if !keys.is_empty() || event.kind != KeyEventKind::Down {
        return keys;
    }
    match event.key_code {
        0x70..=0x87 => named_key(event.key_code)
            .map(|key| {
                vec![format!(
                    "{}{key}",
                    prefix(Modifiers::NONE, event.modifiers.contains(Modifiers::SHIFT))
                )]
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AppContext as _;

    fn press(key_code: u16, characters: &str, modifiers: Modifiers) -> KeyEvent {
        KeyEvent {
            kind: KeyEventKind::Down,
            key_code,
            characters: String::new(),
            characters_ignoring_modifiers: characters.to_owned(),
            modifiers,
            is_repeat: false,
        }
    }

    #[test]
    fn chromium_key_codes_read_as_the_keystrokes_gpui_binds() {
        let ctrl = Modifiers::CONTROL;
        assert_eq!(keystrokes(&press(0x54, "t", ctrl)), ["ctrl-t"]);
        assert_eq!(keystrokes(&press(0x4C, "l", ctrl)), ["ctrl-l"]);
        assert_eq!(keystrokes(&press(0xBC, ",", ctrl)), ["ctrl-,"]);
        assert_eq!(keystrokes(&press(0x09, "\t", ctrl)), ["ctrl-tab"]);
        assert_eq!(
            keystrokes(&press(0x09, "\t", ctrl | Modifiers::SHIFT)),
            ["ctrl-shift-tab"]
        );
        assert_eq!(
            keystrokes(&press(0x54, "T", ctrl | Modifiers::SHIFT)),
            ["ctrl-shift-t"]
        );
        assert_eq!(keystrokes(&press(0x22, "", ctrl)), ["ctrl-pagedown"]);
        assert_eq!(keystrokes(&press(0x31, "1", Modifiers::OPTION)), ["alt-1"]);
        assert_eq!(keystrokes(&press(0x74, "", ctrl)), ["ctrl-f5"]);
        assert_eq!(
            keystrokes(&press(0x4B, "k", Modifiers::COMMAND)),
            ["super-k"]
        );
    }

    #[test]
    fn a_key_the_page_left_alone_also_reads_as_a_bare_function_key() {
        assert_eq!(
            unhandled_keystrokes(&press(0x75, "", Modifiers::NONE)),
            ["f6"]
        );
        assert_eq!(
            unhandled_keystrokes(&press(0x74, "", Modifiers::SHIFT)),
            ["shift-f5"]
        );
        assert_eq!(
            unhandled_keystrokes(&press(0x4A, "j", Modifiers::CONTROL)),
            ["ctrl-j"]
        );
        assert!(unhandled_keystrokes(&press(0x4A, "j", Modifiers::NONE)).is_empty());
        assert!(unhandled_keystrokes(&press(0x0D, "\r", Modifiers::SHIFT)).is_empty());
        let mut released = press(0x75, "", Modifiers::NONE);
        released.kind = KeyEventKind::Up;
        assert!(unhandled_keystrokes(&released).is_empty());
    }

    #[test]
    fn a_shifted_symbol_also_reads_as_the_symbol_it_types() {
        let keys = keystrokes(&press(0xBC, "<", Modifiers::CONTROL | Modifiers::SHIFT));
        assert_eq!(keys, ["ctrl-shift-<", "ctrl-<"]);
        let keys = keystrokes(&press(0xBB, "+", Modifiers::CONTROL | Modifiers::SHIFT));
        assert_eq!(keys, ["ctrl-shift-+", "ctrl-+"]);
    }

    #[test]
    fn the_layouts_own_character_wins_over_the_key_position() {
        let ctrl = Modifiers::CONTROL;
        assert_eq!(
            keystrokes(&press(0x31, "&", ctrl)),
            ["ctrl-&"],
            "AZERTY & sits where US 1 is, and GPUI reads it as &"
        );
        assert_eq!(keystrokes(&press(0x5A, "w", ctrl)), ["ctrl-w"]);
        assert_eq!(keystrokes(&press(0xBC, ";", ctrl)), ["ctrl-;"]);
        assert_eq!(keystrokes(&press(0x31, "", ctrl)), ["ctrl-1"]);
        assert_eq!(keystrokes(&press(0x20, " ", ctrl)), ["ctrl-space"]);
    }

    #[test]
    fn control_let_go_before_the_queued_action_runs_reads_as_released() {
        let mut holds = PageHolds::default();
        let hold = holds.take(Modifiers::CONTROL);
        assert_eq!(holds.active(), None);
        holds.release(Modifiers::CONTROL);
        holds.activate(hold, true);
        assert_eq!(holds.active(), Some(Modifiers::NONE));
        holds.finish(hold);
        assert_eq!(holds.active(), None);
    }

    #[test]
    fn back_to_back_page_shortcuts_keep_their_own_modifiers() {
        let mut holds = PageHolds::default();
        let switcher = holds.take(Modifiers::CONTROL);
        let profile = holds.take(Modifiers::CONTROL | Modifiers::OPTION);
        assert_ne!(switcher, profile);
        holds.activate(switcher, true);
        assert_eq!(holds.active(), Some(Modifiers::CONTROL));
        holds.release(Modifiers::OPTION);
        assert_eq!(holds.active(), Some(Modifiers::CONTROL));
        holds.finish(switcher);
        holds.activate(profile, true);
        assert_eq!(
            holds.active(),
            Some(Modifiers::CONTROL),
            "the second command keeps its own keys and sees the release reported in between"
        );
        holds.finish(profile);
        holds.finish(switcher);
        holds.activate(switcher, true);
        assert_eq!(holds.active(), None, "a finished hold never comes back");
    }

    #[test]
    fn a_window_that_lost_focus_before_the_action_runs_holds_no_keys() {
        let mut holds = PageHolds::default();
        let hold = holds.take(Modifiers::CONTROL);
        holds.activate(hold, false);
        assert_eq!(holds.active(), Some(Modifiers::NONE));
    }

    gpui::actions!(linux_page_keys_test, [Probe]);

    type SharedHolds = std::rc::Rc<std::cell::RefCell<PageHolds>>;
    type SeenKeys = std::rc::Rc<std::cell::RefCell<Vec<Option<Modifiers>>>>;

    struct ProbeView {
        focus: gpui::FocusHandle,
        holds: SharedHolds,
        seen: SeenKeys,
    }

    impl gpui::Render for ProbeView {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use gpui::{InteractiveElement, Styled};
            let holds = std::rc::Rc::clone(&self.holds);
            let seen = std::rc::Rc::clone(&self.seen);
            gpui::div()
                .size_full()
                .track_focus(&self.focus)
                .on_action(move |_: &Probe, _, _| seen.borrow_mut().push(holds.borrow().active()))
        }
    }

    fn probe_window(cx: &mut gpui::TestAppContext) -> (AnyWindowHandle, SharedHolds, SeenKeys) {
        let holds = std::rc::Rc::new(std::cell::RefCell::new(PageHolds::default()));
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let window: AnyWindowHandle = cx
            .add_window({
                let holds = std::rc::Rc::clone(&holds);
                let seen = std::rc::Rc::clone(&seen);
                move |window, cx| {
                    let focus = cx.focus_handle();
                    window.focus(&focus, cx);
                    ProbeView { focus, holds, seen }
                }
            })
            .into();
        cx.update_window(window, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        (window, holds, seen)
    }

    fn stepper(holds: &SharedHolds, hold: u64) -> impl Fn(HoldStep, &mut App) + Clone + 'static {
        let holds = std::rc::Rc::clone(holds);
        move |step, _| match step {
            HoldStep::Activate { window_active } => {
                holds.borrow_mut().activate(hold, window_active)
            }
            HoldStep::Finish => holds.borrow_mut().finish(hold),
        }
    }

    #[gpui::test]
    fn the_hold_lasts_until_gpui_has_run_the_deferred_action(cx: &mut gpui::TestAppContext) {
        let (window, holds, seen) = probe_window(cx);
        let first = holds.borrow_mut().take(Modifiers::CONTROL);
        holds.borrow_mut().release(Modifiers::CONTROL);
        let second = holds
            .borrow_mut()
            .take(Modifiers::CONTROL | Modifiers::SHIFT);
        cx.update(|cx| {
            dispatch_page_shortcut(window, Box::new(Probe), cx, stepper(&holds, first));
            dispatch_page_shortcut(window, Box::new(Probe), cx, stepper(&holds, second));
        });
        cx.run_until_parked();
        assert_eq!(
            *seen.borrow(),
            [
                Some(Modifiers::NONE),
                Some(Modifiers::CONTROL | Modifiers::SHIFT)
            ],
            "each queued action sees its own keys, including a release that came before it ran"
        );
        assert_eq!(holds.borrow().active(), None);
    }

    #[gpui::test]
    fn an_inactive_window_runs_the_action_with_no_keys_held(cx: &mut gpui::TestAppContext) {
        let (window, holds, seen) = probe_window(cx);
        let hold = holds.borrow_mut().take(Modifiers::CONTROL);
        gpui::VisualTestContext::from_window(window, cx).deactivate_window();
        let active = cx
            .update_window(window, |_, window, _| window.is_window_active())
            .unwrap();
        assert!(!active, "the window was blurred before the action ran");
        cx.update(|cx| dispatch_page_shortcut(window, Box::new(Probe), cx, stepper(&holds, hold)));
        cx.run_until_parked();
        assert_eq!(*seen.borrow(), [Some(Modifiers::NONE)]);
    }

    #[test]
    fn a_released_modifier_key_names_the_modifier_it_lets_go() {
        for (key_code, modifier) in [
            (0x11, Modifiers::CONTROL),
            (0xA2, Modifiers::CONTROL),
            (0xA3, Modifiers::CONTROL),
            (0x10, Modifiers::SHIFT),
            (0x12, Modifiers::OPTION),
            (0xA5, Modifiers::OPTION),
            (0x5B, Modifiers::COMMAND),
        ] {
            assert_eq!(released_modifier(key_code), Some(modifier), "{key_code:#x}");
        }
        assert_eq!(released_modifier(0x54), None);
        assert_eq!(released_modifier(0x14), None);
    }

    #[test]
    fn the_switcher_stays_open_only_while_its_chord_key_is_down() {
        let ctrl_tab = ardia_state::shortcuts::Modifiers {
            command: true,
            ..ardia_state::shortcuts::Modifiers::NONE
        };
        assert!(switcher_keys_held(ctrl_tab, Modifiers::CONTROL));
        assert!(switcher_keys_held(
            ctrl_tab,
            Modifiers::CONTROL | Modifiers::SHIFT
        ));
        assert!(!switcher_keys_held(ctrl_tab, Modifiers::NONE));
        assert!(!switcher_keys_held(ctrl_tab, Modifiers::SHIFT));
    }

    #[test]
    fn typing_releases_and_unknown_keys_give_nothing() {
        assert!(keystrokes(&press(0x54, "t", Modifiers::NONE)).is_empty());
        assert!(keystrokes(&press(0x54, "T", Modifiers::SHIFT)).is_empty());
        let mut released = press(0x54, "t", Modifiers::CONTROL);
        released.kind = KeyEventKind::Up;
        assert!(keystrokes(&released).is_empty());
        assert!(keystrokes(&press(0xE5, "", Modifiers::CONTROL)).is_empty());
    }
}
