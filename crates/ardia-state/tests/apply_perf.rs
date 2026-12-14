mod common;

use ardia_state::actions::{Action, PageUpdate};
use ardia_state::model::TabPin;
use common::World;
use std::hint::black_box;
use std::time::Instant;

#[test]
fn pinned_dispatch() {
    let (size, ticks, switches) = if cfg!(debug_assertions) {
        (40, 100, 50)
    } else {
        (400, 10_000, 5_000)
    };
    let mut w = World::new();
    let window = w.open();
    let mut pins = Vec::new();
    for pin in [TabPin::TILE, TabPin::Row, TabPin::TILE, TabPin::Row] {
        let tab = w.open_tab(&window, &format!("https://app{}.example/", pins.len()));
        w.act(Action::SetPin {
            tab: tab.clone(),
            pin: Some(pin),
        });
        pins.push(tab);
    }
    while w.state.tabs.len() < size {
        w.open_tab(&window, "https://example.org/");
    }
    assert_eq!(w.state.tabs.len(), size);
    assert!(!w.state.settings.share_tabs_across_windows);
    let start = Instant::now();
    for i in 0..ticks {
        let action = Action::UpdatePage {
            tab: pins[0].clone(),
            update: PageUpdate {
                progress: Some((i % 101) as f32 / 100.0),
                ..Default::default()
            },
        };
        black_box(w.try_act(action).unwrap());
    }
    let progress = start.elapsed();
    let start = Instant::now();
    for i in 0..switches {
        let action = Action::ActivateTab {
            tab: pins[i % pins.len()].clone(),
        };
        black_box(w.try_act(action).unwrap());
    }
    let switches = start.elapsed();
    println!(
        "progress_ns={} switches_ns={}",
        progress.as_nanos(),
        switches.as_nanos()
    );
}
