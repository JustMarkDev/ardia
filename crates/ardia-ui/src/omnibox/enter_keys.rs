use ardia_state::BrowserState;
use ardia_state::omnibox::engines::SearchEngine;
use ardia_state::shortcuts::{Key, Modifiers as ShortcutModifiers, Shortcut};
use gpui::Modifiers;

use super::{CommandPanel, Outcome, PanelKey};
use crate::platform::Platform;
use crate::primitives::text_input::SubmitKind;

impl PanelKey {
    pub fn enter_on(platform: Platform, held: Modifiers) -> Self {
        let only_alt = held.alt && !held.shift && !held.control && !held.platform;
        let new_tab = only_alt && !platform.is_mac();
        PanelKey::Enter {
            meta: held.platform || new_tab,
            alt: held.alt && !new_tab,
            shift: held.shift,
            ctrl: held.control,
        }
    }
}

pub fn own_ctrl_enter_command(
    kind: SubmitKind,
    state: &BrowserState,
    platform: Platform,
) -> Option<String> {
    if kind != SubmitKind::Alternate || platform.is_mac() {
        return None;
    }
    let ctrl = ShortcutModifiers {
        command: true,
        ..ShortcutModifiers::NONE
    };
    let ctrl_enter = Shortcut::new(Key::Enter, ctrl);
    let map = state.shortcut_map(platform);
    let mut holders = map.holders(&ctrl_enter).iter();
    holders
        .find(|id| !map.defaults(id).contains(&ctrl_enter))
        .cloned()
}

impl CommandPanel {
    pub fn submit_in_place(
        &mut self,
        kind: SubmitKind,
        engine: &SearchEngine,
        cx: &mut gpui::App,
    ) -> Outcome {
        let ctrl = kind == SubmitKind::Alternate && !crate::platform::current(cx).is_mac();
        let waits = PanelKey::Enter {
            meta: false,
            alt: false,
            shift: false,
            ctrl,
        };
        if ctrl && self.queue_key(waits) {
            return Outcome::Stay;
        }
        self.enter(false, false, false, ctrl, engine, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::omnibox::IndexReady;
    use crate::primitives::text_input::InputEvent;
    use crate::tests::support::Browser;
    use ardia_state::Action;
    use ardia_state::omnibox::suggest::Suggestion;

    #[gpui::test]
    fn ctrl_enter_waits_its_turn_while_suggestions_load(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            crate::platform::set(Platform::Linux, cx);
            let engines = ardia_state::omnibox::engines::built_in_engines();
            let mut panel = CommandPanel::new(cx);
            panel.typed = "apple".into();
            panel.defer_rows();
            let outcome = panel.submit_in_place(SubmitKind::Alternate, &engines[0], cx);
            assert!(matches!(outcome, Outcome::Stay), "{outcome:?}");
            assert_eq!(panel.queued_keys(), 1);
        });
    }

    #[gpui::test]
    fn a_row_picked_while_suggestions_load_wins_over_ctrl_enter(cx: &mut gpui::TestAppContext) {
        const VISITED: [&str; 2] = ["https://fruit.test/apple", "https://garden.test/apple"];
        let browser = Browser::open(cx);
        let page = |browser: &Browser| {
            let state = browser.state();
            let tab = state.active_tab(browser.window.as_str());
            tab.expect("an active tab").url.clone()
        };
        let window = browser.window.clone();
        let state = browser.state();
        let profile = state
            .window(window.as_str())
            .expect("window")
            .profile_id
            .clone();
        for url in VISITED {
            browser.act(
                cx,
                Action::RecordVisit {
                    profile: profile.clone(),
                    url: url.into(),
                    title: "Apple orchard".into(),
                    favicon: None,
                },
            );
        }
        browser.keys(cx, "cmd-l");
        browser.typed(cx, "apple");
        cx.update(|cx| crate::platform::set(Platform::Linux, cx));
        let before = page(&browser);
        let press = |cx: &mut gpui::TestAppContext, event: InputEvent| {
            browser.update(cx, |view, _, cx| {
                view.panel.input.update(cx, |_, cx| cx.emit(event));
            });
            cx.run_until_parked();
        };
        let (row, picked) = browser.update(cx, |view, _, _| {
            let rows = view.panel.result.items.iter().enumerate().skip(1);
            let below = |(at, row): (usize, &Suggestion)| {
                let url = VISITED.into_iter().find(|url| row.url() == Some(*url))?;
                Some((at, url))
            };
            let picked = rows.filter_map(below).next();
            view.panel.defer_rows();
            picked.expect("a visited page is suggested below the top row")
        });
        for _ in 0..row {
            press(cx, InputEvent::Down);
        }
        press(cx, InputEvent::Submit(SubmitKind::Alternate));
        assert_eq!(page(&browser), before, "nothing opens before the rows load");
        browser.update(cx, |view, _, cx| {
            view.panel.input.update(cx, |_, cx| cx.emit(IndexReady));
        });
        cx.run_until_parked();
        assert_eq!(page(&browser), picked, "the picked row wins");
    }
}
