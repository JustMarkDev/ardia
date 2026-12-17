use std::sync::Arc;

use super::{Notifier, Responder, RichNotification, Silent};

pub fn system(background: bool, responder: Option<Responder>) -> Arc<dyn Notifier> {
    if background {
        return Arc::new(Silent);
    }
    #[cfg(target_os = "linux")]
    let notifier = super::freedesktop::DesktopNotifications::answering(responder, None);
    #[cfg(windows)]
    let notifier = super::toast::DesktopNotifications::answering(responder);
    Arc::new(notifier)
}

pub const MAX_TITLE_BYTES: usize = 1024;

pub const MAX_BODY_BYTES: usize = 4096;

pub(super) const MAX_PENDING: usize = 16;

pub(super) fn has_pending_capacity(count: usize) -> bool {
    count < MAX_PENDING
}

pub fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

pub fn shown_body(note: &RichNotification) -> String {
    let body = match note.subtitle.as_deref().filter(|s| !s.is_empty()) {
        Some(subtitle) if note.body.is_empty() => subtitle.to_owned(),
        Some(subtitle) => format!("{subtitle}\n{}", note.body),
        None => note.body.clone(),
    };
    cut(&body, MAX_BODY_BYTES)
}

#[derive(Default)]
pub(super) struct PostCancellation(std::sync::atomic::AtomicU8);

impl PostCancellation {
    const WAITING: u8 = 0;
    const CANCELLED: u8 = 1;
    const COMMITTED: u8 = 3;

    fn advance(&self, state: u8) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        self.0
            .compare_exchange(Self::WAITING, state, Relaxed, Relaxed)
            .is_ok()
    }

    pub(super) fn cancel(&self) -> bool {
        self.advance(Self::CANCELLED)
    }

    pub(super) fn commit(&self) -> bool {
        self.advance(Self::COMMITTED)
    }

    pub(super) fn explicitly_cancelled(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed) == Self::CANCELLED
    }
}

#[cfg(target_os = "linux")]
impl PostCancellation {
    const REMOVED: u8 = 2;

    pub(super) fn remove(&self) {
        self.advance(Self::REMOVED);
    }

    pub(super) fn cancelled(&self) -> bool {
        matches!(
            self.0.load(std::sync::atomic::Ordering::Relaxed),
            Self::CANCELLED | Self::REMOVED
        )
    }
}
