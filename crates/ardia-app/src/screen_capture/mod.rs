mod lifecycle;
mod previews;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_ui::media::share::{DisplaySource, SourceKind};
use parking_lot::Mutex;

pub use lifecycle::{FlatPreviews, Flatness, MAX_THUMB_SIDE, thumb_size};
use lifecycle::{Rounds, Settled, Tally};
use previews::{Cache as PreviewCache, PreviewBatch, Refresh, rgba_png};

use crate::platform::screen_capture::SOURCES;

pub const SOURCES_REFRESH: Duration = Duration::from_millis(2500);
pub const PREVIEW_REFRESH: Duration = Duration::from_millis(5000);
pub const MAX_CACHED_THUMBS: usize = 64;
pub const MAX_CAPTURE_SOURCES: usize = 256;
pub const THUMB_TTL: Duration = Duration::from_secs(60);
pub const ROUND_DEADLINE: Duration = Duration::from_secs(15);

fn overdue(started: Option<Instant>) -> bool {
    started.is_some_and(|at| at.elapsed() >= ROUND_DEADLINE)
}

pub type Notify = Arc<dyn Fn() + Send + Sync>;

pub struct Thumb {
    pub image: Arc<gpui::Image>,
    pub flatness: Flatness,
}

pub trait DisplaySources: Sync {
    fn permission(&self) -> bool;
    fn ask_permission(&self) -> bool;
    fn screens(&self) -> Vec<DisplaySource>;
    fn listing(&self, listed: Listed);
    fn thumbnails(&self, ids: Vec<String>, width: f64, shots: Shots);
}

pub fn thumb_from_bgra(
    width: usize,
    height: usize,
    bytes_per_row: usize,
    bgra: &[u8],
) -> Option<Thumb> {
    let png = rgba_png(width, height, bytes_per_row, bgra)?;
    let flatness = flatness(width, height, bytes_per_row, bgra).unwrap_or_default();
    Some(Thumb {
        image: Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)),
        flatness,
    })
}

pub fn scaled_thumb(
    width: usize,
    height: usize,
    bytes_per_row: usize,
    bgra: &[u8],
    target: f64,
) -> Option<Thumb> {
    if width == 0 || height == 0 || bytes_per_row < width * 4 {
        return None;
    }
    let (wide, high) = thumb_size(target, width as f64, height as f64);
    let mut out = Vec::with_capacity(wide * high * 4);
    for y in 0..high {
        let from = (y * height / high).min(height - 1) * bytes_per_row;
        let line = bgra.get(from..from + width * 4)?;
        for x in 0..wide {
            let at = (x * width / wide).min(width - 1) * 4;
            out.extend_from_slice(&line[at..at + 4]);
        }
    }
    thumb_from_bgra(wide, high, wide * 4, &out)
}

#[derive(Default)]
struct Listing {
    sources: Vec<DisplaySource>,
    at: Option<Instant>,
    rounds: Rounds,
    started: Option<Instant>,
}

#[derive(Default)]
struct CaptureCache {
    listing: Listing,
    previews: PreviewCache,
}

static CACHE: Mutex<Option<CaptureCache>> = Mutex::new(None);

fn with_cache<R>(f: impl FnOnce(&mut CaptureCache) -> R) -> R {
    let mut guard = CACHE.lock();
    f(guard.get_or_insert_with(CaptureCache::default))
}

pub struct Listed {
    generation: u64,
    notify: Option<Notify>,
}

impl Listed {
    pub fn deliver(mut self, sources: Vec<DisplaySource>) {
        let landed = with_cache(|cache| {
            let listing = &mut cache.listing;
            if !listing.rounds.finish(self.generation) {
                return false;
            }
            listing.sources = sources;
            listing.at = Some(Instant::now());
            true
        });
        if let Some(notify) = self.notify.take().filter(|_| landed) {
            notify();
        }
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        let Some(notify) = self.notify.take() else {
            return;
        };
        if with_cache(|cache| cache.listing.rounds.finish(self.generation)) {
            notify();
        }
    }
}

struct Batch {
    generation: u64,
    tally: Mutex<Tally>,
    batch: Option<PreviewBatch>,
    notify: Notify,
}

impl Batch {
    fn settle(&self, outcome: Option<Settled>) {
        match outcome {
            Some(Settled::Found { missing, flat }) => {
                if with_cache(|cache| cache.previews.finish(self.generation)) {
                    if let Some(batch) = &self.batch {
                        batch.found(missing, flat);
                    }
                    (self.notify)();
                }
            }
            Some(Settled::Failed) => {
                with_cache(|cache| cache.previews.finish(self.generation));
                if let Some(batch) = &self.batch {
                    batch.failed();
                }
            }
            None => {}
        }
    }
}

impl Drop for Batch {
    fn drop(&mut self) {
        let outcome = self.tally.get_mut().abandon();
        self.settle(outcome);
    }
}

