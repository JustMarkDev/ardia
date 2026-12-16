use std::sync::Arc;

use crate::common::World;
use ardia_state::actions::Action;
use ardia_state::model::PageKind;
use ardia_state::settings::{AfterClosingTab, SettingsPatch};

#[test]
fn previously_active_skips_a_frozen_tab_like_an_asleep_one() {
    let mut w = World::new();
    let win = w.open();
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("afterClosingTab", AfterClosingTab::PreviouslyActive),
        from_sync: false,
    });
    let a = w.open_tab(&win, "https://a.test/");
    let b = w.open_tab(&win, "https://b.test/");
    let c = w.open_tab(&win, "https://c.test/");
    for tab in [&a, &b, &c] {
        w.act(Action::ActivateTab { tab: tab.clone() });
    }
    let holder = a.clone();
    {
        let tabs = Arc::make_mut(&mut w.state.tabs);
        let frozen = Arc::make_mut(tabs.get_mut(&b).expect("b"));
        frozen.page.kind = PageKind::Frozen { holder };
    }
    w.close(&[&c]);
    assert_eq!(
        w.active(&win),
        a,
        "the most recent awake tab wins over a more recent frozen one"
    );
}
