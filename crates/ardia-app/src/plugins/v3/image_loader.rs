mod file;

use file::load_bounded_file_bytes;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_shell::materialize::{ImageKind, ImageLoader, MAX_LOCAL_IMAGE_BYTES};
use futures::channel::{mpsc, oneshot};
use futures::{AsyncReadExt as _, StreamExt as _};
use gpui::{
    App, Asset, Global, Image, ImageCacheError, ImageFormat, ImageSource, RenderImage, SharedUri,
    SvgRenderer, Window,
};
use http_client::AsyncBody;
use parking_lot::Mutex;

use super::host::PluginCtx;
use crate::shell::{ImageFetchLimiter, MAX_GPUI_IMAGE_BYTES, check_decoded_image_dimensions};

pub const MAX_PLUGIN_IMAGE_DECODED_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_PLUGIN_IMAGE_SVG_BYTES: usize = 1024 * 1024;
pub const MAX_CONCURRENT_FILE_IMAGE_LOADS: usize = 16;
pub const MAX_CACHED_IMAGES_PER_OWNER: usize = 512;
pub const MIN_IMAGE_EVICT_AGE: Duration = Duration::from_secs(2);

#[derive(Default)]
struct BudgetState {
    used: u64,
    by_token: HashMap<u64, u64>,
    by_key: HashMap<PluginImageKey, u64>,
}

impl BudgetState {
    fn reserve(&mut self, limit: u64, token: u64, bytes: u64) -> anyhow::Result<()> {
        if bytes == 0 {
            return Ok(());
        }
        let next = self
            .used
            .checked_add(bytes)
            .filter(|total| *total <= limit)
            .ok_or_else(|| anyhow::anyhow!("plugin image memory budget exceeded"))?;
        self.used = next;
        *self.by_token.entry(token).or_insert(0) += bytes;
        Ok(())
    }

    fn release(&mut self, token: u64, bytes: u64) {
        if bytes == 0 {
            return;
        }
        let drop_amount = if let Some(entry) = self.by_token.get_mut(&token) {
            let drop_amount = (*entry).min(bytes);
            *entry -= drop_amount;
            let empty = *entry == 0;
            if empty {
                self.by_token.remove(&token);
            }
            drop_amount
        } else {
            0
        };
        self.used = self.used.saturating_sub(drop_amount);
    }

    fn release_key(&mut self, key: &PluginImageKey) {
        if let Some(bytes) = self.by_key.remove(key) {
            self.release(key.runtime_token(), bytes);
        }
    }
}

pub(crate) struct PluginImageBudget {
    limit: u64,
    state: Mutex<BudgetState>,
}

pub(crate) struct BudgetLease {
    budget: Arc<PluginImageBudget>,
    token: u64,
    reserved: u64,
    committed: bool,
}

impl Drop for BudgetLease {
    fn drop(&mut self) {
        if !self.committed && self.reserved > 0 {
            self.budget.release_for_token(self.token, self.reserved);
        }
    }
}

impl BudgetLease {
    fn adjust(&mut self, actual: u64) -> anyhow::Result<()> {
        if actual > self.reserved {
            let extra = actual - self.reserved;
            self.budget.reserve_raw(self.token, extra)?;
            self.reserved = actual;
        } else if actual < self.reserved {
            self.budget
                .release_for_token(self.token, self.reserved - actual);
            self.reserved = actual;
        }
        Ok(())
    }

    fn commit(mut self, key: Option<PluginImageKey>) {
        if let Some(key) = key
            && self.reserved > 0
        {
            self.budget.record_key(key, self.reserved);
        }
        self.committed = true;
    }
}

impl PluginImageBudget {
    pub(crate) fn new(limit: u64) -> Arc<Self> {
        Arc::new(Self {
            limit,
            state: Mutex::new(BudgetState::default()),
        })
    }

    fn reserve_raw(&self, token: u64, bytes: u64) -> anyhow::Result<()> {
        self.state.lock().reserve(self.limit, token, bytes)
    }

    fn release_for_token(&self, token: u64, bytes: u64) {
        self.state.lock().release(token, bytes);
    }

    fn record_key(&self, key: PluginImageKey, bytes: u64) {
        let mut state = self.state.lock();
        *state.by_key.entry(key).or_insert(0) += bytes;
    }

