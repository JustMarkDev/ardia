use ardia_state::ProfileId;
use ardia_state::actions::{Action, ProfilePatch};
use ardia_theme::ProfileColor;

use super::rebase_tests::default_profile;
use super::tests::{Mac, mac, tmp};

#[derive(Debug, PartialEq, Eq)]
struct Look {
    name: String,
    color: ProfileColor,
    share_top_apps: bool,
    sync_tabs: bool,
}

fn look(mac: &Mac, profile: &ProfileId) -> Look {
    let state = mac.store.snapshot();
    let found = &state.profiles[profile];
    Look {
        name: found.name.clone(),
        color: found.color.preset(),
        share_top_apps: found.share_top_apps,
        sync_tabs: found.sync_tabs,
    }
}

fn changed() -> Look {
    Look {
        name: "Renamed on A".into(),
        color: ProfileColor::Green,
        share_top_apps: true,
        sync_tabs: true,
    }
}

fn change(mac: &Mac, profile: &ProfileId) {
    let to = changed();
    let patch = ProfilePatch {
        name: Some(to.name),
        color: Some(to.color),
        share_top_apps: Some(to.share_top_apps),
        sync_tabs: Some(to.sync_tabs),
        ..ProfilePatch::default()
    };
    mac.store
        .dispatch(Action::UpdateProfile {
            profile: profile.clone(),
            patch,
        })
        .unwrap();
}

fn settle(a: &Mac, b: &Mac) {
    for _ in 0..3 {
        b.cycles(1);
        a.cycles(1);
    }
}

#[test]
fn changes_made_elsewhere_while_a_profile_is_off_land_when_it_is_turned_on_in_every_sync_order() {
    let profile = default_profile();
    for order in 0..16_u32 {
        let (folder, a, b) = (tmp(), mac("skipped-a"), mac("skipped-b"));
        let path = a.turn_on_dir(folder.path());
        b.engine.enter_phrase(&path, &a.words()).unwrap();
        b.cycles(2);
        let before = look(&b, &profile);
        assert!(b.engine.set_profile_synced(&profile, false));
        change(&a, &profile);
        for step in 0..4 {
            if order >> step & 1 == 0 { &a } else { &b }.cycles(1);
            assert_eq!(look(&b, &profile), before, "order {order:04b}");
        }
        assert!(b.engine.set_profile_synced(&profile, true));
        settle(&a, &b);
        assert_eq!(look(&b, &profile), changed(), "order {order:04b}");
        assert_eq!(look(&a, &profile), changed(), "order {order:04b}");
    }
}

#[test]
fn a_rename_made_here_after_the_profile_is_back_on_still_syncs_out() {
    let profile = default_profile();
    let (folder, a, b) = (tmp(), mac("back-on-a"), mac("back-on-b"));
    let path = a.turn_on_dir(folder.path());
    b.engine.enter_phrase(&path, &a.words()).unwrap();
    b.cycles(2);
    assert!(b.engine.set_profile_synced(&profile, false));
    b.cycles(1);
    assert!(b.engine.set_profile_synced(&profile, true));
    b.cycles(1);
    change(&b, &profile);
    settle(&a, &b);
    assert_eq!(look(&a, &profile), changed());
    assert_eq!(look(&b, &profile), changed());
}
