use std::sync::Arc;
use std::time::Instant;

use ardia_state::tabs::Tab;
use ardia_state::{ProfileId, TabId};
use ardia_theme::IconTheme;
use ardia_ui::primitives::favicon::{Favicon, PinnedFace, tab_favicon_of};
use futures::channel::oneshot;
use gpui::RenderImage;

use crate::coordinator::AppCoordinator;
use crate::favicons::{self, DiskJob, DiskResult, IconEntry, IconRequest};

impl AppCoordinator {
    pub fn favicon_image(&self, profile: &ProfileId, url: &str) -> Option<Arc<RenderImage>> {
        if !favicons::is_remote(url) {
            return None;
        }
        {
            let bridge = self.bridge.lock();
            if let Some(entry) = bridge.icons.get(url) {
                return Some(Arc::clone(&entry.image));
            }
            if profile.is_incognito() || bridge.icons.status(url, Instant::now()).is_some() {
                return None;
            }
        }
        let (profile, url) = (profile.clone(), url.to_owned());
        self.post(move |coordinator| {
            coordinator.request_icon(&profile, &url);
        });
        None
    }

    pub fn favicon_revision(&self) -> u64 {
        let bridge = self.bridge.lock();
        bridge
            .icons
            .revision()
            .wrapping_add(bridge.page_icons_revision)
    }

    pub fn favicon_inker(&self, url: &str) -> Option<ardia_ui::primitives::favicon::FaviconInker> {
        let bridge = self.bridge.lock();
        let entry = bridge.icons.get(url)?;
        if let Some(image) = &entry.dark_contrast {
            return Some(ardia_ui::primitives::favicon::FaviconInker::DarkClassic(
                Arc::clone(image),
            ));
        }
        entry.template.as_ref()?;
        drop(bridge);
        let me = self.weak();
        let url = url.to_owned();
        Some(ardia_ui::primitives::favicon::FaviconInker::new(
            move |color| me.upgrade()?.bridge.lock().icons.inked(&url, color),
        ))
    }

    pub(crate) fn cached_icon_theme(&self, url: &str) -> Option<IconTheme> {
        self.bridge.lock().icons.get(url).map(|entry| entry.theme)
    }

    pub(crate) fn data_icon_ready(&self, uri: &str, theme: IconTheme) {
        let tabs: Vec<_> = self
            .bridge
            .lock()
            .tab_icons
            .iter()
            .filter(|(_, icon)| icon.url.as_deref() == Some(uri))
            .map(|(tab, _)| tab.clone())
            .collect();
        for tab in tabs {
            self.set_icon_theme(&tab, Some(theme));
        }
    }

    pub(crate) fn data_icon_theme(&self, url: &str) -> IconTheme {
        let key = favicons::DataIconThemes::key(url);
        if let Some(theme) = self.bridge.lock().data_icon_themes.get(key) {
            return theme;
        }
        let Some(theme) = ardia_ui::primitives::favicon::cached_data_theme(url) else {
            return IconTheme::Default;
        };
        self.bridge.lock().data_icon_themes.remember(key, theme);
        theme
    }

    pub(crate) fn custom_icon_theme(&self, tab: &Tab) -> Option<IconTheme> {
        let custom = tab
            .custom_icon
            .as_deref()
            .map(str::trim)
            .filter(|icon| !icon.is_empty())?;
        match ardia_ui::primitives::favicon::favicon_of("", None, Some(custom), "") {
            ardia_ui::primitives::favicon::Favicon::Symbol(_)
            | ardia_ui::primitives::favicon::Favicon::Emoji(_) => Some(IconTheme::Default),
            ardia_ui::primitives::favicon::Favicon::Image(_) => Some(self.data_icon_theme(custom)),
            _ => None,
        }
    }