    pub(crate) fn release_key(&self, key: &PluginImageKey) {
        self.state.lock().release_key(key);
    }

    pub(crate) fn release_token(&self, token: u64) {
        let mut state = self.state.lock();
        state.by_key.retain(|key, _| key.runtime_token() != token);
        if let Some(amount) = state.by_token.remove(&token) {
            state.used = state.used.saturating_sub(amount);
        }
    }

    pub(crate) fn try_reserve(
        self: &Arc<Self>,
        token: u64,
        bytes: u64,
    ) -> anyhow::Result<BudgetLease> {
        self.reserve_raw(token, bytes)?;
        Ok(BudgetLease {
            budget: Arc::clone(self),
            token,
            reserved: bytes,
            committed: false,
        })
    }

    #[cfg(test)]
    fn used(&self) -> u64 {
        self.state.lock().used
    }
}

struct PluginImageContext {
    owner: String,
    budget: Arc<PluginImageBudget>,
    file_limiter: Arc<ImageFetchLimiter>,
}

#[derive(Clone)]
enum PluginImageRequest {
    File(PathBuf),
    Uri(SharedUri),
    Inline(Arc<Image>),
    InlineKey(u64),
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum PluginImageKey {
    File(u64, PathBuf),
    Uri(u64, SharedUri),
    Inline(u64, u64),
}

impl PluginImageKey {
    fn runtime_token(&self) -> u64 {
        match self {
            PluginImageKey::File(token, _)
            | PluginImageKey::Uri(token, _)
            | PluginImageKey::Inline(token, _) => *token,
        }
    }
}

#[derive(Clone)]
struct PluginImageSource {
    runtime_token: u64,
    request: PluginImageRequest,
    context: Arc<PluginImageContext>,
}

impl PluginImageSource {
    fn key(&self) -> PluginImageKey {
        match &self.request {
            PluginImageRequest::File(path) => {
                PluginImageKey::File(self.runtime_token, path.clone())
            }
            PluginImageRequest::Uri(uri) => PluginImageKey::Uri(self.runtime_token, uri.clone()),
            PluginImageRequest::Inline(image) => {
                PluginImageKey::Inline(self.runtime_token, image.id())
            }
            PluginImageRequest::InlineKey(id) => PluginImageKey::Inline(self.runtime_token, *id),
        }
    }

    fn removal_handle(&self) -> Self {
        let request = match &self.request {
            PluginImageRequest::Inline(image) => PluginImageRequest::InlineKey(image.id()),
            other => other.clone(),
        };
        Self {
            runtime_token: self.runtime_token,
            request,
            context: Arc::clone(&self.context),
        }
    }
}

impl PartialEq for PluginImageSource {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for PluginImageSource {}

impl Hash for PluginImageSource {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key().hash(state);
    }
}

struct CachedEntry {
    seq: u64,
    last_used: Instant,
    handle: PluginImageSource,
}

enum RecordOutcome {
    Accepted(Vec<PluginImageSource>),
    Full,
}

#[derive(Default)]
struct OwnerImageCache {
    next_seq: u64,
    order: BTreeMap<u64, PluginImageKey>,
    entries: HashMap<PluginImageKey, CachedEntry>,
}

impl OwnerImageCache {
    fn record(
        &mut self,
        source: &PluginImageSource,
        cap: usize,
        now: Instant,
        min_age: Duration,
    ) -> RecordOutcome {
        let key = source.key();
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        if let Some(entry) = self.entries.get_mut(&key) {
            self.order.remove(&entry.seq);
            entry.seq = seq;
            entry.last_used = now;
            self.order.insert(seq, key);
            return RecordOutcome::Accepted(Vec::new());
        }
        let mut evicted = Vec::new();
        while self.entries.len() >= cap {
            let oldest_stale = self
                .order
                .first_key_value()
                .and_then(|(_, oldest_key)| self.entries.get(oldest_key))
                .is_some_and(|entry| now.saturating_duration_since(entry.last_used) >= min_age);
            if !oldest_stale {
                return RecordOutcome::Full;
            }
            let Some((_, oldest_key)) = self.order.pop_first() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest_key) {
                evicted.push(removed.handle);
            }
        }
        self.order.insert(seq, key.clone());
        self.entries.insert(
            key,
            CachedEntry {
                seq,
                last_used: now,
                handle: source.removal_handle(),
            },
        );
        RecordOutcome::Accepted(evicted)
    }

