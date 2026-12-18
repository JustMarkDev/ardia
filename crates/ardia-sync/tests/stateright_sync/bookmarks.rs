use std::sync::Arc;

use ardia_state::bookmarks::{BookmarkNode, BookmarkTree};
use ardia_state::ids::IdGen;
use ardia_state::sync_engine::Adapter;
use ardia_state::{BookmarkId, BrowserState, BrowserStore, ProfileId};
use ardia_sync::adapters::{CycleContext, CycleView, bookmarks};
use ardia_sync::host::SyncHost;
use ardia_sync::store::Head;
use ardia_sync::store::invariants::{
    GrowthLimits, GrowthSample, bounded_applying, check_growth_bound, snapshot_len_of,
};

use super::{KEY, World};

pub(super) fn run<T>(
    device: &str,
    title: &Option<String>,
    cycle: impl FnOnce(Box<dyn Adapter>) -> T,
) -> (T, Option<String>) {
    let profile = ProfileId::default_profile();
    let mut state = BrowserState::default();
    let engine = state.engine_profile(&profile);
    let mut tree = BookmarkTree::new(&engine, 0);
    let id = &KEY[3..];
    if let Some(title) = title {
        let bar = tree.bar();
        tree = BookmarkTree::from_nodes(
            &engine,
            vec![
                BookmarkNode::Folder {
                    id: bar.clone(),
                    parent_id: None,
                    title: "Bar".into(),
                    children: vec![BookmarkId::new(id)],
                    added_at: 0,
                    sync_key: None,
                },
                BookmarkNode::Url {
                    id: BookmarkId::new(id),
                    parent_id: bar,
                    title: title.clone(),
                    url: "https://example.org/".into(),
                    favicon: None,
                    added_at: 7,
                    sync_key: None,
                },
            ],
            0,
        );
    }
    Arc::make_mut(&mut state.bookmarks).insert(engine, Arc::new(tree));
    let store = Arc::new(BrowserStore::in_memory(state, IdGen::with_launch(device)));
    let host = SyncHost::detached(store.clone());
    let cx = CycleContext {
        view: CycleView::live(&host),
        host,
        doc: Default::default(),
        device_id: device.into(),
        device_name: device.into(),
        app_records: Default::default(),
        memory: Default::default(),
        details: Default::default(),
        removed_profile_keys: Default::default(),
        removed_device_keys: Default::default(),
        keys: None,
    };
    let result = cycle(bookmarks::adapter(&cx, &profile));
    let state = store.snapshot();
    let tree = state.bookmarks_of(&profile).unwrap();
    let title = tree.get(id).map(|node| node.title().to_owned());
    assert_eq!(
        tree.children(tree.bar().as_str()).len(),
        usize::from(title.is_some())
    );
    (result, title)
}

pub(super) fn growth(before: &World, after: &World) {
    for i in 0..2 {
        let samples = [before, after]
            .into_iter()
            .enumerate()
            .map(|(cycle, w)| {
                let s = &w.peers[i].scope;
                let head = Head {
                    setup: Some("test".into()),
                    device: Some(super::DEVICES[i].into()),
                    scopes: Arc::new([("app".into(), s.clone())].into()),
                    sgens: Arc::new([("app".into(), "bookmarks".into())].into()),
                    ..Head::default()
                };
                bounded_applying(&head, 1).unwrap();
                assert!(s.applying.is_none());
                GrowthSample {
                    cycle,
                    snapshot_bytes: snapshot_len_of(&head).unwrap(),
                    vault_files: w.files.len(),
                    vault_bytes: w.files.iter().map(|p| p.payload.len() as u64).sum(),
                    journal_files: s.journal.iter().flatten().count(),
                    outbox_ops: s.outbox.len(),
                    unapplied_keys: s.unapplied.len(),
                    ..GrowthSample::default()
                }
            })
            .collect::<Vec<_>>();
        check_growth_bound(&samples, &GrowthLimits::strict_settled(0, 1)).unwrap();
    }
}
