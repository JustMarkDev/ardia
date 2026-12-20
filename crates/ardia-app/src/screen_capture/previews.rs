use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use image::ImageEncoder;

use super::lifecycle::{FlatPreviews, Rounds};
use crate::screen_capture::{MAX_CACHED_THUMBS, PREVIEW_REFRESH, THUMB_TTL, overdue};

#[derive(Default)]
pub(super) struct Cache {
    thumbs: HashMap<String, (Arc<gpui::Image>, Instant)>,
    rounds: Rounds,
    round_started: Option<Instant>,
    active_limit: usize,
    preview_picker: String,
    previews_counted: std::collections::HashSet<String>,
}

#[derive(Clone)]
pub(super) struct PreviewBatch {
    consent: crate::counted::Token,
    asked: usize,
    started: Instant,
}

impl PreviewBatch {
    fn first_of(cache: &mut Cache, picker: &str, ids: &[String]) -> Option<Self> {
        if cache.preview_picker != picker {
            cache.preview_picker = picker.to_owned();
            cache.previews_counted.clear();
        }
        let segment = ids.first()?.split(':').next().unwrap_or_default();
        cache
            .previews_counted
            .insert(segment.to_owned())
            .then(|| Self {
                consent: crate::counted::token(),
                asked: ids.len(),
                started: Instant::now(),
            })
    }

    pub(super) fn found(&self, missing: usize, flat: FlatPreviews) {
        let consent = self.consent.as_ref();
        let took = (self.started.elapsed().as_secs_f64() * 1000.0).round() as u64;
        let asked = self.asked as u64;
        let blank = flat.blank.min(asked);
        ardia_telemetry::counts::add_for(consent, "share_previews_asked", asked);
        ardia_telemetry::counts::add_for(consent, "share_previews_missing", missing as u64);
        ardia_telemetry::counts::add_for(consent, "share_previews_blank", blank);
        ardia_telemetry::counts::add_for(consent, "share_previews_black", flat.black.min(blank));
        ardia_telemetry::counts::add_for(consent, "share_preview_ms", took);
        ardia_telemetry::counts::add_for(consent, "share_preview_batches", 1);
    }

    pub(super) fn failed(&self) {
        ardia_telemetry::counts::add_for(self.consent.as_ref(), "share_preview_failures", 1);
    }
}

fn prune_thumbs(cache: &mut Cache, now: Instant) {
    cache
        .thumbs
        .retain(|_, (_, at)| now.saturating_duration_since(*at) < THUMB_TTL);
}

fn store_thumb(cache: &mut Cache, id: String, image: Arc<gpui::Image>, now: Instant) {
    prune_thumbs(cache, now);
    if let Some((existing, at)) = cache.thumbs.get_mut(&id)
        && existing.id() == image.id()
        && existing.bytes == image.bytes
    {
        *at = now;
        return;
    }
    cache.thumbs.insert(id, (image, now));
    let limit = cache.active_limit.max(MAX_CACHED_THUMBS);
    while cache.thumbs.len() > limit {
        let Some(oldest) = cache
            .thumbs
            .iter()
            .min_by_key(|(_, (_, at))| *at)
            .map(|(key, _)| key.clone())
        else {
            break;
        };
        cache.thumbs.remove(&oldest);
    }
}

pub(super) fn rgba_png(
    width: usize,
    height: usize,
    bytes_per_row: usize,
    bgra: &[u8],
) -> Option<Vec<u8>> {
    let mut rgba = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        let start = row * bytes_per_row;
        let line = bgra.get(start..start + width * 4)?;
        for px in line.as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    }
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            &rgba,
            width as u32,
            height as u32,
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    Some(out)
}

type Thumbnails = HashMap<String, Arc<gpui::Image>>;

pub(super) struct Refresh {
    pub(super) generation: u64,
    pub(super) batch: Option<PreviewBatch>,
}

impl Cache {
    pub(super) fn clear(&mut self) {
        self.thumbs.clear();
        self.active_limit = 0;
        self.rounds.clear();
        self.round_started = None;
    }

