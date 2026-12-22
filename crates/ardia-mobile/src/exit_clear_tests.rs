use std::path::Path;

use ardia_mobile_store::history::{Transition, VisitInput};
use ardia_mobile_store::{OpenRequest, SettingKey, SettingValue, TabAction, TabOrigin, now_ms};

use super::*;
use crate::tests::config;

const KEPT: &str = "https://kept.example/";

async fn opened(dir: &Path) -> std::sync::Arc<Core> {
    Core::open(config(dir, None)).await.unwrap()
}

fn flag(core: &Core, key: SettingKey) -> bool {
    core.settings().get(key) == SettingValue::Bool(true)
}

fn turn(core: &Core, on: bool) {
    core.settings()
        .set(SettingKey::ClearDataOnExit, SettingValue::Bool(on))
        .unwrap();
}

async fn browse(core: &Core) {
    let tabs = core.tabs();
    let mut ids = Vec::new();
    for (index, url) in [
        "https://a.example/",
        "https://b.example/",
        "https://c.example/",
    ]
    .into_iter()
    .enumerate()
    {
        let request = OpenRequest::new(url, TabOrigin::Typed);
        let now = i64::try_from(index).unwrap();
        tabs.apply(TabAction::Open { request }, now).unwrap();
        ids.push(tabs.snapshot().selected_id.unwrap());
    }
    core.tab_groups()
        .create("Trip".to_owned(), ids[..2].to_vec(), 4)
        .unwrap();
    tabs.apply(TabAction::Close { id: ids[2].clone() }, 5)
        .unwrap();
    core.history()
        .record_visit(VisitInput {
            url: "https://a.example/".to_owned(),
            title: "A".to_owned(),
            visited_ms: now_ms(),
            space_id: None,
            transition: Transition::Typed,
            is_private: false,
        })
        .await
        .unwrap();
}

async fn keep_things(core: &Core) {
    core.reading_list()
        .add(KEPT.to_owned(), "Kept".to_owned())
        .await
        .unwrap();
}

async fn visits(core: &Core) -> usize {
    core.history()
        .page(None, String::new(), 10, None)
        .await
        .unwrap()
        .len()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_exit_forgets_tabs_archive_groups_and_history_for_good() {
    let dir = tempfile::tempdir().unwrap();
    let core = opened(dir.path()).await;
    turn(&core, true);
    core.clear_on_exit().became_active().unwrap();
    browse(&core).await;
    keep_things(&core).await;
    assert_eq!(core.tabs().snapshot().archived_count, 1);
    let clearing = core.clear_on_exit();
    let attempt = clearing.begin_leaving().unwrap();
    assert!(clearing.forget_session(attempt).await.unwrap());
    assert!(flag(&core, SettingKey::ClearDataOnExitPending));
    assert!(clearing.finish(attempt, true).unwrap());
    core.close().await.unwrap();

    let again = opened(dir.path()).await;
    let snapshot = again.tabs().snapshot();
    assert_eq!(snapshot.open, []);
    assert_eq!(snapshot.archived_count, 0);
    assert!(!snapshot.can_reopen);
    assert_eq!(again.tab_groups().list(), []);
    assert_eq!(visits(&again).await, 0);
    let reading = again.reading_list().list(false, 10).await.unwrap();
    assert_eq!(reading.len(), 1);
    assert_eq!(reading[0].url, KEPT);
    assert!(flag(&again, SettingKey::ClearDataOnExit));
    assert_eq!(again.clear_on_exit().begin_launch(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_that_was_killed_is_cleared_by_the_next_launch() {
    let dir = tempfile::tempdir().unwrap();
    let core = opened(dir.path()).await;
    turn(&core, true);
    browse(&core).await;
    core.close().await.unwrap();

    let again = opened(dir.path()).await;
    let clearing = again.clear_on_exit();
    let attempt = clearing.begin_launch().unwrap();
    assert!(clearing.forget_session(attempt).await.unwrap());
    assert!(!clearing.finish(attempt, false).unwrap());
    again.close().await.unwrap();

    let third = opened(dir.path()).await;
    let clearing = third.clear_on_exit();
    let attempt = clearing.begin_launch().unwrap();
    assert!(clearing.forget_session(attempt).await.unwrap());
    assert!(clearing.finish(attempt, true).unwrap());
    assert_eq!(third.tabs().snapshot().open, []);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn coming_back_before_the_exit_finishes_keeps_the_new_visit_marked() {
    let dir = tempfile::tempdir().unwrap();
    let core = opened(dir.path()).await;
    turn(&core, true);
    let clearing = core.clear_on_exit();
    let attempt = clearing.begin_leaving().unwrap();
    clearing.became_active().unwrap();
    browse(&core).await;
    assert!(!clearing.forget_session(attempt).await.unwrap());
    assert_eq!(core.tabs().snapshot().open.len(), 2);
    assert_eq!(visits(&core).await, 1);
    assert!(!clearing.finish(attempt, true).unwrap());
    assert!(flag(&core, SettingKey::ClearDataOnExitPending));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_cleared_while_the_setting_is_off() {
    let dir = tempfile::tempdir().unwrap();
    let core = opened(dir.path()).await;
    browse(&core).await;
    let clearing = core.clear_on_exit();
    clearing.became_active().unwrap();
    assert_eq!(clearing.begin_leaving(), None);
    turn(&core, true);
    let attempt = clearing.begin_leaving().unwrap();
    turn(&core, false);
    assert!(!clearing.is_current(attempt));
    assert!(!flag(&core, SettingKey::ClearDataOnExitPending));
    core.close().await.unwrap();
    let again = opened(dir.path()).await;
    assert_eq!(again.clear_on_exit().begin_launch(), None);
    assert_eq!(again.tabs().snapshot().open.len(), 2);
}
