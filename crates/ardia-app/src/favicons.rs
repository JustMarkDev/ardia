use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak, mpsc};
use std::time::{Duration, Instant, SystemTime};

use ardia_engine::recent::Recent;
use ardia_theme::{IconPixels, IconTheme, classify_icon};
use ardia_ui::primitives::favicon::{favicon_from_rgba, render_image_from_rgba};
use futures::channel::oneshot;
use gpui::{ImageFormat, RenderImage};

mod cleanup;
pub use cleanup::{clear_disk, prune_disk};

pub const MAX_ICON_BYTES: usize = 512 * 1024;
pub const MAX_ICON_SIDE: u32 = 1024;
pub const MAX_ICON_URL: usize = 2048;
pub const MAX_CACHED_ICONS: usize = 512;
pub const MAX_FAILED_ICONS: usize = 1024;
pub const RETRY_FAILED_AFTER: Duration = Duration::from_secs(300);
pub const DISK_ICON_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const SVG_THEME_SIDE: u32 = 32;
pub const ICON_RASTER_SIDE: u32 = 64;
pub const MAX_PENDING_ICONS: usize = 128;
pub const MAX_ICON_FETCHES: usize = 6;
pub const MAX_DISK_JOBS: usize = MAX_PENDING_ICONS * 2;
pub const DISK_ICON_BUDGET: u64 = 20 * 1024 * 1024;
pub const PRUNE_EVERY_STORES: u32 = 64;
pub const MAX_DATA_ICON_THEMES: usize = 128;
pub const INITIAL_PRUNE_IDLE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedIcon {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl DecodedIcon {
    pub fn pixels(&self) -> IconPixels<'_> {
        IconPixels {
            width: self.width,
            height: self.height,
            rgba: &self.rgba,
        }
    }

    pub fn theme(&self) -> IconTheme {
        classify_icon(self.pixels())
    }
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(256)];
    let text = String::from_utf8_lossy(head).to_ascii_lowercase();
    text.contains("<svg") || text.trim_start().starts_with("<?xml")
}

pub fn decode(bytes: &[u8]) -> Option<DecodedIcon> {
    if bytes.is_empty() || bytes.len() > MAX_ICON_BYTES || looks_like_svg(bytes) {
        return None;
    }
    let image = ardia_ui::primitives::web_image::thumbnail(bytes, MAX_ICON_SIDE)?;
    let (width, height) = image.dimensions();
    (width > 0 && height > 0).then(|| DecodedIcon {
        width: width as usize,
        height: height as usize,
        rgba: image.into_raw(),
    })
}

pub fn decode_rgba(width: usize, height: usize, rgba: &[u8]) -> Option<DecodedIcon> {
    let wanted = width.checked_mul(height)?.checked_mul(4)?;
    let fits = width > 0
        && height > 0
        && width <= MAX_ICON_SIDE as usize
        && height <= MAX_ICON_SIDE as usize
        && rgba.len() == wanted;
    fits.then(|| DecodedIcon {
        width,
        height,
        rgba: rgba.to_vec(),
    })
}

pub fn data_url_bytes(url: &str) -> Option<Vec<u8>> {
    let rest = url.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    if payload.len() > MAX_ICON_BYTES * 3 + 16 {
        return None;
    }
    let bytes = ardia_ui::primitives::favicon::data_uri_payload(meta, payload)?;
    (bytes.len() <= MAX_ICON_BYTES).then_some(bytes)
}

pub fn is_remote(url: &str) -> bool {
    if url.len() > MAX_ICON_URL || url.chars().any(char::is_control) {
        return false;
    }
    let scheme = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    scheme.starts_with("https://") || scheme.starts_with("http://")
}

pub fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
    let starts = |magic: &[u8]| bytes.starts_with(magic);
    if starts(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if starts(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageFormat::Jpeg)
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else if bytes.len() >= 12 && starts(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some(ImageFormat::Webp)
    } else if starts(b"BM") {
        Some(ImageFormat::Bmp)
    } else if starts(&[0, 0, 1, 0]) {
        Some(ImageFormat::Ico)
    } else if looks_like_svg(bytes) {
        Some(ImageFormat::Svg)
    } else {
        None
    }
}

pub(crate) fn svg_raster(bytes: &[u8], side: u32) -> Option<image::RgbaImage> {
    if bytes.is_empty() || bytes.len() > MAX_ICON_BYTES {
        return None;
    }
    ardia_ui::primitives::favicon::svg_raster(bytes, side)
}

pub fn svg_theme(bytes: &[u8]) -> Option<IconTheme> {
    let raster = svg_raster(bytes, SVG_THEME_SIDE)?;
    Some(classify_icon(IconPixels {
        width: raster.width() as usize,
        height: raster.height() as usize,
        rgba: raster.as_raw(),
    }))
}

pub fn is_avif(bytes: &[u8]) -> bool {
    if bytes.len() < 16 || &bytes[4..8] != b"ftyp" {
        return false;
    }
    let declared = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let header = &bytes[..declared.clamp(16, bytes.len())];
    let (compatible, _) = header[16..].as_chunks::<4>();
    std::iter::once(&header[8..12])
        .chain(compatible.iter().map(|brand| brand.as_slice()))
        .any(|brand| brand == b"avif" || brand == b"avis")
}

fn bounded_raster(bytes: &[u8]) -> Option<image::RgbaImage> {
    let raster = match sniff(bytes) {
        Some(ImageFormat::Svg) => return svg_raster(bytes, ICON_RASTER_SIDE),
        Some(_) => decoded_raster(bytes)?,
        None if is_avif(bytes) => decoded_raster(bytes)?,
        None => return None,
    };
    let (width, height) = raster.dimensions();
    if width <= ICON_RASTER_SIDE && height <= ICON_RASTER_SIDE {
        return Some(raster);
    }
    let scale = ICON_RASTER_SIDE as f32 / width.max(height) as f32;
    let fit = |extent: u32| ((extent as f32 * scale).round() as u32).clamp(1, ICON_RASTER_SIDE);
    Some(downscaled(&raster, fit(width), fit(height)))
}

fn decoded_raster(bytes: &[u8]) -> Option<image::RgbaImage> {
    let icon = decode(bytes)?;
    image::RgbaImage::from_raw(icon.width as u32, icon.height as u32, icon.rgba)
}

pub fn downscaled(raster: &image::RgbaImage, width: u32, height: u32) -> image::RgbaImage {
    let premultiplied = image::Rgba32FImage::from_fn(raster.width(), raster.height(), |x, y| {
        let [r, g, b, a] = raster.get_pixel(x, y).0.map(|v| f32::from(v) / 255.0);
        image::Rgba([r * a, g * a, b * a, a])
    });
    let resized = image::imageops::resize(
        &premultiplied,
        width,
        height,
        image::imageops::FilterType::Lanczos3,
    );
    image::RgbaImage::from_fn(width, height, |x, y| {
        let [r, g, b, a] = resized.get_pixel(x, y).0;
        let alpha = a.clamp(0.0, 1.0);
        let channel = |value: f32| {
            let straight = if alpha > 0.0 { value / alpha } else { 0.0 };
            (straight.clamp(0.0, 1.0) * 255.0).round() as u8
        };
        image::Rgba([
            channel(r),
            channel(g),
            channel(b),
            (alpha * 255.0).round() as u8,
        ])
    })
}

#[derive(Clone, Debug)]
pub struct IconEntry {
    pub image: Arc<RenderImage>,
    pub theme: IconTheme,
    pub template: Option<Arc<image::RgbaImage>>,
    pub dark_contrast: Option<Arc<RenderImage>>,
}

pub const MAX_INKED_ICONS: usize = 256;
pub const DARK_CONTRAST_INK: [u8; 4] = [240, 240, 240, 255];

pub fn is_white_template(theme: IconTheme) -> bool {
    matches!(theme, IconTheme::Template { mean, .. } if mean.luminance() > ardia_theme::icon_theme::NEAR_WHITE_LUMINANCE)
}

