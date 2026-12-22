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

#[derive(Default)]
pub struct WaitingPosts {
    next_ticket: u64,
    held: Vec<HeldPost>,
}

struct HeldPost {
    ticket: u64,
    id: String,
    token: Option<u64>,
}

impl WaitingPosts {
    pub const fn new() -> Self {
        Self {
            next_ticket: 0,
            held: Vec::new(),
        }
    }

    fn hold(&mut self, id: &str, token: Option<u64>) -> u64 {
        self.next_ticket = self.next_ticket.wrapping_add(1);
        self.held.push(HeldPost {
            ticket: self.next_ticket,
            id: id.to_owned(),
            token,
        });
        self.next_ticket
    }

    fn release(&mut self, ticket: u64) -> bool {
        let before = self.held.len();
        self.held.retain(|post| post.ticket != ticket);
        self.held.len() != before
    }

    pub fn withdraw(&mut self, ids: &[String]) {
        self.held.retain(|post| !ids.contains(&post.id));
    }

    pub fn cancel(&mut self, id: &str, token: u64) -> bool {
        let before = self.held.len();
        self.held
            .retain(|post| post.id != id || post.token != Some(token));
        self.held.len() != before
    }
}

pub fn post_once_authorized_unless_withdrawn(
    center: impl AuthorizationCenter,
    waiting: &'static parking_lot::Mutex<WaitingPosts>,
    id: &str,
    token: Option<u64>,
    post: Then,
) {
    let ticket = waiting.lock().hold(id, token);
    post_once_authorized(
        center,
        Box::new(move || {
            let mut held = waiting.lock();
            if held.release(ticket) {
                post();
            }
        }),
    );
}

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
    fn a_post_closed_while_macos_asks_is_never_shown() {
        static WAITING: Mutex<WaitingPosts> = Mutex::new(WaitingPosts::new());
        let center = FakeCenter::with_status(AUTHORIZATION_NOT_DETERMINED);
        let steps = center.steps.clone();
        let post = Box::new(move || steps.lock().push("post"));
        post_once_authorized_unless_withdrawn(center.clone(), &WAITING, "web:closed", None, post);
        WAITING.lock().withdraw(&["web:closed".to_owned()]);
        center.answer();
        assert_eq!(center.steps(), ["status", "ask"]);
    }

    #[test]
    fn a_withdraw_waits_until_the_released_post_is_submitted() {
        static WAITING: Mutex<WaitingPosts> = Mutex::new(WaitingPosts::new());
        let center = FakeCenter::with_status(AUTHORIZATION_NOT_DETERMINED);
        let steps = center.steps.clone();
        let post = Box::new(move || {
            let withdraw_blocked = WAITING.try_lock().is_none();
            steps.lock().push(if withdraw_blocked {
                "post"
            } else {
                "post racing withdraw"
            });
        });
        post_once_authorized_unless_withdrawn(center.clone(), &WAITING, "web:racing", None, post);
        center.answer();
        assert_eq!(center.steps(), ["status", "ask", "post"]);
    }

    #[test]
    fn cancelling_one_queued_post_keeps_its_replacement() {
        static WAITING: Mutex<WaitingPosts> = Mutex::new(WaitingPosts::new());
        let centers = [1, 2].map(|_| FakeCenter::with_status(AUTHORIZATION_NOT_DETERMINED));
        for (token, center) in [1, 2].into_iter().zip(&centers) {
            let steps = center.steps.clone();
            let post = Box::new(move || steps.lock().push("post"));
            post_once_authorized_unless_withdrawn(
                center.clone(),
                &WAITING,
                "web:same-tag",
                Some(token),
                post,
            );
        }
        assert!(WAITING.lock().cancel("web:same-tag", 1));
        assert!(!WAITING.lock().cancel("web:same-tag", 1));
        centers.iter().for_each(FakeCenter::answer);
        assert_eq!(centers[0].steps(), ["status", "ask"]);
        assert_eq!(centers[1].steps(), ["status", "ask", "post"]);
        assert!(!WAITING.lock().cancel("web:same-tag", 2));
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
