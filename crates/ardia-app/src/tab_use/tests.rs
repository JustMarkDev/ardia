use ardia_engine::{EngineEvent, MediaAccess, PipState};
use ardia_state::TabId;
use ardia_state::tab_use::{KeptOpen, TabUse};
use serde_json::json;

use crate::tab_lifecycle::tests::World;
use crate::webkit::services::PageMessage;

fn published(world: &World, tab: &TabId) -> TabUse {
    world.app.store().snapshot().tabs[tab].live.in_use
}

fn kept(world: &World, tab: &TabId) -> bool {
    KeptOpen::of(&world.app.store().snapshot()).keeps(tab)
}

#[test]
fn picture_in_picture_reaches_the_shared_answer_and_leaves_it() {
    let world = World::new(1);
    let tab = &world.hidden[0];
    assert!(!kept(&world, tab));
    for active in [true, false] {
        world.engine.emit(EngineEvent::PipChanged {
            tab: world.engine_tab(tab),
            state: PipState {
                active,
                ..PipState::default()
            },
        });
        world.pump();
        assert_eq!(
            published(&world, tab).contains(TabUse::PICTURE_IN_PICTURE),
            active
        );
        assert_eq!(kept(&world, tab), active);
    }
}

#[test]
fn camera_microphone_and_screen_capture_reach_the_shared_answer_and_leave_it() {
    let world = World::new(1);
    let tab = &world.hidden[0];
    let on = |camera, microphone, screen| MediaAccess {
        camera,
        microphone,
        screen,
    };
    for access in [
        on(true, false, false),
        on(false, true, false),
        on(false, false, true),
    ] {
        for (access, capturing) in [(access, true), (MediaAccess::default(), false)] {
            world.engine.emit(EngineEvent::MediaAccessChanged {
                tab: world.engine_tab(tab),
                access,
            });
            world.pump();
            assert_eq!(
                published(&world, tab).contains(TabUse::CAPTURING),
                capturing
            );
            assert_eq!(kept(&world, tab), capturing);
        }
    }
}

#[test]
fn a_silent_playing_session_reaches_the_shared_answer_and_leaves_it() {
    let world = World::new(1);
    let tab = &world.hidden[0];
    for (state, playing) in [("playing", true), ("paused", false)] {
        world.app.webkit_media_message(
            tab,
            &PageMessage {
                kind: "nowPlaying".into(),
                data: json!({
                    "title": "Talk",
                    "playbackState": state,
                    "controllable": true,
                }),
                frame: "webkit".into(),
                main_frame: true,
                origin: None,
                autofill: false,
                page_url: None,
            },
        );
        assert!(!world.app.store().snapshot().tabs[tab].live.audible);
        assert_eq!(published(&world, tab).contains(TabUse::PLAYING), playing);
        assert_eq!(kept(&world, tab), playing);
    }
}