#[derive(Clone)]
pub struct Shots(Arc<Batch>);

impl Shots {
    pub fn arrive(&self, id: &str, thumb: Option<Thumb>) {
        let got = thumb.as_ref().map(|thumb| thumb.flatness);
        if let Some(thumb) = thumb {
            with_cache(|cache| {
                cache.previews.store(
                    self.0.generation,
                    id.to_owned(),
                    thumb.image,
                    Instant::now(),
                );
            });
        }
        let outcome = self.0.tally.lock().arrive(got);
        self.0.settle(outcome);
    }

    pub fn fail(&self) {
        let outcome = self.0.tally.lock().fail();
        self.0.settle(outcome);
    }
}

pub fn screen_recording_allowed() -> bool {
    !background() && SOURCES.permission()
}

pub fn request_screen_recording() -> bool {
    if screen_recording_allowed() {
        return true;
    }
    if background() {
        log::info!("background mode: screen capture permission request not shown");
        return false;
    }
    SOURCES.ask_permission()
}

pub fn sources_with(notify: Notify) -> Vec<DisplaySource> {
    let mut out = SOURCES.screens();
    if background() {
        return out;
    }
    let allowed = screen_recording_allowed();
    let round = with_cache(|cache| {
        let listing = &mut cache.listing;
        if !allowed {
            listing.sources.clear();
            listing.at = None;
            return None;
        }
        out.extend(listing.sources.iter().cloned());
        let stale = listing.at.is_none_or(|at| at.elapsed() >= SOURCES_REFRESH);
        let round = listing.rounds.begin(stale, overdue(listing.started));
        if round.is_some() {
            listing.started = Some(Instant::now());
        }
        round
    });
    if let Some(generation) = round {
        SOURCES.listing(Listed {
            generation,
            notify: Some(notify),
        });
    }
    out
}

pub fn clear_thumbs() {
    with_cache(|cache| {
        cache.previews.clear();
        cache.listing.rounds.clear();
        cache.listing.started = None;
    });
}

pub fn thumbnails(
    ids: &[String],
    width: f64,
    picker: &str,
    notify: Notify,
) -> HashMap<String, Arc<gpui::Image>> {
    if background() || ids.is_empty() || width.is_nan() || width < 1.0 {
        return HashMap::new();
    }
    let active_ids = &ids[..ids.len().min(MAX_CAPTURE_SOURCES)];
    let (found, refresh) = with_cache(|cache| cache.previews.prepare(active_ids, picker));
    if let Some(Refresh { generation, batch }) = refresh {
        let shots = Shots(Arc::new(Batch {
            generation,
            tally: Mutex::new(Tally::new(active_ids.len())),
            batch,
            notify,
        }));
        SOURCES.thumbnails(active_ids.to_vec(), width, shots);
    }
    found
}

const FLATNESS_SIDE: usize = 16;
const FLAT_SPREAD: u32 = 6;
const BLACK_MEAN: u64 = 8;

pub fn flatness(
    width: usize,
    height: usize,
    bytes_per_row: usize,
    pixels: &[u8],
) -> Option<Flatness> {
    if width == 0 || height == 0 || bytes_per_row < width * 4 {
        return None;
    }
    let mut low = [u32::MAX; 3];
    let mut high = [0u32; 3];
    let mut sum = 0u64;
    for cell_y in 0..FLATNESS_SIDE {
        let (top, bottom) = span(cell_y, height);
        for cell_x in 0..FLATNESS_SIDE {
            let (left, right) = span(cell_x, width);
            let mut total = [0u64; 3];
            let mut count = 0u64;
            for y in top..bottom {
                let row = pixels.get(y * bytes_per_row..y * bytes_per_row + width * 4)?;
                for px in row[left * 4..right * 4].as_chunks::<4>().0 {
                    for (c, slot) in total.iter_mut().enumerate() {
                        *slot += u64::from(px[c]);
                    }
                    count += 1;
                }
            }
            for c in 0..3 {
                let value = (total[c] / count.max(1)) as u32;
                low[c] = low[c].min(value);
                high[c] = high[c].max(value);
                sum += u64::from(value);
            }
        }
    }
    if (0..3).any(|c| high[c] - low[c] > FLAT_SPREAD) {
        return Some(Flatness::Detailed);
    }
    let mean = sum / (FLATNESS_SIDE * FLATNESS_SIDE * 3) as u64;
    Some(if mean < BLACK_MEAN {
        Flatness::Black
    } else {
        Flatness::Flat
    })
}

fn span(cell: usize, length: usize) -> (usize, usize) {
    let start = cell * length / FLATNESS_SIDE;
    let end = ((cell + 1) * length / FLATNESS_SIDE)
        .max(start + 1)
        .min(length);
    (start.min(length - 1), end)
}