    pub(crate) fn resting_icon_theme(
        &self,
        tab: &Tab,
        face: Option<&PinnedFace>,
    ) -> Option<IconTheme> {
        if let Some(theme) = self.custom_icon_theme(tab) {
            return Some(theme);
        }
        if face.map_or_else(|| tab.favicon_cleared(), |face| face.icon.is_none()) {
            return None;
        }
        let (favicon, icon, page, live) = match face {
            Some(face) => (
                face.favicon.clone(),
                face.icon.as_deref(),
                face.page.as_str(),
                true,
            ),
            None => (
                tab_favicon_of(tab),
                tab.favicon.as_deref(),
                tab.url.as_str(),
                tab.has_live_favicon(),
            ),
        };
        match favicon {
            Favicon::Symbol(_) | Favicon::Emoji(_) | Favicon::NewTab | Favicon::Template { .. } => {
                None
            }
            Favicon::Image(_) => icon
                .map(str::trim)
                .filter(|url| url.starts_with("data:"))
                .map(|url| self.data_icon_theme(url)),
            Favicon::Remote { url, .. } => {
                let downloaded = || self.cached_icon_theme(url.as_ref());
                if live && let Some(theme) = downloaded() {
                    return Some(theme);
                }
                self.page_icon_theme_at(&tab.profile_id, page, &url)
                    .or_else(downloaded)
                    .or_else(|| self.page_icon_theme(&tab.profile_id, page))
            }
            Favicon::Site(_) | Favicon::Letter(_) | Favicon::Glyph(_) => {
                self.page_icon_theme(&tab.profile_id, page)
            }
        }
    }

    pub(crate) fn request_icon(&self, profile: &ProfileId, url: &str) -> IconRequest {
        if profile.is_incognito() || !favicons::is_remote(url) {
            return IconRequest::FailedRecently;
        }
        let request = self.bridge.lock().icons.begin(url, Instant::now());
        if request != IconRequest::Started {
            return request;
        }
        self.load_stored_icon(profile, url);
        IconRequest::Started
    }

    pub(crate) fn refresh_icon(&self, profile: &ProfileId, url: &str) -> IconRequest {
        if profile.is_incognito() || !favicons::is_remote(url) {
            return IconRequest::FailedRecently;
        }
        let request = self
            .bridge
            .lock()
            .icons
            .begin_refresh(profile, url, Instant::now());
        if request == IconRequest::Started {
            self.fetch_remote_icon(profile, url);
        }
        request
    }

    fn load_stored_icon(&self, profile: &ProfileId, url: &str) {
        let queued = self.icon_disk.as_ref().is_some_and(|disk| {
            disk.send(DiskJob::Load {
                url: url.to_owned(),
                profile: profile.as_str().to_owned(),
            })
        });
        if !queued {
            self.fetch_remote_icon(profile, url);
        }
    }

    fn fetch_remote_icon(&self, profile: &ProfileId, url: &str) {
        let claimed = self
            .bridge
            .lock()
            .icons
            .claim_fetch(profile.as_str().to_owned(), url.to_owned());
        if claimed {
            self.run_icon_fetch(profile, url);
        }
    }

    fn run_icon_fetch(&self, profile: &ProfileId, url: &str) {
        let (Some(engine), Some(engine_profile)) = (self.engine(), self.engine_profile(profile))
        else {
            self.bridge.lock().icons.abandon(url);
            self.next_icon_fetch();
            return;
        };
        let reply = engine.fetch_icon(engine_profile, url, favicons::MAX_ICON_BYTES);
        let me = self.weak();
        let url = url.to_owned();
        self.spawn(async move {
            let bytes = reply.await.ok().flatten();
            if let Some(me) = me.upgrade() {
                me.icon_bytes_arrived(url, bytes);
                me.next_icon_fetch();
            }
        });
    }

    fn next_icon_fetch(&self) {
        let next = self.bridge.lock().icons.release_fetch();
        if let Some(next) = next {
            next.run(|(profile, url)| self.run_icon_fetch(&ProfileId::new(profile), &url));
        }
    }

    fn icon_bytes_arrived(&self, url: String, bytes: Option<Vec<u8>>) {
        ardia_telemetry::counts::count("page_favicon_downloads");
        let Some(bytes) = bytes.filter(|bytes| !bytes.is_empty()) else {
            ardia_telemetry::counts::count("page_favicon_downloads_empty");
            self.icon_settled(&url, None);
            return;
        };
        match self.icon_disk.as_ref() {
            Some(disk) => {
                let may_store = self.bridge.lock().icons.may_store(&url);
                let job = if may_store {
                    DiskJob::Store {
                        url: url.clone(),
                        bytes,
                    }
                } else {
                    DiskJob::Decode {
                        url: url.clone(),
                        bytes,
                    }
                };
                if !disk.send(job) {
                    self.icon_settled(&url, None);
                }
            }
            None => self.icon_settled(&url, favicons::prepare(&bytes)),
        }
    }