    fn make_room(
        &mut self,
        lease: &mut BudgetLease,
        bytes: u64,
    ) -> anyhow::Result<Vec<PluginImageSource>> {
        if bytes > lease.budget.limit {
            anyhow::bail!("plugin image memory budget exceeded");
        }
        let mut state = lease.budget.state.lock();
        let mut needed = state
            .used
            .saturating_sub(lease.reserved)
            .saturating_sub(lease.budget.limit - bytes);
        let mut victims = Vec::new();
        for (seq, key) in &self.order {
            if needed == 0 {
                break;
            }
            if let Some(cost) = state.by_key.get(key) {
                victims.push((*seq, key.clone()));
                needed = needed.saturating_sub(*cost);
            }
        }
        if needed > 0 {
            anyhow::bail!("plugin image memory budget exceeded");
        }
        let evicted = victims
            .into_iter()
            .filter_map(|(seq, key)| {
                self.order.remove(&seq);
                state.release_key(&key);
                self.entries.remove(&key).map(|entry| entry.handle)
            })
            .collect();
        state.reserve(lease.budget.limit, lease.token, bytes - lease.reserved)?;
        lease.reserved = bytes;
        Ok(evicted)
    }

    fn drain_sources(self) -> Vec<PluginImageSource> {
        self.entries
            .into_values()
            .map(|entry| entry.handle)
            .collect()
    }
}

#[derive(Default)]
struct CachedPluginImages {
    by_owner: HashMap<String, OwnerImageCache>,
}

impl Global for CachedPluginImages {}

impl CachedPluginImages {
    fn register(&mut self, owner: &str, source: &PluginImageSource, now: Instant) -> RecordOutcome {
        self.by_owner.entry(owner.to_owned()).or_default().record(
            source,
            MAX_CACHED_IMAGES_PER_OWNER,
            now,
            MIN_IMAGE_EVICT_AGE,
        )
    }
}

pub(super) fn release_owner_assets(owner: &str, cx: &mut App) {
    if !cx.has_global::<CachedPluginImages>() {
        return;
    }
    let Some(cache) = cx.global_mut::<CachedPluginImages>().by_owner.remove(owner) else {
        return;
    };
    let mut released_tokens: HashSet<(usize, u64)> = HashSet::new();
    for source in cache.drain_sources() {
        drop_asset(cx, None, &source);
        let ptr = Arc::as_ptr(&source.context.budget) as usize;
        if released_tokens.insert((ptr, source.runtime_token)) {
            source.context.budget.release_token(source.runtime_token);
        }
    }
}

fn drop_asset(cx: &mut App, window: Option<&mut Window>, source: &PluginImageSource) {
    if let Some(Ok(render)) = cx.take_asset::<PluginImageAsset>(source) {
        cx.drop_image(render, window);
    }
}

struct Resize {
    lease: BudgetLease,
    bytes: u64,
    reply: oneshot::Sender<anyhow::Result<BudgetLease>>,
}

impl BudgetLease {
    async fn resize(
        mut self,
        bytes: u64,
        pressure: &mpsc::UnboundedSender<Resize>,
    ) -> anyhow::Result<Self> {
        if bytes > self.budget.limit {
            anyhow::bail!("plugin image memory budget exceeded");
        }
        if self.adjust(bytes).is_ok() {
            return Ok(self);
        }
        let (reply, result) = oneshot::channel();
        pressure
            .unbounded_send(Resize {
                lease: self,
                bytes,
                reply,
            })
            .map_err(|_| anyhow::anyhow!("plugin image cache closed"))?;
        result.await?
    }
}

#[derive(Clone)]
enum PluginImageAsset {}