pub fn background() -> bool {
    std::env::var("ARDIA_BACKGROUND").is_ok_and(|v| v == "1")
}

pub fn may_capture(source: &str, hidden: bool) -> bool {
    if !hidden || !(source.starts_with("screen:") || source.starts_with("window:")) {
        return true;
    }
    log::info!(
        "background mode: {} capture refused, a hidden instance never captures the screen",
        source.split(':').next().unwrap_or_default()
    );
    false
}

pub fn source_number(source: &str) -> Option<(SourceKind, u32)> {
    let mut parts = source.split(':');
    let kind = match parts.next()? {
        "screen" => SourceKind::Screen,
        "window" => SourceKind::Window,
        _ => return None,
    };
    let number = parts.next()?.parse().ok()?;
    Some((kind, number))
}

pub fn screen_title(name: &str, index: usize) -> String {
    let name = name.trim();
    let generic = name
        .strip_prefix("Screen ")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()));
    if name.is_empty() || generic {
        format!("Display {}", index + 1)
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::{Flatness, SourceKind, flatness, scaled_thumb, screen_title, source_number};

    #[test]
    fn scaled_thumbs_sample_inside_padded_rows_and_refuse_short_frames() {
        let mut frame = Vec::new();
        for _ in 0..30 {
            frame.extend([0u8, 0, 0, 255].repeat(40));
            frame.extend([7u8; 8]);
        }
        let thumb = scaled_thumb(40, 30, 168, &frame, 20.0).expect("scaled");
        assert_eq!(thumb.flatness, Flatness::Black);
        assert!(thumb.image.bytes.starts_with(b"\x89PNG"));
        assert!(scaled_thumb(40, 30, 168, &frame[..1000], 20.0).is_none());
        assert!(scaled_thumb(40, 30, 100, &frame, 20.0).is_none());
        assert!(scaled_thumb(0, 30, 168, &frame, 20.0).is_none());
        assert!(scaled_thumb(40, 30, 168, &frame, f64::NAN).is_some());
    }

    #[test]
    fn source_ids_parse_and_screens_get_friendly_names() {
        assert_eq!(source_number("screen:69:0"), Some((SourceKind::Screen, 69)));
        assert_eq!(
            source_number("window:1234:0"),
            Some((SourceKind::Window, 1234))
        );
        assert_eq!(source_number("web-contents-media-stream://1:2"), None);
        assert_eq!(screen_title("Screen 2", 1), "Display 2");
        assert_eq!(screen_title("", 0), "Display 1");
        assert_eq!(
            screen_title("Built-in Retina Display", 0),
            "Built-in Retina Display"
        );
    }

    fn solid(width: usize, height: usize, bgra: [u8; 4]) -> Vec<u8> {
        bgra.repeat(width * height)
    }

    #[test]
    fn one_color_previews_are_flat_and_dark_ones_black() {
        assert_eq!(
            flatness(40, 30, 160, &solid(40, 30, [250, 250, 250, 255])),
            Some(Flatness::Flat)
        );
        assert_eq!(
            flatness(40, 30, 160, &solid(40, 30, [0, 0, 0, 255])),
            Some(Flatness::Black)
        );
        assert_eq!(
            flatness(40, 30, 160, &solid(40, 30, [9, 9, 9, 255])),
            Some(Flatness::Flat),
            "a mean of 8 or more is a dark flat color, not black"
        );
        let mut noisy = solid(40, 30, [3, 3, 3, 255]);
        for px in noisy.as_chunks_mut::<4>().0.iter_mut().step_by(7) {
            px[0] = 5;
        }
        assert_eq!(
            flatness(40, 30, 160, &noisy),
            Some(Flatness::Black),
            "a spread of 6 or less still counts as one color"
        );
        let mut page = solid(64, 64, [255, 255, 255, 255]);
        for row in 20..40 {
            for px in page[row * 256..row * 256 + 128].as_chunks_mut::<4>().0 {
                *px = [20, 20, 20, 255];
            }
        }
        assert_eq!(flatness(64, 64, 256, &page), Some(Flatness::Detailed));
    }

    #[test]
    fn flatness_reads_rows_past_their_padding_and_refuses_short_frames() {
        let mut padded = Vec::new();
        for _ in 0..20 {
            padded.extend(solid(20, 1, [0, 0, 0, 255]));
            padded.extend([255u8; 16]);
        }
        assert_eq!(flatness(20, 20, 96, &padded), Some(Flatness::Black));
        assert_eq!(
            flatness(3, 2, 12, &solid(3, 2, [0, 0, 0, 255])),
            Some(Flatness::Black)
        );
        assert_eq!(flatness(20, 20, 80, &[0; 40]), None);
        assert_eq!(flatness(0, 20, 80, &[]), None);
        assert_eq!(flatness(20, 20, 40, &[0; 800]), None);
    }
}
