use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak, mpsc};
use std::time::{Duration, Instant};

use ardia_engine::Services;
use ardia_state::ProfileId;
use ardia_theme::IconTheme;
use base64::Engine as _;
use gpui::RenderImage;
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::coordinator::{AppCoordinator, Bridge};
use crate::favicons;

pub const PAGE_ICON_BATCH: usize = 100;
pub const PAGE_ICON_SIZE: u32 = 32;
pub const MAX_PAGE_ICONS: usize = 4096;
pub const MAX_PAGE_ICON_JOBS: usize = 16;
const WORKER_RETRY_BASE: Duration = Duration::from_secs(1);
const WORKER_RETRY_MAX: Duration = Duration::from_secs(60);

struct PageIconJob {
    coordinator: Weak<AppCoordinator>,
    profile: ProfileId,
    answer: Value,
}

fn prepare_page_icons(
    profile: &ProfileId,
    answer: &Value,
) -> Vec<(String, Option<favicons::IconEntry>)> {
    page_icons_from(answer)
        .into_iter()
        .map(|(page, bytes)| (page_icon_key(profile, &page), favicons::prepare(&bytes)))
        .collect()
}

type PageIconSender = mpsc::SyncSender<crate::counted::Counted<PageIconJob>>;

struct WorkerRetry {
    next_attempt: Option<Instant>,
    backoff: Duration,
}

struct WorkerSlot {
    sender: OnceLock<PageIconSender>,
    retry: Mutex<WorkerRetry>,
}

impl WorkerSlot {
    const fn new() -> Self {
        Self {
            sender: OnceLock::new(),
            retry: Mutex::new(WorkerRetry {
                next_attempt: None,
                backoff: WORKER_RETRY_BASE,
            }),
        }
    }

    fn get_or_start<E: std::fmt::Display>(
        &self,
        now: Instant,
        start: impl FnOnce() -> Result<PageIconSender, E>,
    ) -> Option<&PageIconSender> {
        if let Some(sender) = self.sender.get() {
            return Some(sender);
        }
        let mut retry = self.retry.lock();
        if let Some(sender) = self.sender.get() {
            return Some(sender);
        }
        if retry.next_attempt.is_some_and(|at| now < at) {
            return None;
        }
        match start() {
            Ok(sender) => {
                let _ = self.sender.set(sender);
                retry.next_attempt = None;
                retry.backoff = WORKER_RETRY_BASE;
                self.sender.get()
            }
            Err(problem) => {
                log::warn!("page icon decoder worker didn't start: {problem}");
                retry.next_attempt = Some(now + retry.backoff);
                retry.backoff = retry.backoff.saturating_mul(2).min(WORKER_RETRY_MAX);
                None
            }
        }
    }
}

fn spawn_page_icon_worker() -> std::io::Result<PageIconSender> {
    let (sender, inbox) =
        mpsc::sync_channel::<crate::counted::Counted<PageIconJob>>(MAX_PAGE_ICON_JOBS);
    crate::counted::thread_under("ardia-page-icons", None, move || {
        for job in inbox {
            job.run(|job| {
                if job.coordinator.strong_count() == 0 {
                    return;
                }
                let prepared = prepare_page_icons(&job.profile, &job.answer);
                if prepared.is_empty() {
                    return;
                }
                if let Some(coordinator) = job.coordinator.upgrade() {
                    coordinator.post(move |coordinator| {
                        coordinator.apply_prepared_page_icons(prepared);
                    });
                }
            });
        }
    })?;
    Ok(sender)
}

fn page_icon_worker() -> Option<&'static PageIconSender> {
    static WORKER: WorkerSlot = WorkerSlot::new();
    WORKER.get_or_start(Instant::now(), spawn_page_icon_worker)
}

fn enqueue_page_icon_job(
    worker: Option<&PageIconSender>,
    coordinator: &AppCoordinator,
    profile: &ProfileId,
    asked: &[String],
    answer: Value,
) -> bool {
    let job = crate::counted::Counted::new(PageIconJob {
        coordinator: coordinator.weak(),
        profile: profile.clone(),
        answer,
    });
    let queued = match worker {
        Some(sender) => match sender.try_send(job) {
            Ok(()) => true,
            Err(mpsc::TrySendError::Full(_)) => {
                log::debug!(
                    "page icon decoder queue full, deferring {} pages",
                    asked.len()
                );
                false
            }
            Err(mpsc::TrySendError::Disconnected(_)) => false,
        },
        None => false,
    };
    if !queued {
        coordinator.forget_unanswered_page_icons(profile, asked);
    }
    queued
}

