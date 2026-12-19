use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::ProfileId;
use gpui::{Image, ImageFormat};

use crate::coordinator::AppCoordinator;
use crate::favicons;

pub const MAX_ARTWORK_BYTES: usize = 2 * 1024 * 1024;
pub const ARTWORK_SIDE: u32 = 256;
pub const MAX_CACHED_ARTWORK: usize = 32;
pub const MAX_ARTWORK_FETCHES: usize = 4;
pub const MAX_FAILED_ARTWORK: usize = 256;
pub const RETRY_ARTWORK_AFTER: Duration = Duration::from_secs(120);

pub type ArtworkKey = (ProfileId, String);

#[derive(Default)]
pub struct ArtworkCache {
    ready: HashMap<ArtworkKey, Arc<Image>>,
    order: VecDeque<ArtworkKey>,
    loading: HashSet<ArtworkKey>,
    resting: HashMap<ArtworkKey, Instant>,
}

impl ArtworkCache {
    pub fn get(&mut self, key: &ArtworkKey) -> Option<Arc<Image>> {
        let image = self.ready.get(key).cloned()?;
        if self.order.back() != Some(key)
            && let Some(at) = self.order.iter().position(|kept| kept == key)
            && let Some(used) = self.order.remove(at)
        {
            self.order.push_back(used);
        }
        Some(image)
    }

    pub fn begin(&mut self, key: &ArtworkKey, now: Instant) -> bool {
        if self.ready.contains_key(key) || self.loading.contains(key) {
            return false;
        }
        if self
            .resting
            .get(key)
            .is_some_and(|at| now.saturating_duration_since(*at) < RETRY_ARTWORK_AFTER)
        {
            return false;
        }
        if self.loading.len() >= MAX_ARTWORK_FETCHES {
            return false;
        }
        self.resting.remove(key);
        self.loading.insert(key.clone())
    }

    pub fn abandon(&mut self, key: &ArtworkKey) {
        self.loading.remove(key);
    }

    pub fn settle(&mut self, key: ArtworkKey, image: Option<Arc<Image>>, now: Instant) {
        self.loading.remove(&key);
        match image {
            Some(image) => {
                if self.ready.insert(key.clone(), image).is_none() {
                    self.order.push_back(key);
                }
                while self.order.len() > MAX_CACHED_ARTWORK {
                    if let Some(oldest) = self.order.pop_front() {
                        self.ready.remove(&oldest);
                        self.rest(oldest, now);
                    }
                }
            }
            None => self.rest(key, now),
        }
    }

    fn rest(&mut self, key: ArtworkKey, now: Instant) {
        if self.resting.len() >= MAX_FAILED_ARTWORK {
            self.resting
                .retain(|_, at| now.saturating_duration_since(*at) < RETRY_ARTWORK_AFTER);
        }
        if self.resting.len() >= MAX_FAILED_ARTWORK
            && let Some(oldest) = self
                .resting
                .iter()
                .min_by_key(|(_, at)| **at)
                .map(|(key, _)| key.clone())
        {
            self.resting.remove(&oldest);
        }
        self.resting.insert(key, now);
    }

    pub fn len(&self) -> usize {
        self.ready.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ready.is_empty()
    }
}

fn is_artwork_format(bytes: &[u8]) -> bool {
    match favicons::sniff(bytes) {
        Some(ImageFormat::Svg) => false,
        Some(_) => true,
        None => favicons::is_avif(bytes),
    }
}

pub fn decode_artwork(bytes: &[u8]) -> Option<Arc<Image>> {
    if bytes.is_empty() || bytes.len() > MAX_ARTWORK_BYTES || !is_artwork_format(bytes) {
        return None;
    }
    let raster = ardia_ui::primitives::web_image::thumbnail(bytes, ARTWORK_SIDE)?;
    if raster.width() == 0 || raster.height() == 0 {
        return None;
    }
    let mut png = Cursor::new(Vec::new());
    raster.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(Arc::new(Image::from_bytes(
        ImageFormat::Png,
        png.into_inner(),
    )))
}

impl AppCoordinator {
    pub fn media_artwork(&self, profile: &ProfileId, url: &str) -> Option<Arc<Image>> {
        if !favicons::is_remote(url) {
            return None;
        }
        let key = (profile.clone(), url.to_owned());
        {
            let mut bridge = self.bridge.lock();
            if let Some(image) = bridge.artwork.get(&key) {
                return Some(image);
            }
            if !bridge.artwork.begin(&key, Instant::now()) {
                return None;
            }
        }
        self.post(move |coordinator| coordinator.fetch_artwork(key));
        None
    }

