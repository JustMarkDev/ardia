use std::path::Path;
use std::sync::Arc;

use ardia_engine::MockBrowserEngine;

use crate::coordinator::{AppCoordinator, CoordinatorConfig};
use crate::instance::{deliver_queued_in, enqueue};

fn files(queue: &Path) -> usize {
    std::fs::read_dir(queue).map_or(0, |found| found.count())
}

fn app(launch: &str) -> Arc<AppCoordinator> {
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch(launch),
    ));
    let engine = Arc::new(MockBrowserEngine::started());
    AppCoordinator::new(store, engine, CoordinatorConfig::default())
}

fn settle(app: &AppCoordinator) {
    for _ in 0..12 {
        app.poll_parked();
        if app.pump().rounds == 0 && app.poll_parked() == 0 {
            break;
        }
    }
}

fn opened(app: &AppCoordinator, links: &[String]) -> Vec<bool> {
    let state = app.store().snapshot();
    let shows = |link: &String| state.tabs.values().any(|tab| tab.url == *link);
    links.iter().map(shows).collect()
}

#[test]
fn a_crash_at_any_step_of_a_launch_never_loses_a_queued_link() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let start: fn(&Arc<AppCoordinator>, &Path) = |app, _| app.start();
    let deliver: fn(&Arc<AppCoordinator>, &Path) = |app, queue| {
        deliver_queued_in(queue, None, app);
    };
    let pump: fn(&Arc<AppCoordinator>, &Path) = |app, _| {
        app.pump();
    };
    let settled: fn(&Arc<AppCoordinator>, &Path) = |app, _| settle(app);
    let orders = [
        [deliver, deliver, start, pump, settled],
        [deliver, pump, start, pump, settled],
        [start, deliver, deliver, pump, settled],
        [start, pump, deliver, pump, settled],
    ];
    for (order, steps) in orders.iter().enumerate() {
        for count in 1..=3 {
            for crash_after in 0..=steps.len() {
                let case = format!("order {order}, {count} links, crash after {crash_after}");
                let folder = tempfile::tempdir().unwrap();
                let queue = folder.path().canonicalize().unwrap().join("queue");
                let links: Vec<String> = (0..count)
                    .map(|at| format!("https://queued-{at}.test/"))
                    .collect();
                enqueue(&queue, &links).unwrap();

                let first = app("first");
                for step in &steps[..crash_after] {
                    step(&first, &queue);
                }
                let before = opened(&first, &links);
                let kept = files(&queue) > 0;
                drop(first);
                assert!(kept || before.iter().all(|open| *open), "{case}: lost");

                let second = app("second");
                second.start();
                deliver_queued_in(&queue, None, &second);
                settle(&second);
                let after = opened(&second, &links);
                for at in 0..count {
                    assert!(before[at] || after[at], "{case}: link {at} never opened");
                }
                assert_eq!(files(&queue), 0, "{case}: the record is left behind");
                if crash_after == steps.len() {
                    assert!(!after.contains(&true), "{case}: opened twice");
                }
            }
        }
    }
}