pub(crate) struct PageIcon {
    image: Arc<RenderImage>,
    dark_contrast: Option<Arc<RenderImage>>,
    theme: IconTheme,
}

pub fn page_key(url: &str) -> &str {
    url.split_once('#').map_or(url, |(page, _)| page)
}

pub fn page_icons_from(answer: &Value) -> HashMap<String, Vec<u8>> {
    let Some(pages) = answer.get("pages").and_then(Value::as_object) else {
        return HashMap::new();
    };
    pages
        .iter()
        .filter_map(|(page, found)| {
            let png = found.get("png").and_then(Value::as_str)?;
            if png.len() > favicons::MAX_ICON_BYTES * 4 / 3 + 4 {
                return None;
            }
            let bytes = base64::engine::general_purpose::STANDARD.decode(png).ok()?;
            Some((page.clone(), bytes))
        })
        .collect()
}

pub fn page_icon_key(profile: &ProfileId, url: &str) -> String {
    format!("{profile}|{}", page_key(url))
}

pub fn inked_page_icon_key(key: &str) -> String {
    format!("page|{key}")
}

fn forget_unanswered<S: std::hash::BuildHasher>(
    asked: &mut HashMap<String, Option<PageIcon>, S>,
    profile: &ProfileId,
    pages: &[String],
) -> bool {
    let mut forgot = false;
    for page in pages {
        let key = page_icon_key(profile, page);
        if matches!(asked.get(&key), Some(None)) {
            asked.remove(&key);
            forgot = true;
        }
    }
    forgot
}

impl Bridge {
    pub(crate) fn remember_page_icon(&mut self, key: String, entry: Option<favicons::IconEntry>) {
        let page_icon = entry.as_ref().map(|entry| PageIcon {
            image: Arc::clone(&entry.image),
            dark_contrast: entry.dark_contrast.clone(),
            theme: entry.theme,
        });
        let inked = inked_page_icon_key(&key);
        if let Some(entry) = entry.filter(|entry| entry.template.is_some()) {
            self.icons
                .settle(&inked, Some(entry), std::time::Instant::now());
        } else if self.icons.remove_ready(&inked) {
            ardia_telemetry::counts::count("page_favicon_stale_variants_dropped");
        }
        self.page_icons.insert(key, page_icon);
        self.page_icons_revision = self.page_icons_revision.wrapping_add(1);
    }
}

impl AppCoordinator {
    pub fn page_favicon(&self, profile: &ProfileId, url: &str) -> Option<Arc<RenderImage>> {
        if profile.is_incognito() || url.is_empty() {
            return None;
        }
        let page = page_key(url).to_owned();
        let key = page_icon_key(profile, url);
        {
            let mut bridge = self.bridge.lock();
            if let Some(found) = bridge.page_icons.get(&key) {
                return found.as_ref().map(|icon| Arc::clone(&icon.image));
            }
            if bridge.page_icons.len() >= MAX_PAGE_ICONS {
                bridge.page_icons.clear();
            }
            bridge.page_icons.insert(key, None);
            let first = bridge.page_icon_queue.is_empty();
            bridge
                .page_icon_queue
                .entry(profile.clone())
                .or_default()
                .push(page);
            if !first {
                return None;
            }
        }
        self.post(|coordinator| coordinator.look_up_page_icons());
        None
    }

    pub(crate) fn page_icon_theme(&self, profile: &ProfileId, url: &str) -> Option<IconTheme> {
        if profile.is_incognito() || url.is_empty() {
            return None;
        }
        let key = page_icon_key(profile, url);
        let bridge = self.bridge.lock();
        bridge.page_icons.get(&key)?.as_ref().map(|icon| icon.theme)
    }

    pub fn page_favicon_inker(
        &self,
        profile: &ProfileId,
        url: &str,
    ) -> Option<ardia_ui::primitives::favicon::FaviconInker> {
        let key = page_icon_key(profile, url);
        let bridge = self.bridge.lock();
        let page_icon = bridge.page_icons.get(&key)?.as_ref()?;
        if let Some(image) = &page_icon.dark_contrast {
            return Some(ardia_ui::primitives::favicon::FaviconInker::DarkClassic(
                Arc::clone(image),
            ));
        }
        let inked = inked_page_icon_key(&key);
        bridge.icons.get(&inked)?.template.as_ref()?;
        drop(bridge);
        let me = self.weak();
        Some(ardia_ui::primitives::favicon::FaviconInker::new(
            move |color| me.upgrade()?.bridge.lock().icons.inked(&inked, color),
        ))
    }