    fn fetch_artwork(&self, key: ArtworkKey) {
        let (Some(engine), Some(engine_profile)) = (self.engine(), self.engine_profile(&key.0))
        else {
            self.bridge.lock().artwork.abandon(&key);
            return;
        };
        let reply = engine.fetch_icon(engine_profile, &key.1, MAX_ARTWORK_BYTES);
        let me = self.weak();
        self.spawn(async move {
            let bytes = reply.await.ok().flatten().filter(|bytes| !bytes.is_empty());
            let Some(me) = me.upgrade() else {
                return;
            };
            match bytes {
                Some(bytes) => me.decode_artwork_off_main(key, bytes),
                None => me.artwork_settled(key, None),
            }
        });
    }

    fn decode_artwork_off_main(&self, key: ArtworkKey, bytes: Vec<u8>) {
        let me = self.weak();
        let worker_key = key.clone();
        let started = crate::counted::thread_under(
            "ardia-media-artwork",
            crate::counted::token(),
            move || {
                let image = decode_artwork(&bytes);
                if let Some(me) = me.upgrade() {
                    me.post(move |coordinator| coordinator.artwork_settled(worker_key, image));
                }
            },
        );
        if started.is_err() {
            self.artwork_settled(key, None);
        }
    }

    fn artwork_settled(&self, key: ArtworkKey, image: Option<Arc<Image>>) {
        ardia_telemetry::counts::count(if image.is_some() {
            "media_artwork_loads"
        } else {
            "media_artwork_failures"
        });
        self.bridge
            .lock()
            .artwork
            .settle(key, image, Instant::now());
        self.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
        for window in self.store.snapshot().window_order.iter() {
            self.touch(window.clone());
        }
        self.wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(url: &str) -> ArtworkKey {
        (ProfileId::new("p"), url.to_owned())
    }

    fn encoded(width: u32, height: u32, format: image::ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            width,
            height,
            image::Rgba([200, 30, 30, 255]),
        ))
        .write_to(&mut out, format)
        .expect("encode");
        out.into_inner()
    }

    fn side_of(image: &Image) -> (u32, u32) {
        let decoded = image::load_from_memory(&image.bytes).expect("a png");
        (decoded.width(), decoded.height())
    }

    #[test]
    fn artwork_keeps_far_more_detail_than_a_favicon() {
        let image = decode_artwork(&encoded(1280, 720, image::ImageFormat::Png)).expect("art");
        let (width, height) = side_of(&image);
        assert_eq!(width, ARTWORK_SIDE);
        assert!(height >= 140, "a 16:9 thumbnail keeps its shape: {height}");
        let small = decode_artwork(&encoded(96, 96, image::ImageFormat::Png)).expect("art");
        assert_eq!(side_of(&small), (96, 96), "small art is never upscaled");
    }

    #[test]
    fn hostile_artwork_bytes_are_refused() {
        assert!(decode_artwork(&[]).is_none());
        assert!(decode_artwork(b"not an image at all").is_none());
        assert!(decode_artwork(&vec![0u8; MAX_ARTWORK_BYTES + 1]).is_none());
        assert!(decode_artwork(b"<svg xmlns='http://www.w3.org/2000/svg'><rect/></svg>").is_none());
        let tiff = [b"II*\0".as_slice(), &[8, 0, 0, 0], &[0u8; 64]].concat();
        assert!(decode_artwork(&tiff).is_none());
        assert!(decode_artwork(b"%PDF-1.7 not an artwork").is_none());
        let mut truncated = encoded(64, 64, image::ImageFormat::Png);
        truncated.truncate(40);
        assert!(decode_artwork(&truncated).is_none());
    }

    #[test]
    fn each_artwork_loads_once_and_failures_wait_before_retrying() {
        let mut cache = ArtworkCache::default();
        let t0 = Instant::now();
        let art = key("https://i.ytimg.com/vi/a/hqdefault.jpg");
        assert!(cache.begin(&art, t0));
        assert!(!cache.begin(&art, t0), "one fetch at a time per artwork");
        cache.settle(art.clone(), None, t0);
        assert!(!cache.begin(&art, t0 + Duration::from_secs(5)));
        assert!(cache.begin(&art, t0 + RETRY_ARTWORK_AFTER));
        let image = decode_artwork(&encoded(8, 8, image::ImageFormat::Png)).expect("art");
        cache.settle(art.clone(), Some(image), t0);
        assert!(cache.get(&art).is_some());
        assert!(
            !cache.begin(&art, t0),
            "a loaded artwork is never fetched again"
        );
        let other_profile = (ProfileId::new("q"), art.1.clone());
        assert!(
            cache.get(&other_profile).is_none(),
            "artwork is kept per profile"
        );
    }

    #[test]
    fn artwork_asked_before_its_profile_has_an_engine_is_asked_again_later() {
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_ui::mock::fresh_state(),
            ardia_state::ids::IdGen::with_launch("media-artwork"),
        ));
        let app = AppCoordinator::new(
            store,
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::coordinator::CoordinatorConfig::default(),
        );
        let profile = ProfileId::new("not-loaded-yet");
        let url = "https://i.ytimg.com/vi/a/hqdefault.jpg";
        assert!(app.media_artwork(&profile, url).is_none());
        app.pump();
        let key = (profile, url.to_owned());
        let mut bridge = app.bridge.lock();
        assert!(
            bridge.artwork.resting.is_empty(),
            "no engine yet is not a failed artwork"
        );
        assert!(
            bridge.artwork.begin(&key, Instant::now()),
            "the next frame asks again"
        );
    }

    #[test]
    fn more_artwork_on_screen_than_the_cache_holds_is_not_fetched_every_repaint() {
        let mut cache = ArtworkCache::default();
        let t0 = Instant::now();
        let image = decode_artwork(&encoded(4, 4, image::ImageFormat::Png)).expect("art");
        let shown: Vec<ArtworkKey> = (0..=MAX_CACHED_ARTWORK)
            .map(|n| key(&format!("https://e/{n}")))
            .collect();
        let mut repaint = |now: Instant| {
            let mut fetches = 0;
            for art in &shown {
                if cache.get(art).is_none() && cache.begin(art, now) {
                    fetches += 1;
                    cache.settle(art.clone(), Some(Arc::clone(&image)), now);
                }
            }
            fetches
        };
        assert_eq!(repaint(t0), shown.len(), "each artwork loads once");
        for frame in 1..10 {
            assert_eq!(
                repaint(t0 + Duration::from_millis(16 * frame)),
                0,
                "an artwork pushed out of the cache waits before it is fetched again"
            );
        }
        assert!(
            repaint(t0 + RETRY_ARTWORK_AFTER) > 0,
            "it is fetched again once the wait is over"
        );
    }

    #[test]
    fn the_cache_and_its_fetches_stay_bounded() {
        let mut cache = ArtworkCache::default();
        let t0 = Instant::now();
        let started = (0..MAX_ARTWORK_FETCHES + 3)
            .filter(|n| cache.begin(&key(&format!("https://a/{n}")), t0))
            .count();
        assert_eq!(started, MAX_ARTWORK_FETCHES);
        let image = decode_artwork(&encoded(4, 4, image::ImageFormat::Png)).expect("art");
        for n in 0..MAX_CACHED_ARTWORK * 2 {
            cache.settle(key(&format!("https://b/{n}")), Some(Arc::clone(&image)), t0);
        }
        assert_eq!(cache.len(), MAX_CACHED_ARTWORK);
        assert!(
            cache.get(&key("https://b/0")).is_none(),
            "oldest goes first"
        );
        let shown = key(&format!("https://b/{MAX_CACHED_ARTWORK}"));
        for n in 0..MAX_CACHED_ARTWORK * 2 {
            assert!(cache.get(&shown).is_some(), "art on screen stays cached");
            cache.settle(key(&format!("https://d/{n}")), Some(Arc::clone(&image)), t0);
        }
        assert_eq!(cache.len(), MAX_CACHED_ARTWORK);
        for n in 0..MAX_FAILED_ARTWORK * 3 {
            cache.settle(key(&format!("https://c/{n}")), None, t0);
        }
        assert!(cache.resting.len() <= MAX_FAILED_ARTWORK);
        let recent = key(&format!("https://c/{}", MAX_FAILED_ARTWORK * 3 - 1));
        assert!(
            !cache.begin(&recent, t0),
            "a full failure list keeps the newest backoffs"
        );
    }
}
