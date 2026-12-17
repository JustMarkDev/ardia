pub use ardia_webkit::notification::*;

#[cfg(any(target_os = "linux", windows))]
mod desktop;
#[cfg(any(target_os = "linux", windows))]
pub use desktop::*;

#[cfg(target_os = "linux")]
#[path = "notifications_freedesktop.rs"]
pub mod freedesktop;

#[cfg(windows)]
#[path = "notifications_toast.rs"]
pub mod toast;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{install_responder, system};

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub fn system(_background: bool, _responder: Option<Responder>) -> std::sync::Arc<dyn Notifier> {
    std::sync::Arc::new(Silent)
}

pub type PostFailure = PostDone;

pub trait Notifier: Send + Sync {
    fn post_rich_with_failure(
        &self,
        note: &RichNotification,
        done: PostDone,
        _failure: PostFailure,
    ) {
        self.post_rich_reporting(note, done);
    }

    fn post(&self, id: &str, title: &str, body: &str);
    fn remove(&self, ids: &[String]);

    fn cancel_queued_post(&self, _id: &str, _token: u64) -> bool {
        false
    }
    fn app_active(&self) -> bool;

    fn allows_posts(&self, answer: Box<dyn FnOnce(bool) + Send>) {
        crate::system_permissions::notifications_allowed(answer);
    }

    fn post_rich(&self, note: &RichNotification) {
        self.post(&note.id, &note.title, &note.body);
    }

    fn post_rich_reporting(&self, note: &RichNotification, done: PostDone) {
        self.post_rich(note);
        done(PostReport::default());
    }
}

#[derive(Default)]
pub struct Silent;

impl Notifier for Silent {
    fn post(&self, _id: &str, _title: &str, _body: &str) {}
    fn remove(&self, _ids: &[String]) {}
    fn app_active(&self) -> bool {
        true
    }
}

#[cfg(test)]
pub mod mock {
    use parking_lot::Mutex;

    use super::Notifier;

    #[derive(Default)]
    pub struct MockNotifier {
        pub active: Mutex<bool>,
        pub posted: Mutex<Vec<(String, String, String)>>,
        pub removed: Mutex<Vec<String>>,
    }

    impl Notifier for MockNotifier {
        fn post(&self, id: &str, title: &str, body: &str) {
            self.posted
                .lock()
                .push((id.into(), title.into(), body.into()));
        }

        fn remove(&self, ids: &[String]) {
            self.removed.lock().extend(ids.iter().cloned());
        }

        fn app_active(&self) -> bool {
            *self.active.lock()
        }
    }
}