impl Asset for PluginImageAsset {
    type Source = PluginImageSource;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(
        source: Self::Source,
        cx: &mut App,
    ) -> impl std::future::Future<Output = Self::Output> + Send + 'static {
        let client = cx.http_client();
        let svg_renderer = cx.svg_renderer();
        let token = source.runtime_token;
        let key = source.key();
        let owner = source.context.owner.clone();
        let (pressure, mut requests) = mpsc::unbounded::<Resize>();
        crate::counted::spawn_in_app(cx, async move |cx| {
            while let Some(mut request) = requests.next().await {
                if request.reply.is_canceled() {
                    continue;
                }
                cx.update(|cx| {
                    let Some(cache) = cx
                        .default_global::<CachedPluginImages>()
                        .by_owner
                        .get_mut(&owner)
                    else {
                        return;
                    };
                    let result =
                        cache
                            .make_room(&mut request.lease, request.bytes)
                            .map(|evicted| {
                                for old in evicted {
                                    drop_asset(cx, None, &old);
                                }
                                request.lease
                            });
                    let _ = request.reply.send(result);
                });
            }
        })
        .detach();
        async move {
            let bytes = match source.request {
                PluginImageRequest::File(path) => {
                    let _slot = source.context.file_limiter.acquire().await;
                    load_bounded_file_bytes(&path, MAX_LOCAL_IMAGE_BYTES)
                        .map_err(|error| ImageCacheError::Other(Arc::new(error)))?
                }
                PluginImageRequest::Uri(uri) => {
                    let mut response = client
                        .get(uri.as_ref(), AsyncBody::empty(), true)
                        .await
                        .map_err(|error| ImageCacheError::Other(Arc::new(error)))?;
                    let mut body = Vec::new();
                    response
                        .body_mut()
                        .take(MAX_GPUI_IMAGE_BYTES.saturating_add(1) as u64)
                        .read_to_end(&mut body)
                        .await
                        .map_err(|error| ImageCacheError::Io(Arc::new(error)))?;
                    if body.len() > MAX_GPUI_IMAGE_BYTES {
                        return Err(ImageCacheError::Other(Arc::new(anyhow::anyhow!(
                            "image response exceeds byte limit"
                        ))));
                    }
                    if !response.status().is_success() {
                        let text = String::from_utf8_lossy(&body);
                        let first_line = text.lines().next().unwrap_or("").trim_end().to_owned();
                        return Err(ImageCacheError::BadStatus {
                            uri,
                            status: response.status(),
                            body: first_line,
                        });
                    }
                    body
                }
                PluginImageRequest::Inline(image) => image.bytes().to_vec(),
                PluginImageRequest::InlineKey(_) => {
                    return Err(ImageCacheError::Other(Arc::new(anyhow::anyhow!(
                        "inline image data unavailable"
                    ))));
                }
            };
            decode_bounded_image(
                bytes,
                svg_renderer,
                &source.context.budget,
                token,
                key,
                pressure,
            )
            .await
            .map_err(|error| ImageCacheError::Other(Arc::new(error)))
        }
    }
}

fn map_image_format(format: image::ImageFormat) -> anyhow::Result<ImageFormat> {
    match format {
        image::ImageFormat::Png => Ok(ImageFormat::Png),
        image::ImageFormat::Jpeg => Ok(ImageFormat::Jpeg),
        image::ImageFormat::Gif => Ok(ImageFormat::Gif),
        image::ImageFormat::WebP => Ok(ImageFormat::Webp),
        image::ImageFormat::Bmp => Ok(ImageFormat::Bmp),
        image::ImageFormat::Ico => Ok(ImageFormat::Ico),
        image::ImageFormat::Tiff => Ok(ImageFormat::Tiff),
        image::ImageFormat::Pnm => Ok(ImageFormat::Pnm),
        other => anyhow::bail!("unsupported image format {other:?}"),
    }
}

fn render_image_bytes(render: &RenderImage) -> u64 {
    (0..render.frame_count())
        .filter_map(|index| render.as_bytes(index))
        .map(|frame| frame.len() as u64)
        .sum()
}

async fn decode_bounded_image(
    bytes: Vec<u8>,
    svg_renderer: SvgRenderer,
    budget: &Arc<PluginImageBudget>,
    token: u64,
    key: PluginImageKey,
    pressure: mpsc::UnboundedSender<Resize>,
) -> anyhow::Result<Arc<RenderImage>> {
    let (format, estimated) = if let Ok(format) = image::guess_format(&bytes) {
        (
            map_image_format(format)?,
            check_decoded_image_dimensions(&bytes)?,
        )
    } else {
        if bytes.len() > MAX_PLUGIN_IMAGE_SVG_BYTES {
            anyhow::bail!("svg image exceeds byte limit");
        }
        (ImageFormat::Svg, bytes.len() as u64)
    };
    let lease = budget
        .try_reserve(token, 0)?
        .resize(estimated, &pressure)
        .await?;
    let render = Image::from_bytes(format, bytes).to_image_data(svg_renderer)?;
    let actual = render_image_bytes(&render);
    lease.resize(actual, &pressure).await?.commit(Some(key));
    Ok(render)
}