pub fn inked_raster(mask: &image::RgbaImage, color: [u8; 4]) -> image::RgbaImage {
    let [r, g, b, a] = color;
    image::RgbaImage::from_fn(mask.width(), mask.height(), |x, y| {
        let alpha = mask.get_pixel(x, y)[3];
        let shown = (u16::from(alpha) * u16::from(a) + 127) / 255;
        image::Rgba([r, g, b, shown as u8])
    })
}

pub fn ink_image(mask: &image::RgbaImage, color: [u8; 4]) -> Arc<RenderImage> {
    render_image_from_rgba(inked_raster(mask, color))
}

pub fn prepare(bytes: &[u8]) -> Option<IconEntry> {
    if bytes.is_empty() || bytes.len() > MAX_ICON_BYTES {
        return None;
    }
    let _span = ardia_profile::span(ardia_profile::Span::FaviconDecode);
    let raster = bounded_raster(bytes)?;
    let theme = classify_icon(IconPixels {
        width: raster.width() as usize,
        height: raster.height() as usize,
        rgba: raster.as_raw(),
    });
    let dark_contrast = match theme {
        IconTheme::Template { mean, .. }
            if mean.luminance() < ardia_theme::icon_theme::NEAR_BLACK_LUMINANCE
                && raster.pixels().any(|pixel| pixel[3] == 0) =>
        {
            ardia_telemetry::counts::count("favicon_dark_contrast_assets");
            Some(favicon_from_rgba(inked_raster(&raster, DARK_CONTRAST_INK)))
        }
        _ => None,
    };
    let template = is_white_template(theme).then(|| Arc::new(raster.clone()));
    Some(IconEntry {
        image: favicon_from_rgba(raster),
        theme,
        dark_contrast,
        template,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconRequest {
    Started,
    Waiting,
    FailedRecently,
    Busy,
}

struct ReadyIcon {
    url: Arc<str>,
    entry: IconEntry,
    colors: HashSet<[u8; 4]>,
}

#[derive(Default)]
pub struct IconCache {
    ready: Recent<Arc<str>, ReadyIcon, MAX_CACHED_ICONS>,
    waiting: HashMap<String, Option<ardia_state::ProfileId>>,
    failed: Recent<Arc<str>, Instant, MAX_FAILED_ICONS>,
    fetching: usize,
    queued_fetches: VecDeque<crate::counted::Counted<(String, String)>>,
    memory_only: HashSet<String>,
    inked: Recent<(Arc<str>, [u8; 4]), Arc<RenderImage>, MAX_INKED_ICONS>,
    revision: u64,
}

impl IconCache {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn get(&self, url: &str) -> Option<&IconEntry> {
        self.ready.get(url).map(|ready| &ready.entry)
    }

    pub fn inked(&mut self, url: &str, color: [u8; 4]) -> Option<Arc<RenderImage>> {
        let key_url = self.ready.get(url).map(|ready| Arc::clone(&ready.url))?;
        let key = (key_url, color);
        let image = if let Some(found) = self.inked.remove(&key) {
            found
        } else {
            let ready = self.ready.get_mut(url)?;
            let mask = ready.entry.template.as_ref()?;
            ready.colors.insert(color);
            ink_image(mask, color)
        };
        if let Some(((old, color), _)) = self.inked.insert(key, Arc::clone(&image))
            && let Some(ready) = self.ready.get_mut(&old)
        {
            ready.colors.remove(&color);
        }
        Some(image)
    }

    pub fn trim_cold(
        &mut self,
        active_urls: &HashSet<&str>,
        keep_page_icon: impl Fn(&str) -> bool,
    ) -> usize {
        let mut evicted = Vec::new();
        self.ready.retain(|key, ready| {
            if active_urls.contains(key.as_ref())
                || key.strip_prefix("page|").is_some_and(&keep_page_icon)
            {
                return true;
            }
            for &color in &ready.colors {
                evicted.push((Arc::clone(key), color));
            }
            false
        });
        let removed = evicted.len();
        for pair in evicted {
            self.inked.remove(&pair);
        }
        removed
    }

    fn remove_variants(&mut self, url: Arc<str>, ready: ReadyIcon) {
        for color in ready.colors {
            self.inked.remove(&(url.clone(), color));
        }
    }

    pub fn status(&self, url: &str, now: Instant) -> Option<IconRequest> {
        if self.waiting.contains_key(url) {
            return Some(IconRequest::Waiting);
        }
        self.failed
            .get(url)
            .filter(|at| now.saturating_duration_since(**at) < RETRY_FAILED_AFTER)
            .map(|_| IconRequest::FailedRecently)
    }

    pub fn begin(&mut self, url: &str, now: Instant) -> IconRequest {
        if self.ready.contains_key(url) {
            return IconRequest::Waiting;
        }
        self.reserve(url, now)
    }

    pub(crate) fn begin_refresh(
        &mut self,
        profile: &ardia_state::ProfileId,
        url: &str,
        now: Instant,
    ) -> IconRequest {
        if let Some(next) = self.waiting.get_mut(url) {
            *next = Some(profile.clone());
            return IconRequest::Waiting;
        }
        self.reserve(url, now)
    }

    fn reserve(&mut self, url: &str, now: Instant) -> IconRequest {
        if let Some(status) = self.status(url, now) {
            return status;
        }
        if self.waiting.len() >= MAX_PENDING_ICONS {
            return IconRequest::Busy;
        }
        self.failed.remove(url);
        self.waiting.insert(url.to_owned(), None);
        IconRequest::Started
    }

    pub fn claim_fetch(&mut self, profile: String, url: String) -> bool {
        if self.fetching < MAX_ICON_FETCHES {
            self.fetching += 1;
            return true;
        }
        if self.queued_fetches.len() < MAX_PENDING_ICONS {
            self.queued_fetches
                .push_back(crate::counted::Counted::new((profile, url)));
        }
        false
    }

    pub(crate) fn release_fetch(&mut self) -> Option<crate::counted::Counted<(String, String)>> {
        self.fetching = self.fetching.saturating_sub(1);
        let next = self.queued_fetches.pop_front()?;
        self.fetching += 1;
        Some(next)
    }

    pub fn abandon(&mut self, url: &str) {
        self.waiting.remove(url);
        self.memory_only.remove(url);
    }

    pub(crate) fn keep_waiting_off_disk(&mut self) {
        self.memory_only = self.waiting.keys().cloned().collect();
    }

    pub(crate) fn may_store(&self, url: &str) -> bool {
        !self.memory_only.contains(url)
    }

    pub fn settle(
        &mut self,
        url: &str,
        entry: Option<IconEntry>,
        now: Instant,
    ) -> Option<ardia_state::ProfileId> {
        let refresh = self.waiting.remove(url).flatten();
        if refresh.is_none() {
            self.memory_only.remove(url);
        }
        match entry {
            Some(entry) => {
                self.revision = self.revision.wrapping_add(1);
                self.failed.remove(url);
                self.remove_ready(url);
                let url_arc: Arc<str> = Arc::from(url);
                let ready = ReadyIcon {
                    url: Arc::clone(&url_arc),
                    entry,
                    colors: HashSet::new(),
                };
                if let Some((old, evicted)) = self.ready.insert(url_arc, ready) {
                    self.remove_variants(old, evicted);
                }
            }
            None if refresh.is_some() => {}
            None => {
                self.failed.insert(Arc::from(url), now);
            }
        }
        refresh
    }

    pub(crate) fn forget_page_templates(&mut self, prefix: &str) {
        self.ready.retain(|key, _| !key.starts_with(prefix));
        self.inked.retain(|(key, _), _| !key.starts_with(prefix));
    }

    pub(crate) fn remove_ready(&mut self, url: &str) -> bool {
        let Some(ready) = self.ready.remove(url) else {
            return false;
        };
        if !ready.colors.is_empty() {
            self.remove_variants(Arc::from(url), ready);
        }
        true
    }

    pub fn len(&self) -> usize {
        self.ready.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ready.is_empty()
    }
}

pub fn disk_name(url: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in url.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}.icon")
}

#[cfg_attr(debug_assertions, track_caller)]
pub fn read_cached(dir: &Path, url: &str, now: SystemTime) -> Option<Vec<u8>> {
    ardia_profile::strict::blocking(ardia_profile::strict::Blocking::File);
    let path = dir.join(disk_name(url));
    let crate::opened_file::Opened::File(file, meta) =
        crate::opened_file::open(&path, crate::opened_file::Links::Refuse)
    else {
        return None;
    };
    let fresh = meta
        .modified()
        .ok()
        .map(|at| now.duration_since(at).unwrap_or(Duration::ZERO))
        .is_some_and(|age| age < DISK_ICON_TTL);
    let limit = (MAX_ICON_BYTES + MAX_ICON_URL + 1) as u64;
    if !fresh || !meta.is_file() || meta.len() > limit {
        crate::opened_file::remove_if_unchanged(&path, &meta);
        return None;
    }
    let stored = crate::opened_file::read_limited(file, limit)?;
    let body = stored.strip_prefix(url.as_bytes())?.strip_prefix(b"\n")?;
    (!body.is_empty()).then(|| body.to_vec())
}

pub fn write_cached(dir: &Path, url: &str, bytes: &[u8]) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let name = disk_name(url);
    let staging = dir.join(format!("{name}.partial"));
    let mut stored = Vec::with_capacity(url.len() + 1 + bytes.len());
    stored.extend_from_slice(url.as_bytes());
    stored.push(b'\n');
    stored.extend_from_slice(bytes);
    std::fs::write(&staging, &stored)?;
    std::fs::rename(&staging, dir.join(name))
}

#[derive(Debug)]
pub enum DiskJob {
    Load { url: String, profile: String },
    Store { url: String, bytes: Vec<u8> },
    Decode { url: String, bytes: Vec<u8> },
}

#[derive(Debug)]
pub enum DiskResult {
    Hit {
        url: String,
        entry: IconEntry,
    },
    Miss {
        url: String,
        profile: String,
    },
    Stored {
        url: String,
        entry: Option<IconEntry>,
    },
}

pub fn run_disk_job(dir: &Path, job: DiskJob) -> DiskResult {
    match job {
        DiskJob::Load { url, profile } => {
            match read_cached(dir, &url, SystemTime::now()).and_then(|bytes| prepare(&bytes)) {
                Some(entry) => DiskResult::Hit { url, entry },
                None => DiskResult::Miss { url, profile },
            }
        }
        DiskJob::Store { url, bytes } => {
            let entry = prepare(&bytes);
            if entry.is_some()
                && let Err(problem) = write_cached(dir, &url, &bytes)
            {
                log::debug!("a favicon wasn't cached on disk: {problem}");
            }
            DiskResult::Stored { url, entry }
        }
        DiskJob::Decode { url, bytes } => DiskResult::Stored {
            url,
            entry: prepare(&bytes),
        },
    }
}

enum DiskMessage {
    Job(DiskJob),
    Prune,
    Clear(oneshot::Sender<bool>),
}

type DiskQueueSender = mpsc::SyncSender<crate::counted::Counted<DiskMessage>>;
type PruneTask = Box<dyn FnOnce() + Send>;
type PruneElapsed = Arc<dyn Fn() -> u64 + Send + Sync>;
type PruneScheduler = Arc<dyn Fn(Duration, PruneTask) + Send + Sync>;

struct PruneSchedule {
    elapsed_ms: PruneElapsed,
    schedule: PruneScheduler,
}

impl PruneSchedule {
    fn system(started_at: Instant) -> Self {
        Self {
            elapsed_ms: Arc::new(move || {
                u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX)
            }),
            schedule: Arc::new(|delay, work| {
                crate::counted::schedule_under("favicon-initial-prune", delay, work);
            }),
        }
    }
}

