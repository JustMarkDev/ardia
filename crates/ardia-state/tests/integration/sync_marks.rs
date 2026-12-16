use std::sync::Arc;

use crate::common::{World, reloaded};
use ardia_state::ProfileId;
use ardia_state::actions::Action;

const NOW: i64 = 1_800_000_000_000;

fn create_as(w: &mut World, id: &str, name: &str) -> ProfileId {
    w.act(Action::CreateProfileAs {
        id: ProfileId::new(id),
        name: name.to_owned(),
        color: None,
        icon: None,
    })
    .profile
    .expect("a profile")
}

#[test]
fn a_profile_added_back_takes_its_old_id_when_it_is_free() {
    let mut w = World::new();
    let id = create_as(&mut w, "p-work", "Work");
    assert_eq!(id, ProfileId::new("p-work"));
    assert_eq!(w.state.profiles[&id].name, "Work");
    assert!(w.state.profile_order.contains(&id));
}

#[test]
fn a_taken_incognito_or_orphaned_id_gets_a_new_one() {
    let mut w = World::new();
    let first = create_as(&mut w, "p-work", "Work");
    let again = create_as(&mut w, "p-work", "Work 2");
    assert_ne!(again, first, "an id already in use is never reused");
    let incognito = create_as(&mut w, "incognito:default", "Private");
    assert!(!incognito.is_incognito());
    Arc::make_mut(&mut w.state.persisted)
        .orphaned_profile_data
        .push("p-left".to_owned());
    let orphaned = create_as(&mut w, "p-left", "Left");
    assert_ne!(
        orphaned,
        ProfileId::new("p-left"),
        "an id whose old data is still being removed isn't handed out"
    );
}

#[test]
fn the_sync_mark_is_saved_with_the_session_and_read_back() {
    let mut w = World::new();
    assert_eq!(w.state.sync_mark(), "");
    let outcome = w.act(Action::SetSyncMark {
        mark: "sm-1".into(),
    });
    assert!(outcome.changes.persists_session());
    assert_eq!(w.state.sync_mark(), "sm-1");
    assert_eq!(w.state.to_session_value()["syncMark"], "sm-1");
    let back = reloaded(&w.state, NOW);
    assert_eq!(back.sync_mark(), "sm-1");
    let same = w.act(Action::SetSyncMark {
        mark: "sm-1".into(),
    });
    assert!(
        !same.changes.persists_session(),
        "an unchanged mark saves nothing"
    );
}

#[test]
fn a_new_sync_mark_saves_the_session_without_touching_pins() {
    use ardia_state::actions::Topics;
    let mut w = World::new();
    let outcome = w.act(Action::SetSyncMark {
        mark: "sm-2".into(),
    });
    assert!(outcome.changes.persists_session());
    assert!(
        !outcome
            .changes
            .topics
            .intersects(Topics::PINS | Topics::PROFILES),
        "only the session's bookkeeping changed"
    );
}

#[test]
fn a_deleted_profile_is_kept_for_sync_until_sync_forgets_it() {
    let mut w = World::new();
    let work = w
        .act(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .profile
        .unwrap();
    assert!(w.state.sync_retired().is_empty());
    w.act(Action::DeleteProfile {
        profile: work.clone(),
    });
    assert_eq!(w.state.sync_retired(), vec![work.as_str().to_owned()]);
    let back = reloaded(&w.state, NOW);
    assert_eq!(
        back.sync_retired(),
        vec![work.as_str().to_owned()],
        "the deletion is saved with the session, so a quit before sync sees it isn't lost"
    );
    w.act(Action::ForgetSyncRetired {
        profiles: vec![work.as_str().to_owned()],
    });
    assert!(w.state.sync_retired().is_empty());
    assert!(w.state.to_session_value().get("syncRetired").is_none());
}

#[test]
fn every_deletion_waits_for_sync_however_many_there_are() {
    let mut w = World::new();
    let mut deleted = Vec::new();
    for n in 0..70 {
        let id = w
            .act(Action::CreateProfile {
                name: format!("P{n}"),
                color: None,
                icon: None,
            })
            .profile
            .unwrap();
        w.act(Action::DeleteProfile {
            profile: id.clone(),
        });
        deleted.push(id.as_str().to_owned());
    }
    assert_eq!(
        w.state.sync_retired(),
        deleted,
        "no deletion is dropped before sync has taken it"
    );
}
