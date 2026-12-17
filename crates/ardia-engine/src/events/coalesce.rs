use super::EngineEvent;
use crate::types::{EngineTabId, ViewToken};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum CoalesceKey {
    Progress(EngineTabId),
    Status(EngineTabId),
    Title(EngineTabId),
    Favicon(EngineTabId),
    NavigationState(EngineTabId, bool, bool),
    Zoom(EngineTabId),
    PreferredSize(EngineTabId),
    ResizeAck(EngineTabId),
    MediaAccess(EngineTabId),
    Audio(EngineTabId),
    Find(EngineTabId),
    Blocked(EngineTabId),
    Overscroll(ViewToken),
    TabStrip(i64),
}

impl EngineEvent {
    pub(super) fn coalesce_key(&self) -> Option<CoalesceKey> {
        use EngineEvent::*;
        Some(match self {
            ProgressChanged { tab, .. } => CoalesceKey::Progress(*tab),
            StatusText { tab, .. } => CoalesceKey::Status(*tab),
            TitleChanged { tab, .. } => CoalesceKey::Title(*tab),
            FaviconChanged { tab, .. } => CoalesceKey::Favicon(*tab),
            NavigationStateChanged {
                tab,
                can_go_back,
                can_go_forward,
            } => CoalesceKey::NavigationState(*tab, *can_go_back, *can_go_forward),
            ZoomChanged { tab, .. } => CoalesceKey::Zoom(*tab),
            PreferredSizeChanged { tab, .. } => CoalesceKey::PreferredSize(*tab),
            ResizeAcked { tab, .. } => CoalesceKey::ResizeAck(*tab),
            MediaAccessChanged { tab, .. } => CoalesceKey::MediaAccess(*tab),
            AudioChanged { tab, .. } => CoalesceKey::Audio(*tab),
            FindMatches { tab, .. } => CoalesceKey::Find(*tab),
            RequestsBlocked { tab, .. } => CoalesceKey::Blocked(*tab),
            PageOverscroll { view, .. } => CoalesceKey::Overscroll(*view),
            Service(s) if s.is_tab_strip() => CoalesceKey::TabStrip(s.payload["window"].as_i64()?),
            _ => return None,
        })
    }
}