    pub(super) fn prepare(
        &mut self,
        active_ids: &[String],
        picker: &str,
    ) -> (Thumbnails, Option<Refresh>) {
        prune_thumbs(self, Instant::now());
        self.active_limit = MAX_CACHED_THUMBS.max(active_ids.len());
        let found = active_ids
            .iter()
            .filter_map(|id| {
                self.thumbs
                    .get(id)
                    .map(|(image, _)| (id.clone(), Arc::clone(image)))
            })
            .collect();
        let stale = active_ids.iter().any(|id| {
            self.thumbs
                .get(id)
                .is_none_or(|(_, at)| at.elapsed() >= PREVIEW_REFRESH)
        });
        let refresh = self
            .rounds
            .begin(stale, overdue(self.round_started))
            .map(|generation| {
                self.round_started = Some(Instant::now());
                Refresh {
                    generation,
                    batch: PreviewBatch::first_of(self, picker, active_ids),
                }
            });
        (found, refresh)
    }

    pub(super) fn finish(&mut self, generation: u64) -> bool {
        self.rounds.finish(generation)
    }

    pub(super) fn store(
        &mut self,
        generation: u64,
        id: String,
        image: Arc<gpui::Image>,
        now: Instant,
    ) {
        if self.rounds.is_current(generation) {
            store_thumb(self, id, image, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen_capture::Flatness;
    use std::time::Duration;

    #[test]
    fn cleared_previews_cannot_populate_or_finish_a_new_batch() {
        let mut cache = Cache::default();
        let ids = previews(&["window:1:0"]);
        let (_, first) = cache.prepare(&ids, "picker");
        let first = first.expect("initial refresh");
        assert!(first.batch.is_some());
        let old = first.generation;
        cache.clear();
        let (_, second) = cache.prepare(&ids, "picker");
        let second = second.expect("refresh after clearing");
        assert!(second.batch.is_none());
        let current = second.generation;
        let image = Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![1]));
        cache.store(old, ids[0].clone(), image.clone(), Instant::now());
        assert!(!cache.finish(old));
        let (found, pending) = cache.prepare(&ids, "picker");
        assert!(found.is_empty());
        assert!(pending.is_none());
        cache.store(current, ids[0].clone(), image, Instant::now());
        assert!(cache.finish(current));
        assert!(cache.prepare(&ids, "picker").0.contains_key(&ids[0]));
    }

    #[test]
    fn a_round_that_never_answers_gives_way_after_the_deadline() {
        let mut cache = Cache::default();
        let ids = previews(&["window:1:0"]);
        let stuck = cache
            .prepare(&ids, "picker")
            .1
            .expect("first round")
            .generation;
        assert!(cache.prepare(&ids, "picker").1.is_none());
        cache.round_started = Instant::now().checked_sub(crate::screen_capture::ROUND_DEADLINE);
        let next = cache
            .prepare(&ids, "picker")
            .1
            .expect("an overdue round is replaced")
            .generation;
        assert_ne!(stuck, next);
        let image = Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![1]));
        cache.store(stuck, ids[0].clone(), image, Instant::now());
        assert!(!cache.finish(stuck));
        assert!(cache.prepare(&ids, "picker").0.is_empty());
        assert!(cache.finish(next));
    }

    fn previews(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    fn share_counts(on: Option<&ardia_telemetry::Consent>) -> [u64; 5] {
        let counts = ardia_telemetry::counts::take(on);
        let field = |name: &str| counts.get(name).and_then(|v| v.as_u64()).unwrap_or(0);
        [
            field("share_previews_asked"),
            field("share_previews_missing"),
            field("share_preview_batches"),
            field("share_preview_failures"),
            field("share_preview_ms"),
        ]
    }

    #[test]
    fn only_the_first_preview_batch_of_each_picker_segment_is_counted() {
        let _sharing = crate::telemetry::test_client::start(true);
        let on = ardia_telemetry::consent_now();
        let mut cache = Cache::default();
        let windows = previews(&["window:1:0", "window:2:0", "window:3:0"]);
        let screens = previews(&["screen:69:0"]);

        let first = PreviewBatch::first_of(&mut cache, "pick-1", &windows).expect("counted");
        assert!(
            PreviewBatch::first_of(&mut cache, "pick-1", &windows).is_none(),
            "the 5 second refreshes of one segment aren't counted again"
        );
        std::thread::sleep(Duration::from_millis(20));
        first.found(1, FlatPreviews::default());
        let [asked, missing, batches, failures, ms] = share_counts(on.as_ref());
        assert_eq!([asked, missing, batches, failures], [3, 1, 1, 0]);
        assert!(ms >= 20, "the batch took {ms} ms");

        PreviewBatch::first_of(&mut cache, "pick-1", &screens)
            .expect("another segment of the same picker is counted")
            .failed();
        let [asked, _, batches, failures, _] = share_counts(on.as_ref());
        assert_eq!([asked, batches, failures], [0, 0, 1]);

        PreviewBatch::first_of(&mut cache, "pick-2", &windows)
            .expect("the next picker counts its first batch again")
            .found(0, FlatPreviews::default());
        let [asked, missing, batches, _, _] = share_counts(on.as_ref());
        assert_eq!([asked, missing, batches], [3, 0, 1]);
        assert!(PreviewBatch::first_of(&mut cache, "pick-2", &[]).is_none());
    }

    #[test]
    fn a_preview_batch_counts_under_the_consent_it_began_in() {
        let sharing = crate::telemetry::test_client::start(true);
        let before = ardia_telemetry::consent_now();
        let mut cache = Cache::default();
        let batch = PreviewBatch::first_of(&mut cache, "pick", &previews(&["screen:1:0"]))
            .expect("counted");
        sharing.client.replace_install_id();
        let after = ardia_telemetry::consent_now();
        assert_ne!(before, after);
        batch.found(0, FlatPreviews::default());
        assert_eq!(share_counts(after.as_ref())[0], 0);
    }

    #[test]
    fn a_batch_counts_its_flat_previews_and_black_ones_among_them() {
        let _sharing = crate::telemetry::test_client::start(true);
        let on = ardia_telemetry::consent_now();
        let mut cache = Cache::default();
        let mut flat = FlatPreviews::default();
        for flatness in [Flatness::Flat, Flatness::Black, Flatness::Detailed] {
            flat.note(flatness);
        }
        PreviewBatch::first_of(
            &mut cache,
            "pick",
            &previews(&["window:1:0", "window:2:0", "window:3:0"]),
        )
        .expect("counted")
        .found(0, flat);
        let counts = ardia_telemetry::counts::take(on.as_ref());
        let field = |name: &str| counts.get(name).and_then(|v| v.as_u64()).unwrap_or(0);
        assert_eq!(
            [
                field("share_previews_asked"),
                field("share_previews_blank"),
                field("share_previews_black")
            ],
            [3, 2, 1]
        );

        PreviewBatch::first_of(
            &mut cache,
            "pick-2",
            &previews(&["window:1:0", "window:2:0", "window:3:0"]),
        )
        .expect("counted")
        .found(0, FlatPreviews { blank: 2, black: 5 });
        let counts = ardia_telemetry::counts::take(on.as_ref());
        let field = |name: &str| counts.get(name).and_then(|v| v.as_u64()).unwrap_or(0);
        assert_eq!(
            [
                field("share_previews_asked"),
                field("share_previews_blank"),
                field("share_previews_black")
            ],
            [3, 2, 2],
            "black previews are some of the flat ones, never more"
        );
    }

    #[test]
    fn bgra_frames_turn_into_png() {
        let png = rgba_png(1, 1, 4, &[1, 2, 3, 255]).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        assert!(rgba_png(2, 1, 8, &[0; 4]).is_none());
    }

    #[test]
    fn thumbnail_cache_evicts_expired_and_excess_entries() {
        let mut cache = Cache::default();
        let start = Instant::now();
        let make = || {
            Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                vec![1, 2, 3],
            ))
        };
        for i in 0..(MAX_CACHED_THUMBS + 10) {
            store_thumb(
                &mut cache,
                format!("window:{i}:0"),
                make(),
                start + Duration::from_millis(i as u64),
            );
        }
        assert_eq!(cache.thumbs.len(), MAX_CACHED_THUMBS);
        assert!(!cache.thumbs.contains_key("window:0:0"));

        let kept_key = format!("window:{}:0", MAX_CACHED_THUMBS + 5);
        let before = Arc::clone(&cache.thumbs.get(&kept_key).expect("kept").0);
        store_thumb(
            &mut cache,
            kept_key.clone(),
            make(),
            start + Duration::from_secs(6),
        );
        let after = Arc::clone(&cache.thumbs.get(&kept_key).expect("still kept").0);
        assert!(
            Arc::ptr_eq(&before, &after),
            "unchanged thumbnail bytes must reuse the existing Arc"
        );

        cache.active_limit = 80;
        for i in 0..80 {
            store_thumb(
                &mut cache,
                format!("window:many:{i}"),
                make(),
                start + Duration::from_secs(10) + Duration::from_millis(i as u64),
            );
        }
        assert_eq!(cache.thumbs.len(), 80);

        prune_thumbs(&mut cache, start + THUMB_TTL + Duration::from_secs(20));
        assert!(cache.thumbs.is_empty());
    }
}