fn schedule_initial_prune(
    jobs: Weak<DiskQueueSender>,
    driver: Arc<PruneSchedule>,
    last_activity_ms: Arc<AtomicU64>,
    pruned: Arc<AtomicBool>,
    prune_idle: Duration,
    delay: Duration,
) {
    let fire = Arc::clone(&driver);
    (driver.schedule)(
        delay,
        Box::new(move || {
            if pruned.load(Ordering::Relaxed) {
                return;
            }
            let Some(sender) = jobs.upgrade() else {
                return;
            };
            let now_ms = (fire.elapsed_ms)();
            let last_ms = last_activity_ms.load(Ordering::Relaxed);
            let idle = Duration::from_millis(now_ms.saturating_sub(last_ms));
            if let Some(remaining) = prune_idle.checked_sub(idle)
                && !remaining.is_zero()
            {
                schedule_initial_prune(jobs, fire, last_activity_ms, pruned, prune_idle, remaining);
                return;
            }
            match sender.try_send(crate::counted::Counted::new(DiskMessage::Prune)) {
                Ok(()) | Err(mpsc::TrySendError::Disconnected(_)) => {}
                Err(mpsc::TrySendError::Full(_)) => {
                    schedule_initial_prune(
                        jobs,
                        fire,
                        last_activity_ms,
                        pruned,
                        prune_idle,
                        prune_idle,
                    );
                }
            }
        }),
    );
}

pub struct DiskCache {
    jobs: Arc<DiskQueueSender>,
    elapsed_ms: PruneElapsed,
    last_activity_ms: Arc<AtomicU64>,
}

impl DiskCache {
    pub fn start(dir: PathBuf, deliver: impl Fn(DiskResult) + Send + 'static) -> Option<Self> {
        Self::start_with_prune_idle(
            dir,
            INITIAL_PRUNE_IDLE,
            PruneSchedule::system(Instant::now()),
            deliver,
        )
    }

    fn start_with_prune_idle(
        dir: PathBuf,
        prune_idle: Duration,
        driver: PruneSchedule,
        deliver: impl Fn(DiskResult) + Send + 'static,
    ) -> Option<Self> {
        let (jobs, inbox) =
            mpsc::sync_channel::<crate::counted::Counted<DiskMessage>>(MAX_DISK_JOBS);
        let jobs = Arc::new(jobs);
        let elapsed_ms = Arc::clone(&driver.elapsed_ms);
        let driver = Arc::new(driver);
        let last_activity_ms = Arc::new(AtomicU64::new(0));
        let pruned = Arc::new(AtomicBool::new(false));
        let worker_pruned = Arc::clone(&pruned);
        let spawned = std::thread::Builder::new()
            .name("ardia-favicons".into())
            .spawn(move || {
                ardia_platform::scheduling::ThreadRole::Utility.apply();
                let mut stores = 0u32;
                for message in inbox {
                    message.run(|message| match message {
                        DiskMessage::Job(job) => {
                            let stored = matches!(job, DiskJob::Store { .. });
                            deliver(run_disk_job(&dir, job));
                            if stored {
                                stores += 1;
                                if stores.is_multiple_of(PRUNE_EVERY_STORES) {
                                    prune_disk(&dir, DISK_ICON_BUDGET, SystemTime::now());
                                    worker_pruned.store(true, Ordering::Relaxed);
                                }
                            }
                        }
                        DiskMessage::Prune => {
                            if !worker_pruned.swap(true, Ordering::Relaxed) {
                                prune_disk(&dir, DISK_ICON_BUDGET, SystemTime::now());
                            }
                        }
                        DiskMessage::Clear(answer) => {
                            let cleared = clear_disk(&dir);
                            if let Err(problem) = &cleared {
                                log::warn!("stored favicons weren't all deleted: {problem}");
                            }
                            let _ = answer.send(cleared.is_ok());
                        }
                    });
                }
            });
        match spawned {
            Ok(_) => {
                schedule_initial_prune(
                    Arc::downgrade(&jobs),
                    driver,
                    Arc::clone(&last_activity_ms),
                    pruned,
                    prune_idle,
                    prune_idle,
                );
                Some(Self {
                    jobs,
                    elapsed_ms,
                    last_activity_ms,
                })
            }
            Err(problem) => {
                log::warn!("favicons won't be cached on disk: {problem}");
                None
            }
        }
    }

    pub fn send(&self, job: DiskJob) -> bool {
        let elapsed_ms = (self.elapsed_ms)();
        self.last_activity_ms.store(elapsed_ms, Ordering::Relaxed);
        self.jobs
            .try_send(crate::counted::Counted::new(DiskMessage::Job(job)))
            .is_ok()
    }

