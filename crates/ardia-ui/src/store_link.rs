use std::collections::HashSet;
use std::hash::Hash;
use std::sync::{Arc, Weak};

use ardia_state::store::Update;
use ardia_state::{BrowserState, BrowserStore, Interest, Subscription, TabId, Topics, WindowId};
use futures::channel::mpsc;
use futures::{Stream, StreamExt as _};
use gpui::{AsyncWindowContext, Context, Task, WeakEntity, Window};
use parking_lot::Mutex;

#[cfg(test)]
mod tests;

pub(crate) fn utility_snapshot(store: &BrowserStore) -> Arc<BrowserState> {
    let mut snapshot = store.snapshot();
    let state = Arc::make_mut(&mut snapshot);
    state.history = Arc::default();
    state.typed_redirects = Arc::default();
    state.downloads = Arc::default();
    snapshot
}

pub(crate) fn deliver<V: 'static>(
    view: &WeakEntity<V>,
    cx: &mut AsyncWindowContext,
    missed_one: &mut bool,
    update: impl FnOnce(&mut V, &mut Window, &mut Context<V>),
) -> bool {
    let told = cx.update(|window, cx| view.update(cx, |view, cx| update(view, window, cx)).is_ok());
    told.unwrap_or_else(|problem| {
        let open = view.upgrade().is_some();
        if open && !std::mem::replace(missed_one, true) {
            log::warn!("an open window missed a change: {problem:#}");
        }
        open
    })
}

pub struct StoreLink {
    _subscription: Subscription,
    _task: Task<()>,
}

impl StoreLink {
    pub fn new<V: 'static>(
        store: &BrowserStore,
        interest: Interest,
        window: &Window,
        cx: &mut Context<V>,
        on_change: fn(&mut V, Topics, &mut Window, &mut Context<V>),
    ) -> Self {
        let (sender, mut receiver) = mpsc::unbounded::<Topics>();
        let first = sender.clone();
        let subscription = store.subscribe(interest, move |update| {
            let _ = sender.unbounded_send(update.changes.topics);
        });
        let _ = first.unbounded_send(Topics::ALL);
        let task = cx.spawn_in(window, async move |view, cx| {
            let mut missed_one = false;
            while let Some(mut topics) = receiver.next().await {
                while let Ok(more) = receiver.try_recv() {
                    topics = topics | more;
                }
                if !deliver(&view, cx, &mut missed_one, |view, window, cx| {
                    on_change(view, topics, window, cx)
                }) {
                    break;
                }
            }
        });
        StoreLink {
            _subscription: subscription,
            _task: task,
        }
    }
}

#[derive(Clone, Debug)]
pub struct StoreChange {
    pub topics: Topics,
    pub tabs: Vec<TabId>,
    pub windows: Vec<WindowId>,
    pub progress_only: bool,
    pub revision: u64,
    pub state: Arc<BrowserState>,
}

impl StoreChange {
    pub fn everything(store: &BrowserStore) -> Self {
        let (revision, state) = store.current();
        StoreChange {
            topics: Topics::ALL,
            tabs: Vec::new(),
            windows: Vec::new(),
            progress_only: false,
            revision,
            state,
        }
    }

    pub(crate) fn of(update: &Update) -> Self {
        let changes = &update.changes;
        StoreChange {
            topics: changes.topics,
            tabs: changes.tabs.clone(),
            windows: changes.windows.clone(),
            progress_only: changes.progress_only,
            revision: update.revision,
            state: Arc::clone(&update.state),
        }
    }

    pub fn only_tab_details(&self) -> bool {
        !self.tabs.is_empty()
            && self.windows.is_empty()
            && (Topics::TABS | Topics::LIVE).contains(self.topics)
    }
}

struct PendingChange {
    change: StoreChange,
    tabs: Option<HashSet<TabId>>,
    windows: Option<HashSet<WindowId>>,
}

