pub const DISMISSIBLE_CATEGORY: &str = "ardia.dismissible";
pub const ENGINE_NOTIFICATION_KEY: &str = "notificationId";
pub const ENGINE_RESPONSE_ID: &str = "engine:";
pub const DEFAULT_ACTION: &str = "com.apple.UNNotificationDefaultActionIdentifier";
pub const DISMISS_ACTION: &str = "com.apple.UNNotificationDismissActionIdentifier";
pub const PRESENT_BANNER_LIST_SOUND: usize = (1 << 4) | (1 << 3) | (1 << 1);
pub const CUSTOM_DISMISS_ACTION: usize = 1;
pub const MAX_ICON_BYTES: usize = 786_432;

pub fn action_name(identifier: &str) -> Option<&'static str> {
    match identifier {
        DEFAULT_ACTION => Some("click"),
        DISMISS_ACTION => Some("close"),
        _ => None,
    }
}

pub fn icon_extension(content_type: &str, url: &str) -> &'static str {
    let kind = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let subtype = kind
        .strip_prefix("image/")
        .map(str::to_owned)
        .unwrap_or_else(|| {
            url.rsplit('.')
                .next()
                .unwrap_or_default()
                .split(['?', '#'])
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
        });
    match subtype.as_str() {
        "jpeg" | "jpg" => "jpg",
        "gif" => "gif",
        "heic" => "heic",
        "tiff" => "tiff",
        "webp" => "webp",
        _ => "png",
    }
}

pub const AUTHORIZATION_NOT_DETERMINED: isize = 0;

pub type StatusAnswer = Box<dyn FnOnce(isize) + Send>;
pub type Then = Box<dyn FnOnce() + Send>;

pub trait AuthorizationCenter: Clone + Send + 'static {
    fn authorization_status(&self, answer: StatusAnswer);
    fn request_authorization(&self, answered: Then);
}

pub fn post_once_authorized(center: impl AuthorizationCenter, post: Then) {
    let asker = center.clone();
    center.authorization_status(Box::new(move |status| {
        if status == AUTHORIZATION_NOT_DETERMINED {
            asker.request_authorization(post);
        } else {
            post();
        }
    }));
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{activate_on_click, install_hub, post_rich, post_rich_reporting};

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use parking_lot::Mutex;

    use super::*;

    #[derive(Clone)]
    struct FakeCenter {
        status: isize,
        steps: Arc<Mutex<Vec<&'static str>>>,
        unanswered: Arc<Mutex<Option<Then>>>,
    }

    impl FakeCenter {
        fn with_status(status: isize) -> Self {
            Self {
                status,
                steps: Arc::default(),
                unanswered: Arc::default(),
            }
        }

        fn post(&self) {
            let steps = self.steps.clone();
            post_once_authorized(self.clone(), Box::new(move || steps.lock().push("post")));
        }

        fn answer(&self) {
            let answered = self.unanswered.lock().take().expect("an open question");
            answered();
        }

        fn steps(&self) -> Vec<&'static str> {
            self.steps.lock().clone()
        }
    }

    impl AuthorizationCenter for FakeCenter {
        fn authorization_status(&self, answer: StatusAnswer) {
            self.steps.lock().push("status");
            answer(self.status);
        }

        fn request_authorization(&self, answered: Then) {
            self.steps.lock().push("ask");
            *self.unanswered.lock() = Some(answered);
        }
    }

    #[test]
    fn an_undecided_app_posts_only_after_macos_answers() {
        let center = FakeCenter::with_status(AUTHORIZATION_NOT_DETERMINED);
        center.post();
        assert_eq!(center.steps(), ["status", "ask"]);
        center.answer();
        assert_eq!(center.steps(), ["status", "ask", "post"]);
    }

    #[test]
    fn a_decided_app_posts_without_asking_again() {
        for status in [1, 2, 3] {
            let center = FakeCenter::with_status(status);
            center.post();
            assert_eq!(center.steps(), ["status", "post"], "status {status}");
            assert!(center.unanswered.lock().is_none());
        }
    }

    #[test]
    fn responses_map_to_the_old_actions() {
        assert_eq!(action_name(DEFAULT_ACTION), Some("click"));
        assert_eq!(action_name(DISMISS_ACTION), Some("close"));
        assert_eq!(action_name("other"), None);
        assert_eq!(icon_extension("image/jpeg", "x"), "jpg");
        assert_eq!(icon_extension("", "https://a.com/i.webp?x=1"), "webp");
        assert_eq!(
            icon_extension("application/octet-stream", "https://a.com/i"),
            "png"
        );
    }
}
