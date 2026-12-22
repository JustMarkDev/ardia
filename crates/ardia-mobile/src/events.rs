use std::sync::Arc;

use ardia_mobile_store::downloads::DownloadsChange;
use ardia_mobile_store::history::HistoryChange;
use ardia_mobile_store::{SettingKey, StoreEvent};
use ardia_mobile_sync::ChainStatus;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;

use crate::cancel::CancelToken;
use crate::core::TabsChange;
use crate::error::{CoreError, StorageCode};
use crate::sync::SyncAttention;

const EVENT_BACKLOG: usize = 128;

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
#[expect(
    clippy::large_enum_variant,
    reason = "UniFFI cannot box a record, and a one-tab change spares clients a full snapshot read"
)]
pub enum CoreEvent {
    TabsChanged {
        revision: u64,
        change: Option<TabsChange>,
    },
    HistoryChanged {
        change: HistoryChange,
    },
    IconsUnlisted,
    BookmarksChanged,
    DownloadsChanged {
        change: DownloadsChange,
    },
    SpacesChanged,
    SettingsChanged {
        keys: Vec<SettingKey>,
    },
    OutboxIngested {
        count: u32,
    },
    OutboxWaiting {
        count: u32,
    },
    OutboxDropped {
        refused: u32,
        expired: u32,
    },
    StorageProblem {
        code: StorageCode,
    },
    SyncStatusChanged {
        status: ChainStatus,
        chain_seen: bool,
        pending: u64,
    },
    SyncViewChanged,
    SyncNeedsAttention {
        reason: SyncAttention,
    },
    Resync,
}

impl CoreEvent {
    pub(crate) fn announced(event: StoreEvent) -> impl Iterator<Item = Self> {
        let unlists_icons = matches!(
            &event,
            StoreEvent::HistoryChanged { change }
                if !matches!(change, HistoryChange::Added { .. } | HistoryChange::Amended { .. })
        );
        let icons = unlists_icons.then_some(Self::IconsUnlisted);
        std::iter::once(Self::from_store(event)).chain(icons)
    }

    pub(crate) fn from_store(event: StoreEvent) -> Self {
        match event {
            StoreEvent::TabsChanged { revision, change } => Self::TabsChanged {
                revision,
                change: change.map(|outcome| TabsChange::from(*outcome)),
            },
            StoreEvent::HistoryChanged { change } => Self::HistoryChanged { change },
            StoreEvent::BookmarksChanged => Self::BookmarksChanged,
            StoreEvent::DownloadsChanged { change } => Self::DownloadsChanged { change },
            StoreEvent::SettingsChanged { keys } => Self::SettingsChanged { keys },
            StoreEvent::Problem { error } if error.can_never_succeed() => Self::StorageProblem {
                code: StorageCode::ChangeDropped,
            },
            StoreEvent::Problem { error } => Self::StorageProblem {
                code: CoreError::from(error)
                    .storage_code()
                    .unwrap_or(StorageCode::Io),
            },
        }
    }
}

pub(crate) struct EventHub {
    sender: broadcast::Sender<CoreEvent>,
    closed: Arc<CancelToken>,
}

impl EventHub {
    pub(crate) fn new() -> Self {
        let (sender, _) = broadcast::channel(EVENT_BACKLOG);
        Self {
            sender,
            closed: Arc::new(CancelToken::default()),
        }
    }

    pub(crate) fn send(&self, event: CoreEvent) {
        if !self.closed.is_cancelled() {
            let _ = self.sender.send(event);
        }
    }

    pub(crate) fn subscribe(&self) -> EventStream {
        EventStream {
            receiver: tokio::sync::Mutex::new(self.sender.subscribe()),
            own: CancelToken::default(),
            core: Arc::clone(&self.closed),
        }
    }

    pub(crate) fn close(&self) {
        self.closed.cancel();
    }
}

#[derive(uniffi::Object)]
pub struct EventStream {
    receiver: tokio::sync::Mutex<broadcast::Receiver<CoreEvent>>,
    own: CancelToken,
    core: Arc<CancelToken>,
}

#[uniffi::export]
impl EventStream {
    pub async fn next(&self) -> Option<CoreEvent> {
        if self.is_closed() {
            return None;
        }
        let mut receiver = tokio::select! {
            biased;
            () = self.own.cancelled() => return None,
            () = self.core.cancelled() => return None,
            receiver = self.receiver.lock() => receiver,
        };
        tokio::select! {
            biased;
            () = self.own.cancelled() => None,
            () = self.core.cancelled() => None,
            next = receiver.recv() => match next {
                Ok(event) => Some(event),
                Err(RecvError::Lagged(_)) => {
                    receiver.resubscribe_in_place();
                    Some(CoreEvent::Resync)
                }
                Err(RecvError::Closed) => None,
            },
        }
    }

    pub fn close(&self) {
        self.own.cancel();
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.own.is_cancelled() || self.core.is_cancelled()
    }
}

trait ResubscribeInPlace {
    fn resubscribe_in_place(&mut self);
}

impl<T: Clone> ResubscribeInPlace for broadcast::Receiver<T> {
    fn resubscribe_in_place(&mut self) {
        *self = self.resubscribe();
    }
}