    pub(crate) fn clear_stored_icons(&self) -> oneshot::Receiver<bool> {
        self.clear_icon_files(None)
    }

    pub(crate) fn clear_unlisted_icons(&self) -> oneshot::Receiver<bool> {
        self.clear_icon_files(Some(self.store.snapshot()))
    }

    pub(crate) async fn unlisted_icons_cleared(me: std::sync::Weak<Self>) -> bool {
        let Some(cleared) = me.upgrade().map(|me| me.clear_unlisted_icons()) else {
            return false;
        };
        cleared.await.unwrap_or(false)
    }

    fn clear_icon_files(
        &self,
        listed: Option<Arc<ardia_state::BrowserState>>,
    ) -> oneshot::Receiver<bool> {
        self.bridge.lock().icons.keep_waiting_off_disk();
        if let Some(disk) = self.icon_disk.as_ref() {
            return disk.clear(listed);
        }
        let (answer, cleared) = oneshot::channel();
        let _ = answer.send(self.config().favicon_dir.is_none());
        cleared
    }

    pub(crate) fn disk_icon_result(&self, result: DiskResult) {
        match result {
            DiskResult::Hit { url, entry } => self.icon_settled(&url, Some(entry)),
            DiskResult::Miss { url, profile } => {
                self.fetch_remote_icon(&ProfileId::new(profile), &url)
            }
            DiskResult::Stored { url, entry } => self.icon_settled(&url, entry),
        }
    }

    pub(crate) fn apply_settled_icon_theme(&self, tab: &TabId, downloaded: Option<IconTheme>) {
        let theme = downloaded.unwrap_or_else(|| {
            self.store
                .snapshot()
                .tab(tab.as_str())
                .and_then(|listed| self.page_icon_theme(&listed.profile_id, &listed.url))
                .unwrap_or(IconTheme::Default)
        });
        self.set_icon_theme(tab, Some(theme));
    }

    fn icon_settled(&self, url: &str, entry: Option<IconEntry>) {
        let (settled, refresh, tabs) = {
            let mut bridge = self.bridge.lock();
            let refresh = bridge.icons.settle(url, entry, Instant::now());
            let settled = bridge.icons.get(url).map(|entry| entry.theme);
            let tabs: Vec<TabId> = bridge
                .tab_icons
                .iter()
                .filter(|(_, icon)| icon.url.as_deref() == Some(url))
                .map(|(tab, _)| tab.clone())
                .collect();
            (settled, refresh, tabs)
        };
        for tab in &tabs {
            self.recheck_missing_page_icon(tab, None);
            self.apply_settled_icon_theme(tab, settled);
        }
        if let Some(profile) = refresh
            && !tabs.is_empty()
        {
            self.refresh_icon(&profile, url);
        }
        self.refresh_favicon_windows();
    }

    pub(crate) fn refresh_favicon_windows(&self) {
        self.touch(ardia_state::WindowId::new(
            ardia_ui::little_search::WINDOW_ID,
        ));
        for window in self.store.snapshot().window_order.iter() {
            self.touch(window.clone());
        }
        self.wake();
    }
}