    pub(crate) fn clear(&self) -> oneshot::Receiver<bool> {
        let (answer, cleared) = oneshot::channel();
        let message = crate::counted::Counted::new(DiskMessage::Clear(answer));
        if self.jobs.try_send(message).is_err() {
            log::warn!("stored favicons weren't deleted: the disk worker took no more work");
        }
        cleared
    }
}

pub fn theme_for_bytes(bytes: &[u8]) -> IconTheme {
    if looks_like_svg(bytes) {
        return svg_theme(bytes).unwrap_or(IconTheme::Default);
    }
    decode(bytes).map_or(IconTheme::Default, |icon| icon.theme())
}

pub fn theme_for_data_url(url: &str) -> IconTheme {
    data_url_bytes(url).map_or(IconTheme::Default, |bytes| theme_for_bytes(&bytes))
}

#[derive(Default)]
pub struct DataIconThemes {
    themes: HashMap<u64, IconTheme>,
    order: VecDeque<u64>,
}

impl DataIconThemes {
    pub fn key(url: &str) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::hash::DefaultHasher::new();
        url.hash(&mut hasher);
        hasher.finish()
    }

    pub fn get(&self, key: u64) -> Option<IconTheme> {
        self.themes.get(&key).copied()
    }

    pub fn remember(&mut self, key: u64, theme: IconTheme) {
        if let Some(slot) = self.themes.get_mut(&key) {
            *slot = theme;
            return;
        }
        while self.themes.len() >= MAX_DATA_ICON_THEMES {
            let Some(oldest) = self.order.pop_front() else {
                self.themes.clear();
                break;
            };
            self.themes.remove(&oldest);
        }
        self.themes.insert(key, theme);
        self.order.push_back(key);
    }

    pub fn len(&self) -> usize {
        self.themes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.themes.is_empty()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use base64::Engine as _;
    use image::{ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    pub fn png(width: u32, height: u32, paint: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let image = RgbaImage::from_fn(width, height, |x, y| Rgba(paint(x, y)));
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    pub fn data_url(bytes: &[u8]) -> String {
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    }

    #[cfg(unix)]
    #[test]
    fn a_cached_icon_that_is_not_a_regular_file_is_dropped_without_waiting_on_it() {
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let url = "https://site.example/favicon.ico";
        let entry = dir.path().join(disk_name(url));
        let c_entry = std::ffi::CString::new(entry.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c_entry.as_ptr(), 0o600) }, 0);
        let (done, read) = mpsc::channel();
        let folder = dir.path().to_path_buf();
        std::thread::spawn(move || {
            let _ = done.send(read_cached(&folder, url, SystemTime::now()));
        });
        let got = read
            .recv_timeout(Duration::from_secs(5))
            .expect("the read returns without waiting for a writer");
        assert_eq!(got, None);
        assert!(
            std::fs::symlink_metadata(&entry).is_err(),
            "the entry that isn't an icon is removed"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_cached_icon_is_never_read_through_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let url = "https://site.example/favicon.ico";
        let elsewhere = dir.path().join("elsewhere");
        std::fs::write(&elsewhere, format!("{url}\nnot an icon of ours")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, dir.path().join(disk_name(url))).unwrap();
        assert_eq!(read_cached(dir.path(), url, SystemTime::now()), None);
        assert!(elsewhere.exists(), "the file behind the link is left alone");
    }

    #[test]
    fn data_icon_themes_are_remembered_by_url_and_stay_bounded() {
        let mut themes = DataIconThemes::default();
        let red = data_url(&png(16, 16, |_, _| [220, 20, 20, 255]));
        let key = DataIconThemes::key(&red);
        assert_eq!(key, DataIconThemes::key(&red));
        assert_eq!(themes.get(key), None);
        let theme = theme_for_data_url(&red);
        assert!(matches!(theme, IconTheme::Template { .. }));
        themes.remember(key, theme);
        assert_eq!(themes.get(key), Some(theme));
        assert_eq!(
            theme_for_data_url("data:image/png;base64,@@@"),
            IconTheme::Default
        );
        for n in 0..MAX_DATA_ICON_THEMES * 3 {
            themes.remember(
                DataIconThemes::key(&format!("data:{n}")),
                IconTheme::Default,
            );
            assert!(themes.len() <= MAX_DATA_ICON_THEMES);
        }
        themes.remember(key, theme);
        assert_eq!(themes.get(key), Some(theme));
    }

    #[test]
    fn a_flat_glyph_becomes_a_template_and_a_colorful_one_blurs() {
        let flat = png(16, 16, |_, _| [200, 30, 30, 255]);
        match theme_for_bytes(&flat) {
            IconTheme::Template { mean, spread } => {
                assert!(spread < 0.01);
                assert!((mean.r - 200.0 / 255.0).abs() < 0.01);
            }
            other => panic!("expected a template, got {other:?}"),
        }
        let colorful = png(32, 32, |x, _| {
            if x < 16 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            }
        });
        assert!(matches!(theme_for_bytes(&colorful), IconTheme::Blur { .. }));
        let clear = png(8, 8, |_, _| [0, 0, 0, 0]);
        assert_eq!(theme_for_bytes(&clear), IconTheme::Default);
    }

    #[test]
    fn other_containers_decode_too() {
        let image = RgbaImage::from_fn(16, 16, |_, _| Rgba([10, 120, 240, 255]));
        for format in [ImageFormat::WebP, ImageFormat::Ico] {
            let mut bytes = Cursor::new(Vec::new());
            image.write_to(&mut bytes, format).unwrap();
            assert!(
                matches!(theme_for_bytes(bytes.get_ref()), IconTheme::Template { .. }),
                "{format:?} should supply the icon theme"
            );
        }
        let mut bmp = Cursor::new(Vec::new());
        image.write_to(&mut bmp, ImageFormat::Bmp).unwrap();
        assert_eq!(
            decode(bmp.get_ref()).map(|icon| (icon.width, icon.height)),
            Some((16, 16))
        );
        let raw = decode_rgba(2, 1, &[1, 2, 3, 255, 4, 5, 6, 255]).unwrap();
        assert_eq!(raw.width, 2);
        assert!(decode_rgba(2, 2, &[0; 4]).is_none());
        assert!(decode_rgba(0, 0, &[]).is_none());
    }

    #[test]
    fn garbage_svg_and_bombs_fall_back_to_the_default_look() {
        assert_eq!(
            theme_for_bytes(b"\x89PNG\r\n\x1a\nmock"),
            IconTheme::Default
        );
        assert_eq!(
            theme_for_bytes(b"<svg xmlns='http://www.w3.org/2000/svg'/>"),
            IconTheme::Default
        );
        assert_eq!(theme_for_bytes(&[]), IconTheme::Default);
        let large = png(MAX_ICON_SIDE * 2, 4, |_, _| [1, 1, 1, 255]);
        let fitted = decode(&large).expect("a large icon is decoded at the icon size");
        assert_eq!(fitted.width, MAX_ICON_SIDE as usize);
        let huge = png(
            ardia_ui::primitives::web_image::MAX_SOURCE_SIDE + 1,
            1,
            |_, _| [1, 1, 1, 255],
        );
        assert!(
            decode(&huge).is_none(),
            "icons past the source budget aren't decoded"
        );
        assert!(decode(&vec![0u8; MAX_ICON_BYTES + 1]).is_none());
    }

    #[test]
    fn data_urls_decode_without_a_fetch() {
        let flat = png(4, 4, |_, _| [0, 200, 0, 255]);
        let url = data_url(&flat);
        assert_eq!(data_url_bytes(&url).as_deref(), Some(flat.as_slice()));
        assert_eq!(
            data_url_bytes("data:image/png,plain").as_deref(),
            Some(&b"plain"[..])
        );
        assert_eq!(
            data_url_bytes("data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'/%3E")
                .as_deref(),
            Some(&b"<svg xmlns='http://www.w3.org/2000/svg'/>"[..])
        );
        assert_eq!(data_url_bytes("data:image/svg+xml,"), None);
        let escaped_padding = url.replace('=', "%3D");
        assert_eq!(
            data_url_bytes(&escaped_padding).as_deref(),
            Some(flat.as_slice())
        );
        let oversized = format!("data:image/svg+xml,{}", "%20".repeat(MAX_ICON_BYTES + 8));
        assert_eq!(data_url_bytes(&oversized), None);
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'/>";
        let unpadded = base64::engine::general_purpose::STANDARD_NO_PAD.encode(svg);
        assert!(!unpadded.ends_with('='));
        assert_eq!(
            data_url_bytes(&format!("data:image/svg+xml;base64,{unpadded}")).as_deref(),
            Some(&svg[..])
        );
        assert_eq!(
            data_url_bytes("data:image/svg+xml,%+A%3C").as_deref(),
            Some(&b"%+A<"[..])
        );
        let svgz = "data:image/svg+xml;base64,H4sIAAAAAAAC/x2M0QqDMBAEf+WgD/vmXQ1YKUke/JUQbSDWEsWzf28UFgaGYe26T3TM+bs6fLbt92ZW1UZNs5SJWxHhWoD2FHVYDgchoWdXB29DKiFHClX3oPC/URxeoDHl7PCIxoC9vT78CQspAgFrAAAA";
        assert_eq!(data_url_bytes(svgz), None);
        assert_eq!(data_url_bytes("https://x/favicon.ico"), None);
        assert!(is_remote("https://x/favicon.ico") && !is_remote(&url));
        assert!(is_remote("HTTP://x/a.png"));
        assert!(!is_remote("chrome://favicon/x") && !is_remote("file:///etc/passwd"));
        assert!(!is_remote(&format!(
            "https://x/{}",
            "a".repeat(MAX_ICON_URL)
        )));
        assert!(!is_remote("https://x/\n"));
    }

    const WHITE_MARK: &str = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'><circle cx='8' cy='8' r='7' fill='#fff'/></svg>";

    #[test]
    fn remote_bytes_become_images_with_a_theme() {
        let flat = png(16, 16, |_, _| [200, 30, 30, 255]);
        let entry = prepare(&flat).expect("a png icon");
        assert_eq!(entry.image.frame_count(), 1);
        assert!(matches!(entry.theme, IconTheme::Template { .. }));
        let svg = prepare(WHITE_MARK.as_bytes()).expect("an svg icon");
        assert_eq!(svg.image.frame_count(), 1);
        match svg.theme {
            IconTheme::Template { mean, .. } => assert!(mean.r > 0.9 && mean.g > 0.9),
            other => panic!("a flat svg glyph tints as a template, got {other:?}"),
        }
        assert!(prepare(b"<svg xmlns='http://www.w3.org/2000/svg'/>").is_none());
        assert!(prepare(b"<html>not an icon</html>").is_none());
        assert!(prepare(b"\x89PNG\r\n\x1a\nmock").is_none());
        assert!(prepare(&[]).is_none());
        let outside = "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' viewBox='0 0 16 16'><image width='16' height='16' xlink:href='/etc/hosts'/></svg>";
        assert!(
            prepare(outside.as_bytes()).is_none(),
            "svg icons never read files"
        );
    }

    #[test]
    fn the_icon_cache_dedupes_and_backs_off() {
        let now = Instant::now();
        let mut cache = IconCache::default();
        assert_eq!(cache.begin("https://a/i.png", now), IconRequest::Started);
        assert_eq!(cache.begin("https://a/i.png", now), IconRequest::Waiting);
        cache.settle("https://a/i.png", None, now);
        assert_eq!(
            cache.begin("https://a/i.png", now + Duration::from_secs(1)),
            IconRequest::FailedRecently
        );
        assert_eq!(
            cache.begin("https://a/i.png", now + RETRY_FAILED_AFTER),
            IconRequest::Started
        );
        let entry = prepare(&png(4, 4, |_, _| [0, 0, 200, 255])).unwrap();
        cache.settle("https://a/i.png", Some(entry), now);
        assert!(cache.get("https://a/i.png").is_some());
        for n in 0..MAX_CACHED_ICONS {
            let entry = prepare(&png(1, 1, |_, _| [1, 2, 3, 255])).unwrap();
            cache.settle(&format!("https://b/{n}.png"), Some(entry), now);
        }
        assert_eq!(cache.len(), MAX_CACHED_ICONS);
        assert!(
            cache.get("https://a/i.png").is_none(),
            "the oldest icon goes first"
        );
    }

    #[test]
    fn live_refreshes_coalesce_behind_one_fetch_and_keep_the_last_good_image() {
        let mut cache = IconCache::default();
        let profile = ardia_state::ProfileId::default_profile();
        let url = "https://chat.example/icon.png";
        let now = Instant::now();
        cache.settle(url, prepare(WHITE_MARK.as_bytes()), now);
        let image = cache.get(url).unwrap().image.id;
        assert_eq!(
            cache.begin_refresh(&profile, url, now),
            IconRequest::Started
        );
        for _ in 0..3 {
            assert_eq!(
                cache.begin_refresh(&profile, url, now),
                IconRequest::Waiting
            );
        }
        assert_eq!(cache.settle(url, None, now), Some(profile));
        assert_eq!(cache.get(url).unwrap().image.id, image);
    }

    #[test]
    fn a_failed_fetch_allows_one_queued_refresh_before_backoff() {
        let mut cache = IconCache::default();
        let profile = ardia_state::ProfileId::default_profile();
        let url = "https://chat.example/icon.png";
        let now = Instant::now();
        assert_eq!(cache.begin(url, now), IconRequest::Started);
        assert_eq!(
            cache.begin_refresh(&profile, url, now),
            IconRequest::Waiting
        );
        let queued = cache.settle(url, None, now).unwrap();
        assert_eq!(queued, profile);
        assert_eq!(cache.begin_refresh(&queued, url, now), IconRequest::Started);
        assert_eq!(cache.settle(url, None, now), None);
        assert_eq!(
            cache.begin_refresh(&profile, url, now),
            IconRequest::FailedRecently
        );
    }

    #[test]
    fn only_a_settled_icon_moves_the_revision() {
        let now = Instant::now();
        let mut cache = IconCache::default();
        let start = cache.revision();
        cache.begin("https://a/i.png", now);
        cache.settle("https://a/i.png", None, now);
        assert_eq!(cache.revision(), start);
        let entry = prepare(&png(4, 4, |_, _| [0, 0, 200, 255])).unwrap();
        cache.settle("https://a/i.png", Some(entry), now);
        assert_ne!(cache.revision(), start);
    }

    #[test]
    fn icons_round_trip_through_the_disk_cache() {
        let dir = tempfile::tempdir().unwrap();
        let url = "https://icons.example/favicon.png";
        let bytes = png(8, 8, |_, _| [10, 200, 10, 255]);
        let now = SystemTime::now();
        assert!(read_cached(dir.path(), url, now).is_none());
        write_cached(dir.path(), url, &bytes).unwrap();
        assert_eq!(
            read_cached(dir.path(), url, now).as_deref(),
            Some(bytes.as_slice())
        );
        assert!(read_cached(dir.path(), "https://icons.example/other.png", now).is_none());
        assert!(
            read_cached(
                dir.path(),
                url,
                now + DISK_ICON_TTL + Duration::from_secs(60)
            )
            .is_none()
        );
        std::fs::write(dir.path().join(disk_name(url)), b"https://elsewhere/\nxx").unwrap();
        assert!(
            read_cached(dir.path(), url, now).is_none(),
            "a hash collision isn't served"
        );
    }

    #[test]
    fn the_disk_worker_answers_off_the_main_thread() {
        let dir = tempfile::tempdir().unwrap();
        let (sender, results) = mpsc::channel();
        let cache = DiskCache::start(dir.path().to_path_buf(), move |result| {
            let _ = sender.send(result);
        })
        .expect("a worker");
        let url = "https://icons.example/a.png".to_owned();
        let wait = || {
            results
                .recv_timeout(Duration::from_secs(5))
                .expect("an answer")
        };
        assert!(cache.send(DiskJob::Load {
            url: url.clone(),
            profile: "p".into()
        }));
        assert!(matches!(wait(), DiskResult::Miss { profile, .. } if profile == "p"));
        assert!(cache.send(DiskJob::Store {
            url: url.clone(),
            bytes: png(4, 4, |_, _| [9, 9, 9, 255]),
        }));
        assert!(matches!(wait(), DiskResult::Stored { entry: Some(_), .. }));
        assert!(cache.send(DiskJob::Load {
            url,
            profile: "p".into()
        }));
        assert!(matches!(wait(), DiskResult::Hit { .. }));
        assert!(cache.send(DiskJob::Store {
            url: "https://icons.example/bad".into(),
            bytes: b"nope".to_vec(),
        }));
        assert!(matches!(wait(), DiskResult::Stored { entry: None, .. }));
        assert!(
            read_cached(dir.path(), "https://icons.example/bad", SystemTime::now()).is_none(),
            "bytes that don't decode never reach the disk"
        );
    }

    fn decoded_side(entry: &IconEntry) -> (u32, u32) {
        let size = entry.image.size(0);
        (size.width.0 as u32, size.height.0 as u32)
    }

    #[test]
    fn avif_is_told_apart_by_its_ftyp_brands() {
        let avif = include_bytes!("../tests/fixtures/artwork-16x9.avif");
        assert!(is_avif(avif));
        assert_eq!(sniff(avif), None, "gpui has no AVIF format of its own");
        let mut heic = avif.to_vec();
        heic[8..12].copy_from_slice(b"heic");
        let declared = u32::from_be_bytes([heic[0], heic[1], heic[2], heic[3]]) as usize;
        for at in (16..declared.min(heic.len())).step_by(4) {
            heic[at..at + 4].copy_from_slice(b"mif1");
        }
        assert!(!is_avif(&heic));
        assert!(!is_avif(b"short"));
        assert!(!is_avif(&[0u8; 64]));
        let mut huge_box = avif.to_vec();
        huge_box[..4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(
            is_avif(&huge_box),
            "a box size past the end reads what is there"
        );
    }

    #[test]
    fn icons_reach_gpui_only_as_small_static_frames() {
        let outside = "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' viewBox='0 0 16 16'><rect width='16' height='16' fill='#08f'/><image width='16' height='16' xlink:href='file:///etc/hosts'/></svg>";
        let svg = prepare(outside.as_bytes()).expect("the drawable part survives");
        assert_eq!(svg.image.frame_count(), 1);
        assert_eq!(svg.image.as_bytes(0).unwrap().len(), 64 * 64 * 4);
        let (width, height) = decoded_side(&svg);
        assert!(width <= ICON_RASTER_SIDE && height <= ICON_RASTER_SIDE);
        let big = prepare(&png(300, 150, |_, _| [9, 9, 200, 255])).unwrap();
        assert_eq!(big.image.frame_count(), 1);
        assert_eq!(decoded_side(&big), (ICON_RASTER_SIDE, ICON_RASTER_SIDE / 2));
        let mut gif = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif);
            for shade in [10u8, 250] {
                let frame =
                    image::Frame::new(RgbaImage::from_fn(8, 8, |_, _| Rgba([shade, 0, 0, 255])));
                encoder.encode_frame(frame).unwrap();
            }
        }
        let animated = prepare(&gif).expect("the first frame");
        assert_eq!(animated.image.frame_count(), 1);
        assert_eq!(decoded_side(&animated), (8, 8));
    }

    fn age(path: &Path, by: Duration) {
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - by).unwrap();
    }

    #[test]
    fn expired_icons_are_deleted_not_just_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let url = "https://old.example/i.png".to_owned();
        write_cached(dir.path(), &url, &png(4, 4, |_, _| [1, 2, 3, 255])).unwrap();
        let path = dir.path().join(disk_name(&url));
        age(&path, DISK_ICON_TTL + Duration::from_secs(60));
        let result = run_disk_job(
            dir.path(),
            DiskJob::Load {
                url,
                profile: "p".into(),
            },
        );
        assert!(matches!(result, DiskResult::Miss { .. }));
        assert!(!path.exists(), "an expired icon leaves the disk");
    }

    #[test]
    fn the_disk_cache_keeps_to_its_byte_budget() {
        let dir = tempfile::tempdir().unwrap();
        let body = vec![7u8; 1000];
        for n in 0..10 {
            let url = format!("https://many.example/{n}.png");
            write_cached(dir.path(), &url, &body).unwrap();
            age(
                &dir.path().join(disk_name(&url)),
                Duration::from_secs(1000 - n * 10),
            );
        }
        let stray = dir.path().join("note.txt");
        std::fs::write(&stray, b"not an icon").unwrap();
        prune_disk(dir.path(), 4_500, SystemTime::now());
        let left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".icon"))
            .collect();
        let used: u64 = left
            .iter()
            .map(|name| std::fs::metadata(dir.path().join(name)).unwrap().len())
            .sum();
        assert!(used <= 4_500, "{used}");
        assert!(
            left.contains(&disk_name("https://many.example/9.png")),
            "the newest stay"
        );
        assert!(
            !left.contains(&disk_name("https://many.example/0.png")),
            "the oldest go"
        );
        assert!(stray.exists(), "only icon files are touched");
    }

    #[test]
    fn clearing_the_disk_cache_deletes_only_its_own_files() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Favicons");
        assert!(clear_disk(&folder).is_ok(), "a missing folder is clear");
        let icon = disk_name("https://seen.example/i.png");
        write_cached(&folder, "https://seen.example/i.png", b"icon").unwrap();
        let partial = format!("{}.partial", disk_name("https://half.example/i.png"));
        std::fs::write(folder.join(&partial), b"https://half.example/i.png").unwrap();
        let strays = ["note.txt", "mine.icon", "0123456789abcdef.icon.bak"];
        for stray in strays {
            std::fs::write(folder.join(stray), b"not ours").unwrap();
        }
        let nested = folder.join(disk_name("https://folder.example/i.png"));
        std::fs::create_dir(&nested).unwrap();
        clear_disk(&folder).unwrap();
        assert!(!folder.join(icon).exists() && !folder.join(partial).exists());
        assert!(strays.iter().all(|stray| folder.join(stray).exists()));
        assert!(nested.is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn clearing_the_disk_cache_never_follows_links() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let (folder, elsewhere) = (dir.path().join("Favicons"), dir.path().join("elsewhere"));
        let url = "https://linked.example/i.png";
        write_cached(&elsewhere, url, b"icon").unwrap();
        let target = elsewhere.join(disk_name(url));
        std::fs::create_dir(&folder).unwrap();
        let link = folder.join(disk_name(url));
        symlink(&target, &link).unwrap();
        clear_disk(&folder).unwrap();
        assert!(target.exists() && std::fs::symlink_metadata(&link).is_ok());

        let linked_folder = dir.path().join("linked");
        symlink(&elsewhere, &linked_folder).unwrap();
        assert!(clear_disk(&linked_folder).is_err());
        assert!(target.exists(), "a linked folder is refused, not emptied");
    }

    #[test]
    fn pending_icons_and_fetches_are_capped() {
        let now = Instant::now();
        let mut cache = IconCache::default();
        for n in 0..MAX_PENDING_ICONS {
            assert_eq!(
                cache.begin(&format!("https://p/{n}"), now),
                IconRequest::Started
            );
        }
        assert_eq!(cache.begin("https://p/over", now), IconRequest::Busy);
        assert_eq!(
            cache.status("https://p/over", now),
            None,
            "a busy url isn't marked"
        );
        let mut started = 0;
        for n in 0..MAX_ICON_FETCHES + 3 {
            if cache.claim_fetch("p".into(), format!("https://f/{n}")) {
                started += 1;
            }
        }
        assert_eq!(started, MAX_ICON_FETCHES);
        let next = cache.release_fetch().map(|queued| queued.run(|item| item));
        assert_eq!(
            next,
            Some(("p".into(), format!("https://f/{MAX_ICON_FETCHES}")))
        );
        for _ in 0..MAX_ICON_FETCHES + 5 {
            cache.release_fetch();
        }
        assert!(cache.claim_fetch("p".into(), "https://f/again".into()));
    }

    #[test]
    fn only_near_white_flat_icons_count_as_templates() {
        let white = prepare(&png(16, 16, |x, y| {
            if (4..12).contains(&x) && (4..12).contains(&y) {
                [255, 255, 255, 255]
            } else {
                [0, 0, 0, 0]
            }
        }))
        .unwrap();
        assert!(is_white_template(white.theme) && white.template.is_some());
        let near_white = prepare(&png(8, 8, |_, _| [245, 245, 245, 255])).unwrap();
        assert!(near_white.template.is_some(), "luminance above 0.88 counts");
        let off_white = prepare(&png(8, 8, |_, _| [240, 240, 240, 255])).unwrap();
        assert!(
            off_white.template.is_none(),
            "luminance 0.87 stays as drawn"
        );
        let grey = prepare(&png(8, 8, |_, _| [200, 200, 200, 255])).unwrap();
        assert!(grey.template.is_none(), "a grey glyph stays as drawn");
        let red = prepare(&png(8, 8, |_, _| [220, 20, 20, 255])).unwrap();
        assert!(red.template.is_none());
        let colorful = prepare(&png(16, 16, |x, _| {
            if x < 8 {
                [255, 255, 255, 255]
            } else {
                [0, 0, 255, 255]
            }
        }))
        .unwrap();
        assert!(colorful.template.is_none(), "colourful icons blur instead");
    }

    #[test]
    fn near_black_glyphs_with_transparent_backgrounds_get_a_contrast_asset() {
        let outline = prepare(&png(8, 8, |x, _| {
            if x < 4 { [8, 8, 8, 255] } else { [0, 0, 0, 0] }
        }))
        .unwrap();
        assert!(outline.dark_contrast.is_some());
        assert!(outline.template.is_none());
        let solid = prepare(&png(8, 8, |_, _| [8, 8, 8, 255])).unwrap();
        assert!(solid.dark_contrast.is_none());
    }

    #[test]
    fn inking_keeps_the_shape_and_takes_the_colour() {
        let mask = RgbaImage::from_fn(2, 1, |x, _| {
            Rgba(if x == 0 {
                [255, 255, 255, 255]
            } else {
                [250, 250, 250, 128]
            })
        });
        let inked = inked_raster(&mask, [20, 30, 40, 255]);
        assert_eq!(inked.get_pixel(0, 0).0, [20, 30, 40, 255]);
        assert_eq!(inked.get_pixel(1, 0).0, [20, 30, 40, 128]);
        let faint = inked_raster(&mask, [0, 0, 0, 128]);
        assert_eq!(faint.get_pixel(0, 0).0[3], 128);
        assert_eq!(faint.get_pixel(1, 0).0[3], 64);
    }

    #[test]
    fn inked_variants_are_cached_per_colour() {
        let now = Instant::now();
        let mut cache = IconCache::default();
        let url = "https://w.example/icon.png";
        let white = prepare(&png(8, 8, |_, _| [255, 255, 255, 255])).unwrap();
        cache.settle(url, Some(white), now);
        let ink = [10, 10, 10, 255];
        let first = cache.inked(url, ink).unwrap();
        assert!(Arc::ptr_eq(&first, &cache.inked(url, ink).unwrap()));
        assert!(!Arc::ptr_eq(
            &first,
            &cache.inked(url, [200, 0, 0, 255]).unwrap()
        ));
        assert_eq!(&first.as_bytes(0).unwrap()[..4], &[10, 10, 10, 255]);
        let red_url = "https://r.example/icon.png";
        cache.settle(red_url, prepare(&png(8, 8, |_, _| [220, 20, 20, 255])), now);
        assert!(cache.inked(red_url, ink).is_none());
        assert!(cache.inked("https://missing.example/", ink).is_none());
    }

    #[test]
    fn a_failed_icon_evicts_only_the_oldest_failure() {
        let mut cache = IconCache::default();
        let now = Instant::now();
        for index in 0..=MAX_FAILED_ICONS {
            cache.settle(&index.to_string(), None, now);
        }
        assert_eq!(cache.status("0", now), None);
        assert_eq!(cache.status("1", now), Some(IconRequest::FailedRecently));
        assert_eq!(cache.failed.len(), MAX_FAILED_ICONS);
    }

    #[test]
    fn inked_variants_evict_the_least_recently_used_past_the_cap() {
        let now = Instant::now();
        let mut cache = IconCache::default();
        let url = "https://w.example/icon.png";
        let white = prepare(&png(8, 8, |_, _| [255, 255, 255, 255])).unwrap();
        cache.settle(url, Some(white), now);
        let ink = |n: usize| [(n % 256) as u8, (n / 256) as u8, 7, 255];
        let kept = cache.inked(url, ink(0)).unwrap();
        for n in 1..MAX_INKED_ICONS {
            cache.inked(url, ink(n)).unwrap();
        }
        assert_eq!(cache.inked.len(), MAX_INKED_ICONS);
        assert!(Arc::ptr_eq(&kept, &cache.inked(url, ink(0)).unwrap()));
        let oldest = cache.inked(url, ink(1)).unwrap();
        for n in MAX_INKED_ICONS..MAX_INKED_ICONS * 3 {
            cache.inked(url, ink(n)).unwrap();
            cache.inked(url, ink(0)).unwrap();
            assert!(cache.inked.len() <= MAX_INKED_ICONS);
        }
        assert_eq!(cache.inked.len(), MAX_INKED_ICONS);
        assert!(Arc::ptr_eq(&kept, &cache.inked(url, ink(0)).unwrap()));
        assert!(!cache.inked.contains_key(&(Arc::from(url), ink(1))));
        assert!(!Arc::ptr_eq(&oldest, &cache.inked(url, ink(1)).unwrap()));
        assert_eq!(cache.ready.get(url).unwrap().colors.len(), MAX_INKED_ICONS);
        cache.remove_ready(url);
        assert!(cache.inked.is_empty());
    }

    #[test]
    fn downscaling_keeps_edges_free_of_dark_fringes() {
        let big = RgbaImage::from_fn(144, 144, |x, y| {
            let inside = (24..120).contains(&x) && (40..104).contains(&y);
            if inside {
                Rgba([234, 51, 35, 255])
            } else {
                Rgba([0, 0, 0, 0])
            }
        });
        let small = downscaled(&big, 32, 32);
        assert_eq!(small.dimensions(), (32, 32));
        for pixel in small.pixels() {
            let [r, g, b, a] = pixel.0;
            if a >= 16 {
                assert!(r >= 220, "a dark fringe crept in: {:?}", pixel.0);
                assert!(g <= 70 && b <= 55, "{:?}", pixel.0);
            }
        }
        assert_eq!(small.get_pixel(0, 0).0[3], 0);
        assert_eq!(small.get_pixel(16, 16).0, [234, 51, 35, 255]);
    }

    #[test]
    fn svg_data_urls_classify_from_their_raster() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect width="16" height="32" fill="#ff0000"/><rect x="16" width="16" height="32" fill="#0000ff"/></svg>"##;
        let url = format!(
            "data:image/svg+xml;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(svg.as_bytes())
        );
        assert!(matches!(theme_for_data_url(&url), IconTheme::Blur { .. }));
        let flat = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect width="32" height="32" fill="#dc1414"/></svg>"##;
        let flat_url = format!(
            "data:image/svg+xml;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(flat.as_bytes())
        );
        assert!(matches!(
            theme_for_data_url(&flat_url),
            IconTheme::Template { .. }
        ));
    }

    #[test]
    fn data_icon_themes_evicts_oldest_without_clearing_the_cache() {
        let mut cache = DataIconThemes::default();
        for key in 0..MAX_DATA_ICON_THEMES as u64 {
            cache.remember(key, IconTheme::Default);
        }
        cache.remember(MAX_DATA_ICON_THEMES as u64, IconTheme::Default);
        assert_eq!(cache.len(), MAX_DATA_ICON_THEMES);
        assert_eq!(cache.get(0), None);
        assert_eq!(cache.get(1), Some(IconTheme::Default));
        assert_eq!(
            cache.get(MAX_DATA_ICON_THEMES as u64),
            Some(IconTheme::Default)
        );
    }

    #[test]
    fn red_and_blue_icons_keep_their_channels_and_tone() {
        for rgba in [[255, 0, 0, 255], [0, 0, 255, 255]] {
            let entry = prepare(&png(8, 8, |_, _| rgba)).unwrap();
            let expected = [rgba[2], rgba[1], rgba[0], rgba[3]];
            assert_eq!(entry.image.as_bytes(0).unwrap(), expected.repeat(64));
            let raster = RgbaImage::from_pixel(8, 8, Rgba(rgba));
            assert_eq!(
                ardia_ui::primitives::favicon::favicon_tone(&entry.image),
                ardia_ui::primitives::favicon::tone_of_raster(&raster)
            );
            assert_eq!(
                ink_image(&raster, rgba).as_bytes(0).unwrap(),
                expected.repeat(64)
            );
        }
    }

    #[test]
    fn disk_cache_defers_initial_prune_behind_boot_loads() {
        let dir = tempfile::tempdir().unwrap();
        let fresh_url = "https://fresh.example/icon.png".to_owned();
        let expired_url = "https://expired.example/icon.png".to_owned();
        write_cached(
            dir.path(),
            &fresh_url,
            &png(16, 16, |_, _| [5, 180, 5, 255]),
        )
        .unwrap();
        write_cached(
            dir.path(),
            &expired_url,
            &png(16, 16, |_, _| [180, 5, 5, 255]),
        )
        .unwrap();
        let expired_path = dir.path().join(disk_name(&expired_url));
        age(&expired_path, DISK_ICON_TTL + Duration::from_secs(60));

        let now_ms = Arc::new(AtomicU64::new(0));
        let clock = Arc::clone(&now_ms);
        let (scheduled_tx, scheduled_rx) = mpsc::channel::<(Duration, PruneTask)>();
        let scheduled_tx = parking_lot::Mutex::new(scheduled_tx);
        let driver = PruneSchedule {
            elapsed_ms: Arc::new(move || clock.load(Ordering::Relaxed)),
            schedule: Arc::new(move |delay, work| {
                let _ = scheduled_tx.lock().send((delay, work));
            }),
        };

        let (sender, results) = mpsc::channel();
        let cache = DiskCache::start_with_prune_idle(
            dir.path().to_path_buf(),
            Duration::from_millis(80),
            driver,
            move |result| {
                let _ = sender.send(result);
            },
        )
        .expect("worker");
        let (initial_delay, first_timer) = scheduled_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("initial prune scheduled");
        assert_eq!(initial_delay, Duration::from_millis(80));

        now_ms.store(50, Ordering::Relaxed);
        assert!(cache.send(DiskJob::Load {
            url: fresh_url.clone(),
            profile: "p".into(),
        }));
        assert!(matches!(
            results
                .recv_timeout(Duration::from_secs(2))
                .expect("boot load answer"),
            DiskResult::Hit { .. }
        ));
        assert!(
            expired_path.exists(),
            "boot loads must complete before the deferred initial disk prune runs"
        );

        now_ms.store(80, Ordering::Relaxed);
        first_timer();
        let (rescheduled_delay, second_timer) = scheduled_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("active boot load must reschedule initial prune");
        assert_eq!(rescheduled_delay, Duration::from_millis(50));
        assert!(
            expired_path.exists(),
            "rescheduled initial prune must not delete expired icons before idle window elapses"
        );

        now_ms.store(130, Ordering::Relaxed);
        second_timer();
        assert!(cache.send(DiskJob::Load {
            url: fresh_url,
            profile: "p".into(),
        }));
        assert!(matches!(
            results
                .recv_timeout(Duration::from_secs(2))
                .expect("post-prune fence answer"),
            DiskResult::Hit { .. }
        ));
        assert!(
            !expired_path.exists(),
            "expired disk icons must be pruned once the worker goes idle"
        );
    }

    #[test]
    #[ignore = "@mantrakp04 until 2027-02-28: opt-in favicon timing measurement, #9472"]
    fn favicon_perf() {
        use ardia_ui::primitives::favicon::{decode_data_uri, white_glyph_image};
        use std::hint::black_box;
        let mut pngs = Vec::new();
        let mut svgs = Vec::new();
        let mut rasters = Vec::new();
        let mut icons = Vec::new();
        let mut inputs = Vec::new();
        for i in 0..200u8 {
            let mask = image::RgbaImage::from_fn(32, 32, |x, y| {
                image::Rgba([
                    i,
                    32,
                    220,
                    if x.abs_diff(16) + y.abs_diff(16) < 15 {
                        255
                    } else {
                        0
                    },
                ])
            });
            let mut png = std::io::Cursor::new(Vec::new());
            mask.write_to(&mut png, image::ImageFormat::Png).unwrap();
            let svg = format!(
                "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'><circle cx='16' cy='16' r='15' fill='#{i:02x}20dc'/></svg>"
            );
            let uri = format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(png.get_ref())
            );
            icons.push(decode_data_uri(&uri).unwrap());
            inputs.push(if i % 2 == 0 {
                svg.as_bytes().to_vec()
            } else {
                png.into_inner()
            });
            pngs.push(uri);
            svgs.push(format!("data:image/svg+xml,{svg}"));
            rasters.push(mask);
        }
        let measure = |name: &str, mut job: Box<dyn FnMut(usize) + '_>| {
            let start = Instant::now();
            for i in 0..200 {
                job(i);
            }
            println!(
                "PERF\t{name}\t200\t{:.1}",
                start.elapsed().as_secs_f64() * 1e6
            );
        };
        measure(
            "prepare",
            Box::new(|i| {
                black_box(prepare(&inputs[i]).unwrap());
            }),
        );
        measure(
            "png",
            Box::new(|i| {
                black_box(decode_data_uri(&pngs[i]).unwrap());
            }),
        );
        measure(
            "svg",
            Box::new(|i| {
                black_box(decode_data_uri(&svgs[i]).unwrap());
            }),
        );
        measure(
            "ink",
            Box::new(|i| {
                black_box(ink_image(&rasters[i], [7, 40, 180, 230]));
            }),
        );
        measure(
            "glyph",
            Box::new(|i| {
                black_box(white_glyph_image(&icons[i]).unwrap());
            }),
        );
    }

    #[test]
    fn trim_cold_preserves_retained_page_icon_templates_and_evicts_stale_ones() {
        let now = Instant::now();
        let white_png = png(8, 8, |_, _| [255, 255, 255, 255]);
        let active_entry = prepare(&white_png).expect("template favicon");
        let cold_entry = prepare(&white_png).expect("template favicon");
        let literal_entry = prepare(&white_png).expect("template favicon");

        let mut cache = IconCache::default();
        let kept_page_key = "default|https://active.example/";
        let cold_page_key = "default|https://cold.example/";
        let kept_inked_key = format!("page|{kept_page_key}");
        let cold_inked_key = format!("page|{cold_page_key}");
        let literal_url = "https://active.example/favicon.svg";

        cache.settle(&kept_inked_key, Some(active_entry), now);
        cache.settle(&cold_inked_key, Some(cold_entry), now);
        cache.settle(literal_url, Some(literal_entry), now);

        let color = [20, 40, 200, 255];
        assert!(cache.inked(&kept_inked_key, color).is_some());
        assert!(cache.inked(&cold_inked_key, color).is_some());

        let active_urls: HashSet<&str> = HashSet::from([literal_url]);
        let retained_page_icons: HashSet<&str> = HashSet::from([kept_page_key]);
        cache.trim_cold(&active_urls, |page_key| {
            retained_page_icons.contains(page_key)
        });

        assert!(cache.get(literal_url).is_some());
        assert!(cache.get(&kept_inked_key).is_some());
        assert!(cache.inked(&kept_inked_key, color).is_some());
        assert!(cache.get(&cold_inked_key).is_none());
        assert!(cache.inked(&cold_inked_key, color).is_none());
    }
}