    fn forget_unanswered_page_icons(&self, profile: &ProfileId, pages: &[String]) -> bool {
        forget_unanswered(&mut self.bridge.lock().page_icons, profile, pages)
    }

    pub(crate) fn recheck_missing_page_icon(
        &self,
        tab: &ardia_state::TabId,
        waiting_page: Option<&str>,
    ) {
        let snapshot = self.store.snapshot();
        let Some(listed) = snapshot.tab(tab.as_str()) else {
            return;
        };
        if listed.profile_id.is_incognito() {
            return;
        }
        let pages: Vec<String> = std::iter::once(listed.url.as_str())
            .chain(waiting_page)
            .chain(listed.pinned_url.as_deref())
            .filter(|page| !page.is_empty())
            .map(str::to_owned)
            .collect();
        if self.forget_unanswered_page_icons(&listed.profile_id, &pages) {
            self.touch(listed.window_id.clone());
            self.wake();
        }
    }

    pub(crate) fn page_icons_profile_opened(&self) {
        for window in self.store.snapshot().window_order.iter() {
            self.touch(window.clone());
        }
        self.wake();
    }

    fn apply_prepared_page_icons(&self, prepared: Vec<(String, Option<favicons::IconEntry>)>) {
        if prepared.is_empty() {
            return;
        }
        {
            let mut bridge = self.bridge.lock();
            for (key, entry) in prepared {
                bridge.remember_page_icon(key, entry);
            }
        }
        for window in self.store.snapshot().window_order.iter() {
            self.touch(window.clone());
        }
        self.wake();
    }

