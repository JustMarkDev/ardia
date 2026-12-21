use super::*;
use ardia_state::actions::{Action, NewTab};
use ardia_state::model::TabPin;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::NewTabTarget;

struct World {
    state: BrowserState,
    ids: ardia_state::IdGen,
    window: WindowId,
    clock: i64,
}

impl World {
    fn new(launch: &str) -> Self {
        let ids = ardia_state::IdGen::with_launch(launch);
        let mut state =
            BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1_000);
        let window = state
            .apply(
                Action::OpenWindow {
                    kind: ardia_state::windows::WindowKind::Main,
                    profile: None,
                    url: None,
                    frame: None,
                },
                2_000,
                &ids,
            )
            .unwrap()
            .window
            .unwrap();
        let mut world = World {
            state,
            ids,
            window,
            clock: 3_000,
        };
        let profile = world
            .state
            .window(world.window.as_str())
            .unwrap()
            .profile_id
            .clone();
        world.act(Action::RecordVisit {
            profile,
            url: "https://github.com/".into(),
            title: "GitHub".into(),
            favicon: None,
        });
        world
    }

    fn act(&mut self, action: Action) -> ardia_state::actions::Outcome {
        self.clock += 1_000;
        self.state.apply(action, self.clock, &self.ids).unwrap()
    }

    fn tab(&mut self, url: &str, pin: Option<TabPin>, background: bool) -> TabId {
        self.act(Action::NewTab {
            window: self.window.clone(),
            tab: NewTab {
                url: Some(url.into()),
                pin,
                background,
                ..Default::default()
            },
        })
        .tab
        .unwrap()
    }

    fn switch_to_open_tabs_first(&mut self, on: bool) {
        self.act(Action::UpdateSettings {
            patch: SettingsPatch::new().set("commandBarSwitchToTab", on),
            from_sync: false,
        });
    }

    fn type_into(
        &self,
        new_tab: Option<NewTabTarget>,
        text: &str,
        cx: &mut gpui::TestAppContext,
    ) -> CommandPanel {
        let mut panel = cx.update(CommandPanel::new);
        panel.open = true;
        panel.new_tab = new_tab;
        for end in 1..=text.len() {
            cx.update(|cx| {
                panel.input.update(cx, |input, cx| {
                    input.set_text(text[..end].to_owned(), false, cx)
                });
                panel.refresh(&self.state, &self.window, false, 20_000, cx);
            });
        }
        panel
    }
}

fn row_tab(row: Option<&Suggestion>) -> Option<&TabId> {
    match row {
        Some(Suggestion::Page { tab_id, .. }) => tab_id.as_ref(),
        _ => None,
    }
}

fn first_tab(panel: &CommandPanel) -> Option<&TabId> {
    row_tab(panel.result.items.first())
}

fn lists_tab(panel: &CommandPanel, tab: &TabId) -> bool {
    panel
        .result
        .items
        .iter()
        .any(|row| row_tab(Some(row)) == Some(tab))
}

#[gpui::test]
fn switch_to_open_tabs_first_off_keeps_a_pinned_tab_below_the_typed_site(
    cx: &mut gpui::TestAppContext,
) {
    let mut world = World::new("switch-setting");
    let pinned = world.tab("https://github.com/org/repo", Some(TabPin::Row), true);
    world.tab("https://example.org/", None, false);

    let on = world.type_into(Some(NewTabTarget::List), "github", cx);
    assert_eq!(first_tab(&on), Some(&pinned));

    world.switch_to_open_tabs_first(false);
    let off = world.type_into(Some(NewTabTarget::List), "github", cx);
    assert_eq!(first_tab(&off), None);
    assert_eq!(off.shown_completion(), ".com");
    assert!(lists_tab(&off, &pinned));

    let address_bar = world.type_into(None, "github", cx);
    assert_eq!(first_tab(&address_bar), None);
    assert!(lists_tab(&address_bar, &pinned));
}

#[gpui::test]
fn new_tab_bar_never_offers_to_switch_to_the_tab_already_shown(cx: &mut gpui::TestAppContext) {
    let mut world = World::new("switch-shown");
    let shown = world.tab("https://github.com/org/repo", None, false);
    assert_eq!(
        CommandPanel::shown_tab(&world.state, &world.window),
        Some(&shown)
    );

    for target in [None, Some(NewTabTarget::List)] {
        let panel = world.type_into(target.clone(), "github", cx);
        assert!(!lists_tab(&panel, &shown), "{target:?}");
        assert_eq!(first_tab(&panel), None, "{target:?}");
    }

    let other = world.tab("https://github.com/org/other", None, true);
    let panel = world.type_into(Some(NewTabTarget::List), "github", cx);
    assert_eq!(first_tab(&panel), Some(&other));
    assert!(!lists_tab(&panel, &shown));
}