fn custom_source(source: PluginImageSource) -> ImageSource {
    ImageSource::Custom(Arc::new(move |window: &mut Window, cx: &mut App| match cx
        .default_global::<CachedPluginImages>()
        .register(&source.context.owner, &source, Instant::now())
    {
        RecordOutcome::Accepted(evicted) => {
            for old in evicted {
                drop_asset(cx, Some(window), &old);
                old.context.budget.release_key(&old.key());
            }
            window.use_asset::<PluginImageAsset>(&source, cx)
        }
        RecordOutcome::Full => Some(Err(ImageCacheError::Other(Arc::new(anyhow::anyhow!(
            "plugin image cache limit reached"
        ))))),
    }))
}

pub(super) fn plugin_image_loader(
    ctx: &PluginCtx,
    budget: Arc<PluginImageBudget>,
    file_limiter: Arc<ImageFetchLimiter>,
) -> ImageLoader {
    let runtime_token = ctx.runtime_token;
    let context = Arc::new(PluginImageContext {
        owner: ctx.owner(),
        budget,
        file_limiter,
    });
    Arc::new(move |kind| match kind {
        ImageKind::Asset(asset) => Some(ImageSource::from(asset)),
        ImageKind::Inline(image) => Some(custom_source(PluginImageSource {
            runtime_token,
            request: PluginImageRequest::Inline(image),
            context: Arc::clone(&context),
        })),
        ImageKind::Uri(uri) => {
            let parsed = url::Url::parse(uri.as_ref()).ok()?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return None;
            }
            Some(custom_source(PluginImageSource {
                runtime_token,
                request: PluginImageRequest::Uri(uri),
                context: Arc::clone(&context),
            }))
        }
        ImageKind::File(path) => Some(custom_source(PluginImageSource {
            runtime_token,
            request: PluginImageRequest::File(path),
            context: Arc::clone(&context),
        })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbaImage::new(width, height)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[gpui::test]
    fn decoded_tiles_evict_the_least_recently_used_render_and_refund_bytes(
        cx: &mut gpui::TestAppContext,
    ) {
        let tile = 320 * 320 * 4;
        let budget = PluginImageBudget::new(2 * tile);
        let context = Arc::new(PluginImageContext {
            owner: "reader".into(),
            budget: Arc::clone(&budget),
            file_limiter: ImageFetchLimiter::new(1),
        });
        let start = Instant::now();
        let load = |index: u8, side| {
            let mut png = sample_png(side, side);
            png.push(index);
            let source = PluginImageSource {
                runtime_token: 1,
                request: PluginImageRequest::Inline(Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    png,
                ))),
                context: Arc::clone(&context),
            };
            cx.update(|cx| {
                let cache = cx.default_global::<CachedPluginImages>();
                assert!(matches!(
                    cache.register("reader", &source, start),
                    RecordOutcome::Accepted(_)
                ));
                cx.fetch_asset::<PluginImageAsset>(&source);
            });
            cx.run_until_parked();
            cx.update(|cx| cx.fetch_asset::<PluginImageAsset>(&source))
                .unwrap()
        };
        let first = Arc::downgrade(&load(1, 320).unwrap());
        let second = Arc::downgrade(&load(2, 320).unwrap());
        assert!(Arc::ptr_eq(
            &load(1, 320).unwrap(),
            &first.upgrade().unwrap()
        ));
        load(3, 320).unwrap();
        assert!(second.upgrade().is_none());
        assert!(first.upgrade().is_some());
        assert!(load(4, 512).is_err());
        assert_eq!(budget.used(), 2 * tile);
        assert!(first.upgrade().is_some());
        for index in 5..25 {
            load(index, 320).unwrap();
            assert_eq!(budget.used(), 2 * tile);
        }
        assert!(first.upgrade().is_none());
        cx.update(|cx| release_owner_assets("reader", cx));
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn bounded_file_loader_enforces_regular_file_and_byte_cap() {
        let dir = tempfile::tempdir().unwrap();
        let allowed_dir = dir.path().join("pictures");
        std::fs::create_dir_all(&allowed_dir).unwrap();
        let png = sample_png(8, 8);
        let ok_file = allowed_dir.join("ok.png");
        std::fs::write(&ok_file, &png).unwrap();
        let big_file = allowed_dir.join("big.bin");
        std::fs::write(&big_file, vec![0u8; 256]).unwrap();

        let loaded = load_bounded_file_bytes(&ok_file, 4096).unwrap();
        assert_eq!(loaded, png);
        assert!(load_bounded_file_bytes(&big_file, 128).is_err());
        assert!(load_bounded_file_bytes(&allowed_dir, 4096).is_err());
    }

    #[test]
    fn plugin_image_budget_caps_total_decoded_bytes_and_releases_per_token() {
        let budget = PluginImageBudget::new(2048);
        let first_key = PluginImageKey::Inline(1, 10);
        let first = budget.try_reserve(1, 1024).unwrap();
        first.commit(Some(first_key.clone()));
        assert_eq!(budget.used(), 1024);
        {
            let _uncommitted = budget.try_reserve(1, 1024).unwrap();
            assert_eq!(budget.used(), 2048);
            assert!(budget.try_reserve(2, 1).is_err());
        }
        assert_eq!(budget.used(), 1024);

        let mut resizable = budget.try_reserve(2, 512).unwrap();
        resizable.adjust(256).unwrap();
        resizable.commit(Some(PluginImageKey::Inline(2, 20)));
        assert_eq!(budget.used(), 1280);
        assert!(budget.try_reserve(2, 1024).is_err());

        budget.release_key(&first_key);
        assert_eq!(budget.used(), 256);
        budget.release_token(2);
        assert_eq!(budget.used(), 0);
        assert!(budget.try_reserve(2, 2048).is_ok());
    }

    #[test]
    fn owner_image_cache_drops_inline_bytes_and_evicts_oldest_over_cap() {
        let budget = PluginImageBudget::new(4096);
        let context = Arc::new(PluginImageContext {
            owner: "test".into(),
            budget,
            file_limiter: ImageFetchLimiter::new(1),
        });
        let img1 = Arc::new(Image::from_bytes(ImageFormat::Png, sample_png(4, 4)));
        let img2 = Arc::new(Image::from_bytes(ImageFormat::Png, sample_png(5, 5)));
        let img3 = Arc::new(Image::from_bytes(ImageFormat::Png, sample_png(6, 6)));
        let src1 = PluginImageSource {
            runtime_token: 1,
            request: PluginImageRequest::Inline(Arc::clone(&img1)),
            context: Arc::clone(&context),
        };
        let src2 = PluginImageSource {
            runtime_token: 1,
            request: PluginImageRequest::Inline(Arc::clone(&img2)),
            context: Arc::clone(&context),
        };
        let src3 = PluginImageSource {
            runtime_token: 1,
            request: PluginImageRequest::Inline(Arc::clone(&img3)),
            context: Arc::clone(&context),
        };

        let t0 = Instant::now();
        let min_age = Duration::from_secs(2);
        let mut cache = OwnerImageCache::default();
        assert!(matches!(
            cache.record(&src1, 2, t0, min_age),
            RecordOutcome::Accepted(evicted) if evicted.is_empty()
        ));
        assert_eq!(Arc::strong_count(&img1), 2);
        let handle1 = src1.removal_handle();
        assert!(handle1 == src1);
        drop(src1);
        assert_eq!(Arc::strong_count(&img1), 1);

        assert!(matches!(
            cache.record(&src2, 2, t0, min_age),
            RecordOutcome::Accepted(evicted) if evicted.is_empty()
        ));
        assert!(matches!(
            cache.record(&src3, 2, t0 + Duration::from_millis(500), min_age),
            RecordOutcome::Full
        ));

        let t_later = t0 + Duration::from_secs(3);
        assert!(matches!(
            cache.record(&src2, 2, t_later, min_age),
            RecordOutcome::Accepted(evicted) if evicted.is_empty()
        ));
        match cache.record(&src3, 2, t_later, min_age) {
            RecordOutcome::Accepted(evicted) => {
                assert_eq!(evicted.len(), 1);
                assert!(evicted[0] == handle1);
            }
            RecordOutcome::Full => panic!("expected stale image eviction"),
        }
    }
}