    fn look_up_page_icons(&self) {
        let queued: Vec<(ProfileId, Vec<String>)> =
            self.bridge.lock().page_icon_queue.drain().collect();
        let Some(engine) = self.engine() else {
            return;
        };
        for (profile, pages) in queued {
            let Some(profile_dir) = self.service_profile_dir(&profile) else {
                self.forget_unanswered_page_icons(&profile, &pages);
                continue;
            };
            for batch in pages.chunks(PAGE_ICON_BATCH) {
                let reply = Services::new(engine.as_ref(), &profile_dir).call(
                    "ac_favicons_get",
                    json!({ "pages": batch, "icons": [], "size": PAGE_ICON_SIZE }),
                );
                let me = self.weak();
                let profile = profile.clone();
                let asked = batch.to_vec();
                self.spawn(async move {
                    let answer = match reply.await {
                        Ok(answer) => answer,
                        Err(problem) => {
                            log::debug!("page icons weren't read: {problem}");
                            if let Some(me) = me.upgrade() {
                                me.forget_unanswered_page_icons(&profile, &asked);
                            }
                            return;
                        }
                    };
                    if answer
                        .get("pages")
                        .and_then(Value::as_object)
                        .is_none_or(serde_json::Map::is_empty)
                    {
                        return;
                    }
                    let Some(me_live) = me.upgrade() else {
                        return;
                    };
                    enqueue_page_icon_job(page_icon_worker(), &me_live, &profile, &asked, answer);
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dark_page_icon_keeps_its_contrast_after_icon_cache_eviction() {
        use ardia_ui::primitives::favicon::{Favicon, FaviconInker, page_favicon_of};

        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_ui::mock::fresh_state(),
            ardia_state::ids::IdGen::with_launch("page-icons"),
        ));
        let coordinator = AppCoordinator::new(
            store,
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::coordinator::CoordinatorConfig::default(),
        );
        let profile = ProfileId::default_profile();
        let page = "https://a.example/";
        let key = page_icon_key(&profile, page);
        let dark = page_icon_fixture([8, 8, 8, 255], [0, 0, 0, 0]);
        let contrast = Arc::clone(dark.dark_contrast.as_ref().unwrap());
        let template = page_icon_fixture([250, 250, 250, 255], [0, 0, 0, 0]);
        {
            let mut bridge = coordinator.bridge.lock();
            bridge.remember_page_icon(key.clone(), Some(dark));
            for n in 0..favicons::MAX_CACHED_ICONS {
                bridge.remember_page_icon(format!("page-{n}"), Some(template.clone()));
            }
            assert_eq!(bridge.icons.len(), favicons::MAX_CACHED_ICONS);
            assert!(bridge.icons.get(&inked_page_icon_key(&key)).is_none());
        }
        assert!(matches!(
            page_favicon_of(coordinator.as_ref(), &profile, page),
            Some(Favicon::Template {
                inker: FaviconInker::DarkClassic(shown),
                ..
            }) if Arc::ptr_eq(&shown, &contrast)
        ));
    }

    #[test]
    fn a_colorful_page_icon_replaces_the_dark_shape_after_cache_rollover() {
        use ardia_ui::primitives::favicon::{Favicon, FaviconInker, page_favicon_of};

        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_ui::mock::fresh_state(),
            ardia_state::ids::IdGen::with_launch("page-icons"),
        ));
        let coordinator = AppCoordinator::new(
            store,
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::coordinator::CoordinatorConfig::default(),
        );
        let profile = ProfileId::default_profile();
        let page = "https://a.example/";
        let key = page_icon_key(&profile, page);
        let dark = page_icon_fixture([8, 8, 8, 255], [0, 0, 0, 0]);
        coordinator
            .bridge
            .lock()
            .remember_page_icon(key.clone(), Some(dark));
        assert!(matches!(
            page_favicon_of(coordinator.as_ref(), &profile, page),
            Some(Favicon::Template {
                inker: FaviconInker::DarkClassic(_),
                ..
            })
        ));
        {
            let mut bridge = coordinator.bridge.lock();
            for n in 1..MAX_PAGE_ICONS {
                bridge.page_icons.insert(format!("page-{n}"), None);
            }
        }
        assert!(
            coordinator
                .page_favicon(&profile, "https://b.example/")
                .is_none()
        );
        assert!(coordinator.page_favicon(&profile, page).is_none());

        let replacement = page_icon_fixture([255, 0, 0, 255], [0, 0, 255, 255]);
        let image = Arc::clone(&replacement.image);
        let inked = inked_page_icon_key(&key);
        coordinator
            .bridge
            .lock()
            .remember_page_icon(key, Some(replacement));
        assert!(matches!(
            page_favicon_of(coordinator.as_ref(), &profile, page),
            Some(Favicon::Image(shown)) if Arc::ptr_eq(&shown, &image)
        ));
        assert!(coordinator.bridge.lock().icons.get(&inked).is_none());
    }

    #[test]
    fn a_stored_colorful_page_icon_moves_the_favicon_revision() {
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_ui::mock::fresh_state(),
            ardia_state::ids::IdGen::with_launch("page-icons"),
        ));
        let coordinator = AppCoordinator::new(
            store,
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::coordinator::CoordinatorConfig::default(),
        );
        let key = page_icon_key(&ProfileId::default_profile(), "https://a.example/");
        let before = coordinator.favicon_revision();
        let remote = coordinator.bridge.lock().icons.revision();
        let colorful = page_icon_fixture([255, 0, 0, 255], [0, 0, 255, 255]);
        coordinator
            .bridge
            .lock()
            .remember_page_icon(key, Some(colorful));
        assert_eq!(coordinator.bridge.lock().icons.revision(), remote);
        assert_ne!(coordinator.favicon_revision(), before);
    }

    fn page_icon_fixture(left: [u8; 4], right: [u8; 4]) -> favicons::IconEntry {
        let image =
            image::RgbaImage::from_fn(8, 8, |x, _| image::Rgba(if x < 4 { left } else { right }));
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        favicons::prepare(png.get_ref()).unwrap()
    }

    #[test]
    fn page_icon_replies_decode_and_skip_garbage() {
        let png = base64::engine::general_purpose::STANDARD.encode([1u8, 2, 3]);
        let answer = json!({ "pages": {
            "https://a.example/": { "png": png, "icon": "https://a.example/i.png" },
            "https://b.example/": { "png": "@@@" },
            "https://c.example/": {}
        }});
        let found = page_icons_from(&answer);
        assert_eq!(found.len(), 1);
        assert_eq!(found["https://a.example/"], vec![1, 2, 3]);
        assert!(page_icons_from(&json!({})).is_empty());
        assert_eq!(page_key("https://a.example/x#top"), "https://a.example/x");
    }

    #[test]
    fn page_icon_keys_drop_the_fragment_and_name_the_profile() {
        let profile = ProfileId::new("p1");
        assert_eq!(
            page_icon_key(&profile, "https://a.example/x#top"),
            "p1|https://a.example/x"
        );
        assert_eq!(
            inked_page_icon_key("p1|https://a.example/x"),
            "page|p1|https://a.example/x"
        );
    }

    #[test]
    fn pages_asked_before_the_profile_opened_are_asked_again() {
        let profile = ProfileId::default_profile();
        let image = page_icon_fixture([0; 4], [255; 4]).image;
        let mut asked = HashMap::new();
        asked.insert(page_icon_key(&profile, "https://a.example/"), None);
        asked.insert(
            page_icon_key(&profile, "https://b.example/"),
            Some(PageIcon {
                image,
                dark_contrast: None,
                theme: IconTheme::Default,
            }),
        );
        forget_unanswered(
            &mut asked,
            &profile,
            &["https://a.example/".into(), "https://b.example/".into()],
        );
        assert!(!asked.contains_key(&page_icon_key(&profile, "https://a.example/")));
        assert!(asked.contains_key(&page_icon_key(&profile, "https://b.example/")));
    }

    #[test]
    fn page_icons_decode_off_the_main_thread_without_holding_bridge_lock() {
        use std::time::{Duration, Instant};

        let _scope = crate::control_scope::ControlScope::isolated();
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_ui::mock::fresh_state(),
            ardia_state::ids::IdGen::with_launch("page-icons-async"),
        ));
        let mock = Arc::new(ardia_engine::MockBrowserEngine::started());
        let png = favicons::tests::png(32, 32, |x, _| {
            if x < 16 {
                [240, 40, 40, 255]
            } else {
                [40, 80, 240, 255]
            }
        });
        let encoded = base64::engine::general_purpose::STANDARD.encode(&png);
        mock.set_service_handler("ac_favicons_get", move |_, _| {
            Ok(json!({
                "pages": {
                    "https://worker.example/": { "png": encoded }
                }
            }))
        });
        let coordinator = AppCoordinator::new(
            store,
            mock,
            crate::coordinator::CoordinatorConfig::default(),
        );
        coordinator.start();
        coordinator.pump();
        let profile = coordinator.store().snapshot().profile_order[0].clone();
        let page = "https://worker.example/";
        assert!(coordinator.page_favicon(&profile, page).is_none());
        coordinator.pump();
        coordinator.poll_parked();

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut loaded = None;
        while Instant::now() < deadline {
            coordinator.pump();
            if let Some(image) = coordinator.page_favicon(&profile, page) {
                loaded = Some(image);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let image = loaded.expect("worker thread must decode and deliver page icon");
        assert_eq!(
            image.as_bytes(0),
            favicons::prepare(&png).unwrap().image.as_bytes(0)
        );
    }

    fn shown_page_icon(
        coordinator: &AppCoordinator,
        profile: &ProfileId,
        page: &str,
        wait: Duration,
    ) -> Option<Arc<RenderImage>> {
        let deadline = Instant::now() + wait;
        loop {
            coordinator.pump();
            coordinator.poll_parked();
            if let Some(image) = coordinator.page_favicon(profile, page) {
                return Some(image);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_page_icon_missing_before_load_shows_once_the_tab_reports_its_favicon() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let _scope = crate::control_scope::ControlScope::isolated();
        let page = "https://late-icon.example/";
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_ui::mock::fresh_state(),
            ardia_state::ids::IdGen::with_launch("page-icons-after-load"),
        ));
        let window = store
            .dispatch(ardia_state::actions::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        let tab = store
            .dispatch(ardia_state::actions::Action::NewTab {
                window,
                tab: ardia_state::actions::NewTab {
                    url: Some(page.to_owned()),
                    ..ardia_state::actions::NewTab::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        let mock = Arc::new(ardia_engine::MockBrowserEngine::started());
        let png = favicons::tests::png(32, 32, |x, _| {
            if x < 16 {
                [240, 40, 40, 255]
            } else {
                [40, 80, 240, 255]
            }
        });
        let stored_icon: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let lookups = Arc::new(AtomicUsize::new(0));
        {
            let stored_icon = Arc::clone(&stored_icon);
            let lookups = Arc::clone(&lookups);
            mock.set_service_handler("ac_favicons_get", move |_, _| {
                lookups.fetch_add(1, Ordering::SeqCst);
                Ok(match stored_icon.lock().as_ref() {
                    Some(png) => json!({ "pages": { page: { "png": png } } }),
                    None => json!({ "pages": {} }),
                })
            });
        }
        let coordinator = AppCoordinator::new(
            store,
            mock,
            crate::coordinator::CoordinatorConfig::default(),
        );
        coordinator.start();
        coordinator.pump();
        let profile = coordinator
            .store()
            .snapshot()
            .tab(tab.as_str())
            .unwrap()
            .profile_id
            .clone();

        assert!(shown_page_icon(&coordinator, &profile, page, Duration::from_millis(50)).is_none());
        assert_eq!(
            lookups.load(Ordering::SeqCst),
            1,
            "the row drawn before the page loaded asks once"
        );

        *stored_icon.lock() = Some(base64::engine::general_purpose::STANDARD.encode(&png));
        coordinator.favicon_for_tab(tab, Some("https://late-icon.example/favicon.svg".into()));

        let image = shown_page_icon(&coordinator, &profile, page, Duration::from_secs(5))
            .expect("the row shows the stored favicon once the loaded tab reports it");
        assert_eq!(
            image.as_bytes(0),
            favicons::prepare(&png).unwrap().image.as_bytes(0)
        );
        assert_eq!(lookups.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn rechecking_a_tab_drops_only_missing_answers_for_its_page_and_pinned_page() {
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_ui::mock::fresh_state(),
            ardia_state::ids::IdGen::with_launch("page-icons-recheck"),
        ));
        let window = store
            .dispatch(ardia_state::actions::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        let current = "https://www.pinned.example/inbox";
        let pinned = "https://pinned.example/";
        let tab = store
            .dispatch(ardia_state::actions::Action::NewTab {
                window,
                tab: ardia_state::actions::NewTab {
                    url: Some(pinned.to_owned()),
                    ..ardia_state::actions::NewTab::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        store
            .dispatch(ardia_state::actions::Action::SetPin {
                tab: tab.clone(),
                pin: Some(ardia_state::model::TabPin::TILE),
            })
            .unwrap();
        store
            .dispatch(ardia_state::actions::Action::UpdatePage {
                tab: tab.clone(),
                update: ardia_state::actions::PageUpdate {
                    url: Some(current.into()),
                    ..ardia_state::actions::PageUpdate::default()
                },
            })
            .unwrap();
        let coordinator = AppCoordinator::new(
            store,
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::coordinator::CoordinatorConfig::default(),
        );
        let listed = coordinator
            .store()
            .snapshot()
            .tab(tab.as_str())
            .cloned()
            .unwrap();
        assert_eq!(listed.url, current);
        assert_eq!(listed.pinned_url.as_deref(), Some(pinned));
        let profile = listed.profile_id.clone();
        let other = "https://other.example/";
        let found = page_icon_fixture([240, 40, 40, 255], [40, 80, 240, 255]);
        {
            let mut bridge = coordinator.bridge.lock();
            bridge
                .page_icons
                .insert(page_icon_key(&profile, pinned), None);
            bridge
                .page_icons
                .insert(page_icon_key(&profile, other), None);
            bridge.remember_page_icon(page_icon_key(&profile, current), Some(found));
        }

        coordinator.recheck_missing_page_icon(&tab, None);

        let bridge = coordinator.bridge.lock();
        assert!(
            !bridge
                .page_icons
                .contains_key(&page_icon_key(&profile, pinned))
        );
        assert!(matches!(
            bridge.page_icons.get(&page_icon_key(&profile, current)),
            Some(Some(_))
        ));
        assert!(matches!(
            bridge.page_icons.get(&page_icon_key(&profile, other)),
            Some(None)
        ));
    }

    #[test]
    fn full_page_icon_queue_drops_overflow_and_clears_unanswered_placeholders() {
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_ui::mock::fresh_state(),
            ardia_state::ids::IdGen::with_launch("page-icons-bounded"),
        ));
        let coordinator = AppCoordinator::new(
            store,
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::coordinator::CoordinatorConfig::default(),
        );
        let profile = ProfileId::default_profile();
        let kept_page = "https://kept.example/".to_owned();
        let queued_page = "https://queued.example/".to_owned();
        let overflow_page = "https://overflow.example/".to_owned();

        let existing = page_icon_fixture([240, 40, 40, 255], [40, 80, 240, 255]);
        let existing_image = Arc::clone(&existing.image);
        {
            let mut bridge = coordinator.bridge.lock();
            bridge.remember_page_icon(page_icon_key(&profile, &kept_page), Some(existing));
        }

        assert!(coordinator.page_favicon(&profile, &queued_page).is_none());
        assert!(coordinator.page_favicon(&profile, &overflow_page).is_none());
        assert!(
            coordinator
                .bridge
                .lock()
                .page_icons
                .contains_key(&page_icon_key(&profile, &overflow_page))
        );

        let (sender, _inbox) = mpsc::sync_channel(1);
        assert!(enqueue_page_icon_job(
            Some(&sender),
            coordinator.as_ref(),
            &profile,
            std::slice::from_ref(&queued_page),
            json!({ "pages": { "https://queued.example/": { "png": "" } } }),
        ));
        assert!(!enqueue_page_icon_job(
            Some(&sender),
            coordinator.as_ref(),
            &profile,
            &[overflow_page.clone(), kept_page.clone()],
            json!({ "pages": { "https://overflow.example/": { "png": "" } } }),
        ));

        {
            let bridge = coordinator.bridge.lock();
            assert!(
                bridge
                    .page_icons
                    .contains_key(&page_icon_key(&profile, &queued_page)),
                "accepted batch must keep its placeholder while awaiting decoding"
            );
            assert!(
                !bridge
                    .page_icons
                    .contains_key(&page_icon_key(&profile, &overflow_page)),
                "rejected overflow batch must clear unanswered placeholders so they can retry"
            );
            let kept = bridge
                .page_icons
                .get(&page_icon_key(&profile, &kept_page))
                .and_then(Option::as_ref)
                .expect("already-decoded icon must not be cleared on overflow");
            assert!(Arc::ptr_eq(&kept.image, &existing_image));
        }

        coordinator.bridge.lock().page_icon_queue.clear();
        assert!(coordinator.page_favicon(&profile, &overflow_page).is_none());
        assert_eq!(
            coordinator
                .bridge
                .lock()
                .page_icon_queue
                .get(&profile)
                .map(Vec::as_slice),
            Some(std::slice::from_ref(&overflow_page)),
            "cleared overflow page must be re-queued on the next lookup"
        );
    }

    #[test]
    fn worker_slot_recovers_after_start_failure_with_backoff() {
        let slot = WorkerSlot::new();
        let base = Instant::now();
        let mut attempts = 0usize;
        let mut kept_inbox = None;

        assert!(
            slot.get_or_start(base, || -> Result<PageIconSender, &'static str> {
                attempts += 1;
                Err("transient resource limit")
            })
            .is_none()
        );
        assert_eq!(attempts, 1);

        assert!(
            slot.get_or_start(
                base + Duration::from_millis(500),
                || -> Result<PageIconSender, &'static str> {
                    attempts += 1;
                    Err("must not retry during backoff")
                }
            )
            .is_none()
        );
        assert_eq!(attempts, 1);

        assert!(
            slot.get_or_start(
                base + WORKER_RETRY_BASE,
                || -> Result<PageIconSender, &'static str> {
                    attempts += 1;
                    Err("second transient failure")
                }
            )
            .is_none()
        );
        assert_eq!(attempts, 2);

        assert!(
            slot.get_or_start(
                base + WORKER_RETRY_BASE + WORKER_RETRY_BASE,
                || -> Result<PageIconSender, &'static str> {
                    attempts += 1;
                    Err("must wait for doubled backoff")
                }
            )
            .is_none()
        );
        assert_eq!(attempts, 2);

        let recovered = slot
            .get_or_start(
                base + WORKER_RETRY_BASE * 3,
                || -> Result<PageIconSender, &'static str> {
                    attempts += 1;
                    let (sender, inbox) = mpsc::sync_channel(1);
                    kept_inbox = Some(inbox);
                    Ok(sender)
                },
            )
            .expect("worker must start once resources recover");
        assert_eq!(attempts, 3);

        let cached = slot
            .get_or_start(
                base + WORKER_RETRY_BASE * 3,
                || -> Result<PageIconSender, &'static str> {
                    attempts += 1;
                    Err("must reuse initialized sender")
                },
            )
            .expect("initialized sender must be retained");
        assert_eq!(attempts, 3);
        assert!(std::ptr::eq(recovered, cached));
        drop(kept_inbox);
    }
}
