use crate::common::World;
use ardia_state::actions::Action;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;

fn counted(counts: &[(&'static str, u64)], field: &str) -> u64 {
    counts
        .iter()
        .filter(|(name, _)| *name == field)
        .map(|(_, n)| n)
        .sum()
}

#[test]
fn clearing_counts_only_the_clear_that_closes_the_selected_tab() {
    let mut w = World::new();
    let win = w.open();
    w.open_tab(&win, "https://a.com/");
    let shown = w.open_tab(&win, "https://b.com/");
    assert_eq!(w.active(&win), shown);
    let first = w.act(Action::ClearUnpinned {
        window: win.clone(),
    });
    assert!(w.state.tabs.contains_key(&shown), "the selected tab stays");
    assert_eq!(counted(&first.counts, "clear_selected_tab_closes"), 0);
    let second = w.act(Action::ClearUnpinned {
        window: win.clone(),
    });
    assert!(
        !w.state.tabs.contains_key(&shown),
        "the selected tab is cleared"
    );
    assert_eq!(counted(&second.counts, "clear_selected_tab_closes"), 1);
}

#[test]
fn closing_a_window_counts_the_tabs_its_heir_keeps() {
    for share in [true, false] {
        let mut w = World::new();
        let a = w.open();
        w.open_tab(&a, "https://one.com/");
        w.open_tab(&a, "https://two.com/");
        let work = w
            .act(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .profile
            .expect("a profile");
        w.act(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(work),
            url: None,
            frame: None,
        });
        w.act(Action::UpdateSettings {
            patch: SettingsPatch::new().set("shareTabsAcrossWindows", share),
            from_sync: false,
        });
        let closed = w.act(Action::CloseWindow { window: a.clone() });
        assert_eq!(
            counted(&closed.counts, "window_close_tabs_kept"),
            if share { 2 } else { 0 },
            "sharing {share}"
        );
    }
}
