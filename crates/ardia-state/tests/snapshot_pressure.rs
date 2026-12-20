use ardia_state::actions::{Action, NewTab};
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, BrowserStore};
use std::sync::{Arc, Barrier};
use std::time::Instant;

#[test]
fn snapshot_during_tab_import() {
    let mut samples = Vec::new();
    let iterations = if cfg!(debug_assertions) { 2 } else { 64 };
    for _ in 0..iterations {
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(
                SessionData::fresh(LoadOptions::default()),
                1_795_000_000_000,
            ),
            IdGen::with_launch("import"),
        ));
        let window = store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        let initial = store.snapshot().tabs.len();
        let writer = store.clone();
        let start = Arc::new(Barrier::new(2));
        let ready = start.clone();
        let worker = std::thread::spawn(move || {
            writer
                .dispatch_batch_with(|tx| {
                    ready.wait();
                    for n in 0..400 {
                        tx.run_batch_action(Action::NewTab {
                            window: window.clone(),
                            tab: NewTab {
                                url: Some(format!("https://example.test/{n}")),
                                background: true,
                                ..NewTab::default()
                            },
                        })?;
                    }
                    Ok(())
                })
                .unwrap();
        });
        start.wait();
        let began = Instant::now();
        let state = store.snapshot();
        samples.push(began.elapsed().as_nanos());
        assert!(state.tabs.len() == initial || state.tabs.len() == initial + 400);
        worker.join().unwrap();
        assert_eq!(store.snapshot().tabs.len(), initial + 400);
    }
    println!("snapshot_ns={samples:?}");
}