impl PendingChange {
    fn merge(&mut self, update: &Update) {
        let change = &mut self.change;
        let changes = &update.changes;
        change.progress_only &= changes.progress_only;
        change.topics = change.topics | changes.topics;
        extend_ids(&mut change.tabs, &mut self.tabs, &changes.tabs);
        extend_ids(&mut change.windows, &mut self.windows, &changes.windows);
        if update.revision >= change.revision {
            change.revision = update.revision;
            change.state = Arc::clone(&update.state);
        }
    }
}

fn extend_ids<T: Clone + Eq + Hash>(ids: &mut Vec<T>, seen: &mut Option<HashSet<T>>, more: &[T]) {
    for id in more {
        let new = if ids.len() < 16 {
            !ids.contains(id)
        } else {
            seen.get_or_insert_with(|| ids.iter().cloned().collect())
                .insert(id.clone())
        };
        if new {
            ids.push(id.clone());
        }
    }
}

#[derive(Clone)]
struct ChangeSender {
    pending: Weak<Mutex<Option<PendingChange>>>,
    wake: mpsc::UnboundedSender<()>,
}

impl ChangeSender {
    fn channel() -> (Self, impl Stream<Item = StoreChange>) {
        let pending = Arc::new(Mutex::new(None));
        let (wake, wakes) = mpsc::unbounded();
        let sender = Self {
            pending: Arc::downgrade(&pending),
            wake,
        };
        let changes = wakes.map(move |()| {
            let batch = pending.lock().take().expect("each wake has a change");
            batch.change
        });
        (sender, changes)
    }

    fn send(&self, update: &Update) {
        let Some(pending) = self.pending.upgrade() else {
            return;
        };
        let mut slot = pending.lock();
        if let Some(change) = slot.as_mut() {
            change.merge(update);
            return;
        }
        *slot = Some(PendingChange {
            change: StoreChange::of(update),
            tabs: None,
            windows: None,
        });
        drop(slot);
        let _ = self.wake.unbounded_send(());
    }
}

fn scoped_changes_after(
    store: &BrowserStore,
    interest: Interest,
    applied_revision: Option<u64>,
) -> (Subscription, impl Stream<Item = StoreChange> + use<>) {
    let (sender, changes) = ChangeSender::channel();
    let listener = sender.clone();
    let subscription = store.subscribe(interest, move |update| listener.send(update));
    let (revision, state) = store.current();
    if applied_revision.is_some_and(|applied| revision <= applied) {
        return (subscription, changes);
    }
    sender.send(&Update {
        revision,
        state,
        changes: Arc::new(ardia_state::ChangeSet {
            topics: Topics::ALL,
            ..Default::default()
        }),
        stamp: None,
    });
    (subscription, changes)
}

impl StoreLink {
    pub fn scoped<V: 'static>(
        store: &BrowserStore,
        interest: Interest,
        window: &Window,
        cx: &mut Context<V>,
        on_change: fn(&mut V, StoreChange, &mut Window, &mut Context<V>),
    ) -> Self {
        Self::scoped_after(store, interest, None, window, cx, on_change)
    }

    pub fn scoped_from_revision<V: 'static>(
        store: &BrowserStore,
        interest: Interest,
        applied_revision: u64,
        window: &Window,
        cx: &mut Context<V>,
        on_change: fn(&mut V, StoreChange, &mut Window, &mut Context<V>),
    ) -> Self {
        Self::scoped_after(
            store,
            interest,
            Some(applied_revision),
            window,
            cx,
            on_change,
        )
    }

    fn scoped_after<V: 'static>(
        store: &BrowserStore,
        interest: Interest,
        applied_revision: Option<u64>,
        window: &Window,
        cx: &mut Context<V>,
        on_change: fn(&mut V, StoreChange, &mut Window, &mut Context<V>),
    ) -> Self {
        let (subscription, mut receiver) = scoped_changes_after(store, interest, applied_revision);
        let task = cx.spawn_in(window, async move |view, cx| {
            let mut missed_one = false;
            while let Some(change) = receiver.next().await {
                if !deliver(&view, cx, &mut missed_one, |view, window, cx| {
                    on_change(view, change, window, cx)
                }) {
                    break;
                }
            }
        });
        StoreLink {
            _subscription: subscription,
            _task: task,
        }
    }
}