#[cfg(test)]
mod shared_host_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::favicons::tests::{data_url, png};
    use ardia_state::actions::{Action, NewTab};
    use ardia_ui::host::UiHost;

    pub(crate) fn coordinator_with_tab(url: &str) -> (Arc<AppCoordinator>, TabId) {
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_ui::mock::fresh_state(),
            ardia_state::ids::IdGen::with_launch("icon-loader"),
        ));
        let window = store
            .dispatch(Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        let tab = store
            .dispatch(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some(url.to_owned()),
                    ..NewTab::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        let coordinator = AppCoordinator::new(
            store,
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::coordinator::CoordinatorConfig::default(),
        );
        (coordinator, tab)
    }

    fn entry(paint: impl Fn(u32) -> [u8; 4]) -> favicons::IconEntry {
        favicons::prepare(&png(32, 32, |x, _| paint(x))).unwrap()
    }

    fn colourful(x: u32) -> [u8; 4] {
        if x < 16 {
            [255, 0, 0, 255]
        } else {
            [0, 0, 255, 255]
        }
    }

    pub(crate) fn set_favicon(app: &AppCoordinator, tab: &TabId, url: &str) {
        app.store
            .dispatch(Action::UpdatePage {
                tab: tab.clone(),
                update: ardia_state::actions::PageUpdate {
                    favicon: Some(Some(url.to_owned())),
                    ..ardia_state::actions::PageUpdate::default()
                },
            })
            .unwrap();
    }

    #[test]
    fn downloaded_icons_repaint_both_browser_and_little_search_once_per_batch() {
        let (app, _) = coordinator_with_tab("https://mail.example/");
        let little = ardia_state::WindowId::new(ardia_ui::little_search::WINDOW_ID);
        let state = app.store.snapshot();
        assert!(!state.window_order.contains(&little));
        for name in ["a", "b"] {
            app.icon_settled(
                &format!("https://{name}.example/icon.png"),
                Some(entry(colourful)),
            );
        }
        let repaint = app.pump().repaint;
        assert_eq!(repaint.len(), state.window_order.len() + 1);
        assert!(repaint.contains(&little));
        assert!(state.window_order.iter().all(|id| repaint.contains(id)));
        assert!(app.pump().repaint.is_empty());
    }

    #[test]
    fn a_resting_tab_takes_the_theme_of_the_icon_it_already_shows() {
        let page = "https://mail.example/";
        let icon = "https://mail.example/favicon.png";
        let (app, tab) = coordinator_with_tab(page);
        assert_eq!(app.icon_theme_for(tab.clone()), None);
        set_favicon(&app, &tab, icon);
        assert_eq!(app.icon_theme_for(tab.clone()), None);
        app.bridge
            .lock()
            .icons
            .settle(icon, Some(entry(colourful)), Instant::now());
        assert!(
            matches!(
                app.icon_theme_for(tab.clone()),
                Some(IconTheme::Blur { .. })
            ),
            "the cached download's theme shows before the page loads"
        );
        let profile = app
            .store
            .snapshot()
            .tab(tab.as_str())
            .unwrap()
            .profile_id
            .clone();
        app.bridge.lock().remember_page_icon(
            crate::page_icons::page_icon_key(&profile, page),
            Some(entry(|_| [20, 20, 20, 255])),
        );
        assert!(
            matches!(app.icon_theme_for(tab), Some(IconTheme::Template { .. })),
            "an unloaded tab draws its page icon, so it takes that icon's theme"
        );
    }

    #[test]
    fn a_top_app_on_a_sign_in_host_keeps_its_pinned_sites_theme() {
        let calendar_icon = "https://calendar.google.com/favicon.ico";
        let sign_in_icon = "https://accounts.google.com/favicon.ico";
        let (app, tab) = coordinator_with_tab("https://calendar.google.com/");
        app.store
            .dispatch(Action::SetPin {
                tab: tab.clone(),
                pin: Some(ardia_state::model::TabPin::TILE),
            })
            .unwrap();
        app.bridge
            .lock()
            .icons
            .settle(calendar_icon, Some(entry(colourful)), Instant::now());
        app.bridge.lock().icons.settle(
            sign_in_icon,
            Some(entry(|_| [20, 20, 20, 255])),
            Instant::now(),
        );
        set_favicon(&app, &tab, calendar_icon);
        assert!(matches!(
            app.icon_theme_for(tab.clone()),
            Some(IconTheme::Blur { .. })
        ));
        app.store
            .dispatch(Action::UpdatePage {
                tab: tab.clone(),
                update: ardia_state::actions::PageUpdate {
                    url: Some("https://accounts.google.com/v3/signin/identifier".into()),
                    ..ardia_state::actions::PageUpdate::default()
                },
            })
            .unwrap();
        set_favicon(&app, &tab, sign_in_icon);
        assert!(
            matches!(app.icon_theme_for(tab), Some(IconTheme::Blur { .. })),
            "the tile draws the pinned site's icon, so its ring keeps that icon's theme"
        );
    }

    #[gpui::test]
    fn inline_theme_completion_only_updates_tabs_still_showing_the_icon(
        cx: &mut gpui::TestAppContext,
    ) {
        let (app, tab) = coordinator_with_tab("https://inline.example/");
        let owner = Arc::clone(&app);
        cx.update(|cx| {
            ardia_ui::primitives::favicon::start_data_uri_decoder(cx, move |uri, theme| {
                owner.data_icon_ready(uri, theme);
            });
        });
        let first = data_url(&png(16, 16, |_, _| [212, 20, 20, 255]));
        app.favicon_for_tab(tab.clone(), Some(first));
        assert_eq!(app.bridge.lock().tab_icon_theme(&tab), None);
        app.favicon_for_tab(tab.clone(), None);
        cx.run_until_parked();
        assert_eq!(app.bridge.lock().tab_icon_theme(&tab), None);
        let second = data_url(&png(32, 32, |x, _| colourful(x)));
        app.favicon_for_tab(tab.clone(), Some(second));
        cx.run_until_parked();
        assert!(matches!(
            app.bridge.lock().tab_icon_theme(&tab),
            Some(IconTheme::Blur { .. })
        ));
    }

    #[test]
    fn a_data_url_icon_is_classified_once() {
        let (app, tab) = coordinator_with_tab("https://inline.example/");
        let icon = data_url(&png(32, 32, |x, _| colourful(x)));
        ardia_ui::primitives::favicon::prime_data_uri(&icon);
        set_favicon(&app, &tab, &icon);
        for _ in 0..3 {
            assert!(matches!(
                app.icon_theme_for(tab.clone()),
                Some(IconTheme::Blur { .. })
            ));
        }
        assert_eq!(app.bridge.lock().data_icon_themes.len(), 1);
        let key = favicons::DataIconThemes::key(&icon);
        app.bridge
            .lock()
            .data_icon_themes
            .remember(key, IconTheme::Default);
        assert_eq!(
            app.icon_theme_for(tab),
            Some(IconTheme::Default),
            "later frames read the remembered theme instead of decoding again"
        );
    }

    #[test]
    fn a_live_tile_replaces_a_cached_page_badge_with_the_downloaded_ico() {
        use ardia_ui::primitives::favicon::{prime_data_uri, resolve_tab_favicon};
        use image::codecs::ico::{IcoEncoder, IcoFrame};

        let page = "https://mail.example/thread";
        let icon = "https://mail.example/favicon.ico";
        let (app, tab) = coordinator_with_tab(page);
        app.store
            .dispatch(Action::SetPin {
                tab: tab.clone(),
                pin: Some(ardia_state::model::TabPin::TILE),
            })
            .unwrap();
        app.store
            .dispatch(Action::UpdatePage {
                tab: tab.clone(),
                update: ardia_state::actions::PageUpdate {
                    engine_tab_id: Some(Some("1".into())),
                    ..ardia_state::actions::PageUpdate::default()
                },
            })
            .unwrap();
        let profile = ProfileId::default_profile();
        let shown = || {
            let state = app.store.snapshot();
            let listed = state.tab(tab.as_str()).unwrap();
            resolve_tab_favicon(
                tab_favicon_of(listed),
                &listed.url,
                listed.live.engine_tab_id.is_some(),
                app.as_ref(),
                &listed.profile_id,
            )
        };
        let badge = png(16, 16, |_, _| [220, 20, 20, 255]);
        let inline = data_url(&badge);
        prime_data_uri(&inline);
        app.favicon_for_tab(tab.clone(), Some(inline));
        assert!(matches!(shown(), Favicon::Image(_)));
        assert!(matches!(
            app.icon_theme_for(tab.clone()),
            Some(IconTheme::Template { .. })
        ));

        let cached = favicons::prepare(&badge).unwrap();
        let stale = Favicon::Image(Arc::clone(&cached.image));
        app.bridge.lock().remember_page_icon(
            crate::page_icons::page_icon_key(&profile, page),
            Some(cached),
        );
        app.bridge.lock().icons.begin(icon, Instant::now());
        app.favicon_for_tab(tab.clone(), Some(icon.into()));
        assert_eq!(shown(), stale);

        let frames = [16, 32, 256].map(|side| {
            let bytes = png(side, side, |x, _| colourful(x * 32 / side));
            IcoFrame::with_encoded(bytes, side, side, image::ExtendedColorType::Rgba8).unwrap()
        });
        let mut ico = Vec::new();
        IcoEncoder::new(&mut ico).encode_images(&frames).unwrap();
        app.icon_bytes_arrived(icon.into(), Some(ico));
        let downloaded = app.favicon_image(&profile, icon).expect("decoded ICO");
        assert_eq!(shown(), Favicon::Image(downloaded));
        assert!(matches!(
            app.icon_theme_for(tab),
            Some(IconTheme::Blur { .. })
        ));
    }

    #[test]
    fn a_new_icon_still_loading_drops_the_old_theme() {
        let (app, tab) = coordinator_with_tab("https://swap.example/");
        let flat = data_url(&png(16, 16, |_, _| [220, 20, 20, 255]));
        ardia_ui::primitives::favicon::prime_data_uri(&flat);
        app.favicon_for_tab(tab.clone(), Some(flat));
        assert!(matches!(
            app.icon_theme_for(tab.clone()),
            Some(IconTheme::Template { .. })
        ));
        app.favicon_for_tab(
            tab.clone(),
            Some("https://swap.example/new-icon.png".into()),
        );
        assert_eq!(
            app.icon_theme_for(tab.clone()),
            None,
            "the old icon's theme is gone while the new icon loads"
        );
        assert_eq!(
            app.store
                .snapshot()
                .tab(tab.as_str())
                .unwrap()
                .live
                .icon_theme,
            None
        );
    }

    #[test]
    fn custom_and_invalid_data_icons_match_the_drawn_icon() {
        let page = "https://custom.example/";
        let (app, tab) = coordinator_with_tab(page);
        let profile = app
            .store
            .snapshot()
            .tab(tab.as_str())
            .unwrap()
            .profile_id
            .clone();
        app.bridge.lock().remember_page_icon(
            crate::page_icons::page_icon_key(&profile, page),
            Some(entry(colourful)),
        );
        set_favicon(&app, &tab, "data:image/png;base64,not-valid-base64!!!");
        assert!(
            matches!(
                app.icon_theme_for(tab.clone()),
                Some(IconTheme::Blur { .. })
            ),
            "a broken data favicon falls back to the page icon and takes its theme"
        );
        app.store
            .dispatch(Action::SetTabIcon {
                tab: tab.clone(),
                icon: Some("🚀".into()),
            })
            .unwrap();
        assert_eq!(
            app.icon_theme_for(tab.clone()),
            Some(IconTheme::Default),
            "a custom emoji icon does not borrow the page icon's ring"
        );
        let custom_flat = data_url(&png(16, 16, |_, _| [220, 20, 20, 255]));
        ardia_ui::primitives::favicon::prime_data_uri(&custom_flat);
        app.store
            .dispatch(Action::SetTabIcon {
                tab: tab.clone(),
                icon: Some(custom_flat),
            })
            .unwrap();
        assert!(
            matches!(app.icon_theme_for(tab), Some(IconTheme::Template { .. })),
            "a custom data icon takes its own theme"
        );
    }

    pub(crate) struct StoredIcons {
        pub(crate) app: Arc<AppCoordinator>,
        pub(crate) engine: Arc<ardia_engine::MockBrowserEngine>,
        dir: tempfile::TempDir,
        pub(crate) profile: ProfileId,
    }

    impl StoredIcons {
        pub(crate) fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let engine = Arc::new(ardia_engine::MockBrowserEngine::started());
            let app = AppCoordinator::new(
                Arc::new(crate::test_fixtures::fresh_store(
                    ardia_state::ids::IdGen::with_launch("stored-icons"),
                )),
                engine.clone(),
                crate::coordinator::CoordinatorConfig {
                    scratch: true,
                    favicon_dir: Some(dir.path().join("Favicons")),
                    ..Default::default()
                },
            );
            app.set_waker(|| {});
            app.start();
            let profile = app.store.snapshot().profile_order[0].clone();
            let world = Self {
                app,
                engine,
                dir,
                profile,
            };
            world.wait_for("the profile loads", || {
                world.app.engine_profile(&world.profile)
            });
            world
        }

        pub(crate) fn wait_for<T>(&self, what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
            let deadline = Instant::now() + std::time::Duration::from_secs(10);
            loop {
                self.app.pump();
                self.app.poll_parked();
                if let Some(found) = ready() {
                    return found;
                }
                assert!(Instant::now() < deadline, "{what}");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }

        pub(crate) fn begin(&self, url: &str) {
            let begun = self.app.bridge.lock().icons.begin(url, Instant::now());
            assert_eq!(begun, IconRequest::Started);
        }

        pub(crate) fn arrive(&self, url: &str) {
            let bytes = png(8, 8, |x, _| colourful(x * 4));
            self.app.icon_bytes_arrived(url.to_owned(), Some(bytes));
            self.wait_for("the icon shows", || {
                self.app.favicon_image(&self.profile, url)
            });
        }

        pub(crate) fn folder(&self) -> std::path::PathBuf {
            self.dir.path().join("Favicons")
        }

        pub(crate) fn stored(&self, url: &str) -> bool {
            self.folder().join(favicons::disk_name(url)).exists()
        }

        fn clear(&self, history: bool) -> bool {
            let request = ardia_ui::ClearBrowsingData {
                history,
                site_data: !history,
                since: Some(1),
                started_at: 2,
            };
            let mut answer = self
                .app
                .clear_browsing_data_for(self.profile.clone(), request);
            self.wait_for("the clear answers", || answer.try_recv().unwrap())
        }
    }

    #[test]
    fn clearing_history_or_site_data_empties_the_stored_icons() {
        let world = StoredIcons::new();
        for history in [true, false] {
            let url = format!("https://seen.example/{history}.png");
            world.begin(&url);
            world.arrive(&url);
            assert!(world.stored(&url));
            assert!(world.clear(history));
            assert!(!world.stored(&url), "history: {history}");
            assert!(world.app.favicon_image(&world.profile, &url).is_some());
        }
    }

    #[test]
    fn an_icon_still_loading_when_data_is_cleared_shows_but_is_never_stored() {
        let world = StoredIcons::new();
        let (url, later) = ("https://slow.example/i.png", "https://later.example/i.png");
        world.begin(url);
        assert!(world.clear(true));
        world.arrive(url);
        assert!(!world.stored(url), "the late icon isn't written back");
        world.begin(later);
        world.arrive(later);
        assert!(world.stored(later), "icons asked for afterwards are stored");
    }

    #[test]
    fn a_refresh_waiting_behind_a_cleared_fetch_is_not_stored_either() {
        let mut icons = favicons::IconCache::default();
        let (profile, url) = (ProfileId::default_profile(), "https://live.example/i.png");
        let now = Instant::now();
        icons.begin(url, now);
        icons.begin_refresh(&profile, url, now);
        icons.keep_waiting_off_disk();
        assert!(icons.settle(url, Some(entry(colourful)), now).is_some());
        icons.begin_refresh(&profile, url, now);
        assert!(!icons.may_store(url));
        assert!(icons.settle(url, Some(entry(colourful)), now).is_none());
        assert!(icons.may_store(url));
    }

    #[test]
    fn a_clear_that_cannot_empty_the_stored_icons_says_so() {
        let world = StoredIcons::new();
        let folder = world.dir.path().join("Favicons");
        std::fs::write(&folder, b"not a folder").unwrap();
        assert!(!world.clear(true));
        std::fs::remove_file(&folder).unwrap();
        assert!(world.clear(true), "trying again works");
    }

    #[cfg(unix)]
    #[test]
    fn a_stored_icon_that_cannot_be_deleted_fails_the_clear() {
        use std::os::unix::fs::PermissionsExt;
        let world = StoredIcons::new();
        let url = "https://stuck.example/i.png";
        world.begin(url);
        world.arrive(url);
        let folder = world.dir.path().join("Favicons");
        let mode = |bits| {
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(bits)).unwrap();
        };
        mode(0o500);
        let cleared = world.clear(false);
        mode(0o700);
        assert!(!cleared && world.stored(url));
        assert!(world.clear(false) && !world.stored(url));
    }
}
