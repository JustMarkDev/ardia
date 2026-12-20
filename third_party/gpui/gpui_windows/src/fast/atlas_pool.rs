use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

use gpui::{AtlasTextureKind, Bounds, DevicePixels, Size};
use parking_lot::{Mutex, MutexGuard};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Graphics::{
    Direct3D11::{
        D3D11_BOX, D3D11_CPU_ACCESS_WRITE, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_WRITE,
        D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, ID3D11Device,
        ID3D11DeviceContext, ID3D11ShaderResourceView, ID3D11Texture2D,
    },
    Dxgi::{
        Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
        DXGI_ERROR_WAS_STILL_DRAWING,
    },
};
use windows::Win32::System::Threading::{
    CloseThreadpoolTimer, CreateThreadpoolTimer, PTP_CALLBACK_INSTANCE, PTP_TIMER,
    SetThreadpoolTimer,
};

use crate::directx_atlas::{DirectXAtlas, DirectXAtlasTexture, DirectXAtlasTextures};

const MAX_MONOCHROME_POOL: usize = 4;
const MAX_POLYCHROME_POOL: usize = 8;
const MAX_SUBPIXEL_POOL: usize = 2;
const MAX_POOLED_TEXTURE_BYTES: usize = 32 * 1024 * 1024;
const SMALL_SIDE: u32 = 256;
const LARGE_SIDE: u32 = 640;
const SMALL_LIMIT: usize = 48;
const LARGE_LIMIT: usize = 12;
const STAGING_BUDGET: usize = 20 * 1024 * 1024;
const IDLE_TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(test)]
thread_local! {
    static POLYCHROME_STAGING_DISABLED: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

#[cfg(not(test))]
#[inline]
fn polychrome_staging_disabled() -> bool {
    false
}

#[cfg(test)]
fn polychrome_staging_disabled() -> bool {
    POLYCHROME_STAGING_DISABLED.with(std::cell::Cell::get)
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct AtlasUploadStats {
    pub strip_hits: u64,
    pub strip_waits: u64,
    pub strips_busy: u64,
    pub fallback_calls: u64,
    pub fallback_bytes: u64,
}

#[cfg(test)]
thread_local! {
    static UPLOAD_STATS: std::cell::Cell<AtlasUploadStats> = const {
        std::cell::Cell::new(AtlasUploadStats {
            strip_hits: 0,
            strip_waits: 0,
            strips_busy: 0,
            fallback_calls: 0,
            fallback_bytes: 0,
        })
    };
}

#[cfg(test)]
fn reset_atlas_upload_stats() {
    UPLOAD_STATS.with(|stats| stats.set(AtlasUploadStats::default()));
}

#[cfg(test)]
fn take_atlas_upload_stats() -> AtlasUploadStats {
    UPLOAD_STATS.with(|stats| stats.replace(AtlasUploadStats::default()))
}

#[cfg(test)]
fn update_upload_stats(f: impl FnOnce(&mut AtlasUploadStats)) {
    UPLOAD_STATS.with(|cell| {
        let mut stats = cell.get();
        f(&mut stats);
        cell.set(stats);
    });
}

#[cfg(test)]
fn record_strip_hit() {
    update_upload_stats(|stats| stats.strip_hits = stats.strip_hits.saturating_add(1));
}

#[cfg(test)]
fn record_strip_wait() {
    update_upload_stats(|stats| stats.strip_waits = stats.strip_waits.saturating_add(1));
}

#[cfg(test)]
fn record_strip_busy() {
    update_upload_stats(|stats| stats.strips_busy = stats.strips_busy.saturating_add(1));
}

#[cfg(test)]
fn record_fallback(bytes: u64) {
    update_upload_stats(|stats| {
        stats.fallback_calls = stats.fallback_calls.saturating_add(1);
        stats.fallback_bytes = stats.fallback_bytes.saturating_add(bytes);
    });
}

#[cfg(not(test))]
#[inline]
fn record_strip_hit() {}

#[cfg(not(test))]
#[inline]
fn record_strip_wait() {}

#[cfg(not(test))]
#[inline]
fn record_strip_busy() {}

#[cfg(not(test))]
#[inline]
fn record_fallback(_bytes: u64) {}

type TextureView = [Option<ID3D11ShaderResourceView>; 1];

struct PooledTexture {
    size: Size<DevicePixels>,
    byte_size: usize,
    texture: ID3D11Texture2D,
    view: TextureView,
}

pub(crate) type IdleFlush = Arc<OnceLock<Submission>>;
pub(crate) type FlushTask = Box<dyn FnOnce() -> bool + Send>;

pub(crate) struct Submission {
    context: ID3D11DeviceContext,
    owner: std::thread::ThreadId,
    pending: AtomicBool,
    post: Box<dyn Fn(FlushTask) + Send + Sync>,
}

pub(crate) fn install(
    registration: &IdleFlush,
    context: &ID3D11DeviceContext,
    post: impl Fn(FlushTask) + Send + Sync + 'static,
) {
    registration.get_or_init(|| Submission {
        context: context.clone(),
        owner: std::thread::current().id(),
        pending: AtomicBool::new(false),
        post: Box::new(post),
    });
}

pub(crate) fn connect(registration: &IdleFlush, atlas: &DirectXAtlas) {
    atlas.0.lock().backend.fast_pool.set_wake(registration);
}

pub(crate) fn release_unused(atlas: &DirectXAtlas) -> bool {
    let Some(mut state) = atlas.0.try_lock() else {
        return false;
    };
    state.backend.fast_pool.clear();
    true
}

fn request_flush(wake: Weak<OnceLock<Submission>>) {
    let Some(registration) = wake.upgrade() else {
        return;
    };
    let Some(submission) = registration.get() else {
        return;
    };
    if submission.pending.swap(true, Ordering::AcqRel) {
        return;
    }
    (submission.post)(Box::new(move || {
        let Some(registration) = wake.upgrade() else {
            return false;
        };
        let submission = registration.get().expect("installed idle flush hook");
        submission.pending.swap(false, Ordering::AcqRel);
        if std::thread::current().id() != submission.owner {
            return false;
        }
        unsafe { submission.context.Flush() };
        true
    }));
}

#[derive(Default)]
pub(crate) struct AtlasPool {
    cache: Arc<Mutex<Cache>>,
}

#[derive(Default)]
struct Cache {
    wake: Weak<OnceLock<Submission>>,
    deadline: Option<Instant>,
    monochrome: Vec<PooledTexture>,
    polychrome: Vec<PooledTexture>,
    subpixel: Vec<PooledTexture>,
    staging: Staging,
    #[cfg(test)]
    freed_bytes: usize,
    #[cfg(test)]
    clock: Option<ManualClock>,
}

#[cfg(test)]
type ManualClock = Arc<Mutex<ManualTimers>>;

#[cfg(test)]
struct ManualTimers {
    now: Instant,
    pending: Vec<(Instant, Weak<Mutex<Cache>>)>,
}

#[derive(Default)]
struct Staging {
    small: VecDeque<ID3D11Texture2D>,
    large: VecDeque<ID3D11Texture2D>,
    #[cfg(test)]
    force_busy: bool,
}

impl Staging {
    fn bytes(&self) -> usize {
        4 * (self.small.len() * SMALL_SIDE.pow(2) as usize
            + self.large.len() * LARGE_SIDE.pow(2) as usize)
    }
}

impl Cache {
    fn take_resources(&mut self) -> Self {
        let released = std::mem::take(self);
        self.wake = released.wake.clone();
        #[cfg(test)]
        {
            self.clock = released.clock.clone();
        }
        released
    }
}

impl AtlasPool {
    pub(crate) fn set_wake(&self, registration: &IdleFlush) {
        self.cache.lock().wake = Arc::downgrade(registration);
    }

    pub(crate) fn clear(&mut self) {
        let mut released = std::mem::take(&mut *self.cache.lock());
        self.cache = Arc::new(Mutex::new(Cache {
            wake: std::mem::take(&mut released.wake),
            #[cfg(test)]
            clock: released.clock.clone(),
            ..Cache::default()
        }));
    }

    fn for_upload(&self, kind: AtlasTextureKind) -> Option<MutexGuard<'_, Cache>> {
        if kind != AtlasTextureKind::Polychrome {
            return None;
        }
        let staged = !polychrome_staging_disabled();
        let mut cache = self.cache.lock();
        if !staged && cache.deadline.is_none() {
            return None;
        }
        (self.refresh(&mut cache) && staged).then_some(cache)
    }

    fn refresh(&self, cache: &mut Cache) -> bool {
        if cache.deadline.is_none() && !schedule(&self.cache, cache, IDLE_TIMEOUT) {
            return false;
        }
        cache.deadline = Some(now(cache) + IDLE_TIMEOUT);
        true
    }

    pub(crate) fn recycle(&mut self, texture: DirectXAtlasTexture) {
        let mut cache = self.cache.lock();
        let (pool, max_pool) = match texture.id.kind {
            AtlasTextureKind::Monochrome => (&mut cache.monochrome, MAX_MONOCHROME_POOL),
            AtlasTextureKind::Polychrome => (&mut cache.polychrome, MAX_POLYCHROME_POOL),
            AtlasTextureKind::Subpixel => (&mut cache.subpixel, MAX_SUBPIXEL_POOL),
        };
        let retained: usize = pool.iter().map(|entry| entry.byte_size).sum();
        let byte_size = texture_bytes(texture.size, texture.bytes_per_pixel);
        if pool.len() < max_pool && byte_size <= MAX_POOLED_TEXTURE_BYTES - retained {
            pool.push(PooledTexture {
                size: texture.size,
                byte_size,
                texture: texture.texture,
                view: texture.view,
            });
            if !self.refresh(&mut cache) {
                let released = cache.take_resources();
                drop(cache);
                drop(released);
            }
            return;
        }
        #[cfg(test)]
        {
            cache.freed_bytes = cache.freed_bytes.saturating_add(byte_size);
        }
    }

    #[cfg(test)]
    pub(crate) fn retained_bytes(&self) -> (usize, usize) {
        let cache = self.cache.lock();
        let pages = cache
            .monochrome
            .iter()
            .chain(&cache.polychrome)
            .chain(&cache.subpixel)
            .map(|entry| entry.byte_size)
            .sum();
        (pages, cache.staging.bytes())
    }

    #[cfg(test)]
    fn take_freed_bytes(&mut self) -> usize {
        std::mem::take(&mut self.cache.lock().freed_bytes)
    }
}

#[cfg(not(test))]
fn now(_: &Cache) -> Instant {
    Instant::now()
}

#[cfg(test)]
fn now(cache: &Cache) -> Instant {
    cache
        .clock
        .as_ref()
        .map_or_else(Instant::now, |clock| clock.lock().now)
}

#[cfg(not(test))]
fn schedule(cache: &Arc<Mutex<Cache>>, _: &Cache, delay: Duration) -> bool {
    schedule_threadpool_timer(cache, delay)
}

#[cfg(test)]
fn schedule(cache: &Arc<Mutex<Cache>>, entries: &Cache, delay: Duration) -> bool {
    let Some(clock) = &entries.clock else {
        return schedule_threadpool_timer(cache, delay);
    };
    let mut timers = clock.lock();
    let due = timers.now + delay;
    timers.pending.push((due, Arc::downgrade(cache)));
    true
}

fn schedule_threadpool_timer(cache: &Arc<Mutex<Cache>>, delay: Duration) -> bool {
    fn into_context<T: Send + Sync>(weak: Weak<T>) -> *const T {
        Weak::into_raw(weak)
    }
    let raw = into_context(Arc::downgrade(cache));
    unsafe {
        let Ok(timer) = CreateThreadpoolTimer(Some(on_idle), Some(raw.cast_mut().cast()), None)
        else {
            drop(Weak::from_raw(raw));
            return false;
        };
        let due = -(delay.as_nanos().div_ceil(100) as i64) as u64;
        let time = FILETIME {
            dwLowDateTime: due as u32,
            dwHighDateTime: (due >> 32) as u32,
        };
        SetThreadpoolTimer(timer, Some(&time), 0, None);
    }
    true
}

fn remaining(deadline: Instant, now: Instant) -> Option<Duration> {
    deadline
        .checked_duration_since(now)
        .filter(|delay| !delay.is_zero())
}

unsafe extern "system" fn on_idle(
    _: PTP_CALLBACK_INSTANCE,
    context: *mut std::ffi::c_void,
    timer: PTP_TIMER,
) {
    let weak = unsafe { Weak::<Mutex<Cache>>::from_raw(context.cast()) };
    unsafe { CloseThreadpoolTimer(timer) };
    if let Some(cache) = weak.upgrade() {
        expire(&cache);
    }
}

fn expire(cache: &Arc<Mutex<Cache>>) {
    let mut entries = cache.lock();
    let Some(deadline) = entries.deadline else {
        return;
    };
    if let Some(delay) = remaining(deadline, now(&entries))
        && schedule(cache, &entries, delay)
    {
        return;
    }
    let mut released = entries.take_resources();
    drop(entries);
    let wake = std::mem::take(&mut released.wake);
    drop(released);
    request_flush(wake);
}

#[cfg(test)]
impl AtlasPool {
    fn use_manual_clock(&self) -> ManualClock {
        let clock = Arc::new(Mutex::new(ManualTimers {
            now: Instant::now(),
            pending: Vec::new(),
        }));
        self.cache.lock().clock = Some(clock.clone());
        clock
    }
}

#[cfg(test)]
fn advance(clock: &ManualClock, by: Duration) -> usize {
    let due = {
        let mut timers = clock.lock();
        timers.now += by;
        let now = timers.now;
        let (due, pending) = std::mem::take(&mut timers.pending)
            .into_iter()
            .partition::<Vec<_>, _>(|(at, _)| *at <= now);
        timers.pending = pending;
        due
    };
    let fired = due.len();
    for (_, cache) in due {
        if let Some(cache) = cache.upgrade() {
            expire(&cache);
        }
    }
    fired
}

pub(crate) fn acquire_texture(
    textures: &mut DirectXAtlasTextures,
    kind: AtlasTextureKind,
    size: Size<DevicePixels>,
    desc: &D3D11_TEXTURE2D_DESC,
    packed: bool,
) -> Option<(Size<DevicePixels>, ID3D11Texture2D, TextureView)> {
    let mut cache = textures.fast_pool.cache.lock();
    let pool = match kind {
        AtlasTextureKind::Monochrome => &mut cache.monochrome,
        AtlasTextureKind::Polychrome => &mut cache.polychrome,
        AtlasTextureKind::Subpixel => &mut cache.subpixel,
    };
    if let Some(ix) = pool.iter().position(|entry| entry.size == size) {
        let entry = pool.swap_remove(ix);
        drop(cache);
        if packed {
            clear_texture(
                &textures.device_context,
                &entry.texture,
                entry.size,
                bytes_per_pixel(kind),
            );
        }
        return Some((entry.size, entry.texture, entry.view));
    }
    drop(cache);
    let mut texture = None;
    unsafe {
        textures
            .device
            .CreateTexture2D(desc, None, Some(&mut texture))
    }
    .ok()?;
    let texture = texture?;
    let mut view = None;
    unsafe {
        textures
            .device
            .CreateShaderResourceView(&texture, None, Some(&mut view))
    }
    .ok()?;
    Some((size, texture, [view]))
}

fn texture_bytes(size: Size<DevicePixels>, bytes_per_pixel: u32) -> usize {
    (size.width.0.max(0) as usize)
        .saturating_mul(size.height.0.max(0) as usize)
        .saturating_mul(bytes_per_pixel as usize)
}

pub(crate) fn check_length(size: Size<DevicePixels>, bpp: u32, bytes: &[u8]) -> Result<(), usize> {
    let expected = texture_bytes(size, bpp);
    if bytes.len() < expected {
        return Err(expected);
    }
    Ok(())
}

fn bytes_per_pixel(kind: AtlasTextureKind) -> u32 {
    match kind {
        AtlasTextureKind::Monochrome => 1,
        AtlasTextureKind::Polychrome | AtlasTextureKind::Subpixel => 4,
    }
}

fn clear_texture(
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    size: Size<DevicePixels>,
    bytes_per_pixel: u32,
) {
    let row_bytes = (size.width.0.max(0) as usize).saturating_mul(bytes_per_pixel as usize);
    let zeros = vec![0u8; texture_bytes(size, bytes_per_pixel)];
    unsafe {
        context.UpdateSubresource(texture, 0, None, zeros.as_ptr().cast(), row_bytes as u32, 0);
    }
}

pub(crate) fn validate_upload(
    kind: AtlasTextureKind,
    size: Size<DevicePixels>,
    bytes: &[u8],
) -> anyhow::Result<()> {
    let bpp = bytes_per_pixel(kind);
    check_length(size, bpp, bytes).map_err(|expected| {
        anyhow::anyhow!(
            "atlas upload requires {expected} bytes, got {}",
            bytes.len()
        )
    })
}

fn acquire_staging_strip(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    cache: &mut MutexGuard<'_, Cache>,
    side: u32,
) -> Option<(ID3D11Texture2D, D3D11_MAPPED_SUBRESOURCE)> {
    let staging = &mut cache.staging;
    let fits = staging.bytes() + 4 * side.pow(2) as usize <= STAGING_BUDGET;
    let (queue, limit) = if side == SMALL_SIDE {
        (&mut staging.small, SMALL_LIMIT)
    } else {
        (&mut staging.large, LARGE_LIMIT)
    };
    let grow = fits && queue.len() < limit;
    let flags = D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32;
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    let probes = if grow {
        queue.len().min(1)
    } else {
        queue.len()
    };
    let mut try_map = |strip: &ID3D11Texture2D| {
        #[cfg(test)]
        if staging.force_busy {
            return Err(DXGI_ERROR_WAS_STILL_DRAWING);
        }
        unsafe { context.Map(strip, 0, D3D11_MAP_WRITE, flags, Some(&mut mapped)) }
            .map_err(|err| err.code())
    };
    for index in 0..probes {
        match try_map(&queue[index]) {
            Ok(()) => return Some((queue.remove(index)?, mapped)),
            Err(code) if code == DXGI_ERROR_WAS_STILL_DRAWING => record_strip_busy(),
            Err(_) => return None,
        }
    }

    if !grow {
        let oldest = queue.pop_front()?;
        return MutexGuard::unlocked(cache, || {
            unsafe {
                context.Flush();
                context.Map(&oldest, 0, D3D11_MAP_WRITE, 0, Some(&mut mapped))
            }
            .ok()?;
            record_strip_wait();
            Some((oldest, mapped))
        });
    }

    let desc = D3D11_TEXTURE2D_DESC {
        Width: side,
        Height: side,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
    };
    let mut tex: Option<ID3D11Texture2D> = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex)) }.ok()?;
    let tex = tex?;
    if unsafe { context.Map(&tex, 0, D3D11_MAP_WRITE, 0, Some(&mut mapped)) }.is_err() {
        MutexGuard::unlocked(cache, || drop(tex));
        return None;
    }
    Some((tex, mapped))
}

fn upload_subrect(
    device_context: &ID3D11DeviceContext,
    dst: &ID3D11Texture2D,
    dst_origin: (u32, u32),
    rect: (u32, u32, u32, u32),
    row_bytes: usize,
    bpp: usize,
    bytes: &[u8],
) {
    let (dst_left, dst_top) = dst_origin;
    let (x, y, width, height) = rect;
    record_fallback((width as u64) * (height as u64) * (bpp as u64));
    let src_offset = (y as usize) * row_bytes + (x as usize) * bpp;
    unsafe {
        device_context.UpdateSubresource(
            dst,
            0,
            Some(&D3D11_BOX {
                left: dst_left + x,
                top: dst_top + y,
                front: 0,
                right: dst_left + x + width,
                bottom: dst_top + y + height,
                back: 1,
            }),
            bytes.as_ptr().add(src_offset) as _,
            row_bytes as u32,
            0,
        );
    }
}

pub(crate) fn upload(
    textures: &DirectXAtlasTextures,
    texture: &DirectXAtlasTexture,
    bounds: Bounds<DevicePixels>,
    bytes: &[u8],
) {
    let Some(mut cache) = textures.fast_pool.for_upload(texture.id.kind) else {
        return texture.upload(&textures.device_context, bounds, bytes);
    };
    let dst = &texture.texture;
    let bpp = texture.bytes_per_pixel;
    let tile_w = bounds.size.width.0 as u32;
    let tile_h = bounds.size.height.0 as u32;
    let row_bytes = bounds.size.width.to_bytes(bpp as u8) as usize;
    let dst_left = bounds.left().0 as u32;
    let dst_top = bounds.top().0 as u32;
    let bpp_usize = bpp as usize;
    let side = if tile_w.max(tile_h) <= SMALL_SIDE {
        SMALL_SIDE
    } else {
        LARGE_SIDE
    };
    let mut y = 0u32;
    while y < tile_h {
        let strip_h = (tile_h - y).min(side);
        let mut x = 0u32;
        while x < tile_w {
            let strip_w = (tile_w - x).min(side);
            let Some((strip, mapped)) =
                acquire_staging_strip(&textures.device, &textures.device_context, &mut cache, side)
            else {
                if x == 0 {
                    upload_subrect(
                        &textures.device_context,
                        dst,
                        (dst_left, dst_top),
                        (0, y, tile_w, tile_h - y),
                        row_bytes,
                        bpp_usize,
                        bytes,
                    );
                } else {
                    upload_subrect(
                        &textures.device_context,
                        dst,
                        (dst_left, dst_top),
                        (x, y, tile_w - x, strip_h),
                        row_bytes,
                        bpp_usize,
                        bytes,
                    );
                    let next_y = y + strip_h;
                    if next_y < tile_h {
                        upload_subrect(
                            &textures.device_context,
                            dst,
                            (dst_left, dst_top),
                            (0, next_y, tile_w, tile_h - next_y),
                            row_bytes,
                            bpp_usize,
                            bytes,
                        );
                    }
                }
                return;
            };

            let copy_bytes = (strip_w as usize) * bpp_usize;
            record_strip_hit();
            unsafe {
                let dst_pitch = mapped.RowPitch as usize;
                let dst_base = mapped.pData as *mut u8;
                let source = bytes
                    .as_ptr()
                    .add(y as usize * row_bytes + x as usize * bpp_usize);
                if copy_bytes == row_bytes && copy_bytes == dst_pitch {
                    std::ptr::copy_nonoverlapping(source, dst_base, copy_bytes * strip_h as usize);
                } else {
                    for row in 0..strip_h as usize {
                        std::ptr::copy_nonoverlapping(
                            source.add(row * row_bytes),
                            dst_base.add(row * dst_pitch),
                            copy_bytes,
                        );
                    }
                }
                textures.device_context.Unmap(&strip, 0);
                textures.device_context.CopySubresourceRegion(
                    dst,
                    0,
                    dst_left + x,
                    dst_top + y,
                    0,
                    &strip,
                    0,
                    Some(&D3D11_BOX {
                        left: 0,
                        top: 0,
                        front: 0,
                        right: strip_w,
                        bottom: strip_h,
                        back: 1,
                    }),
                );
            }
            if cache.deadline.is_none() && !textures.fast_pool.refresh(&mut cache) {
                MutexGuard::unlocked(&mut cache, || drop(strip));
            } else if side == SMALL_SIDE {
                cache.staging.small.push_back(strip);
            } else {
                cache.staging.large.push_back(strip);
            }
            x += strip_w;
        }
        y += strip_h;
    }
}

#[cfg(test)]
pub(crate) struct IdlePump {
    registration: IdleFlush,
    tasks: std::sync::mpsc::Receiver<FlushTask>,
}

#[cfg(test)]
impl IdlePump {
    pub(crate) fn new(atlas: &DirectXAtlas) -> Self {
        let registration = IdleFlush::default();
        let (sender, tasks) = std::sync::mpsc::channel();
        let state = atlas.0.lock();
        install(&registration, &state.backend.device_context, move |task| {
            let _ = sender.send(task);
        });
        state.backend.fast_pool.set_wake(&registration);
        Self {
            registration,
            tasks,
        }
    }

    pub(crate) fn flush_one(&self, timeout: Duration) {
        let task = self
            .tasks
            .recv_timeout(timeout)
            .expect("missing idle submission");
        assert!(task(), "idle flush did not run on the context owner");
        assert!(self.tasks.try_recv().is_err(), "duplicate idle submission");
        assert!(
            !self
                .registration
                .get()
                .unwrap()
                .pending
                .load(Ordering::Acquire)
        );
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::time::{Duration, Instant};

    use anyhow::Result;
    use gpui::{
        AtlasBackend as _, AtlasKey, AtlasTextureKind, AtlasTile, DevicePixels, ImageId,
        PlatformAtlas as _, RenderImageParams, Size,
    };
    use windows::Win32::Graphics::{
        Direct3D::D3D_DRIVER_TYPE_WARP,
        Direct3D11::{
            D3D11_ASYNC_GETDATA_DONOTFLUSH, D3D11_QUERY_DESC, D3D11_QUERY_EVENT,
            ID3D11Asynchronous, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
        },
    };
    use windows::core::Interface;

    use super::{
        LARGE_LIMIT, LARGE_SIDE, MAX_MONOCHROME_POOL, MAX_POLYCHROME_POOL,
        MAX_POOLED_TEXTURE_BYTES, MAX_SUBPIXEL_POOL, POLYCHROME_STAGING_DISABLED, SMALL_LIMIT,
        STAGING_BUDGET, reset_atlas_upload_stats, take_atlas_upload_stats,
    };
    use super::{ManualClock, advance};
    use crate::directx_atlas::DirectXAtlas;
    use crate::fast::layers::tests::{create_device, read_back_bgra};

    fn warp() -> (ID3D11Device, ID3D11DeviceContext) {
        create_device(D3D_DRIVER_TYPE_WARP).expect("atlas tests require a D3D11 WARP device")
    }

    fn manual_atlas(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
    ) -> (DirectXAtlas, ManualClock) {
        let atlas = DirectXAtlas::new(device, context);
        let clock = atlas.0.lock().backend.fast_pool.use_manual_clock();
        (atlas, clock)
    }

    fn device_size(width: i32, height: i32) -> Size<DevicePixels> {
        Size {
            width: DevicePixels(width),
            height: DevicePixels(height),
        }
    }

    fn image_key(id: usize) -> AtlasKey {
        AtlasKey::Image(RenderImageParams {
            image_id: ImageId(id),
            frame_index: 0,
            half_float: false,
        })
    }

    fn insert_polychrome(atlas: &DirectXAtlas, id: usize, width: i32, height: i32) -> AtlasTile {
        let size = device_size(width, height);
        let bytes = vec![0u8; (width as usize) * (height as usize) * 4];
        atlas
            .get_or_insert_with(image_key(id), &mut || {
                Ok(Some((size, Cow::Borrowed(&bytes))))
            })
            .expect("allocation should succeed")
            .expect("callback returns Some")
    }

    fn d3d_texture(atlas: &DirectXAtlas, tile: &AtlasTile) -> ID3D11Texture2D {
        let lock = atlas.0.lock();
        lock.backend
            .texture(tile.texture_id)
            .expect("tile texture exists")
            .texture
            .clone()
    }

    fn texture_dimensions(atlas: &DirectXAtlas, tile: &AtlasTile) -> (u32, u32) {
        let mut desc = windows::Win32::Graphics::Direct3D11::D3D11_TEXTURE2D_DESC::default();
        unsafe { d3d_texture(atlas, tile).GetDesc(&mut desc) };
        (desc.Width, desc.Height)
    }

    #[test]
    fn pool_reuses_only_textures_of_the_exact_size() {
        let (device, context) = warp();
        let (atlas, _clock) = manual_atlas(&device, &context);

        let tile_1200x600 = insert_polychrome(&atlas, 1, 1200, 600);
        let tile_700x700 = insert_polychrome(&atlas, 2, 700, 700);
        let tile_600x600 = insert_polychrome(&atlas, 3, 600, 600);

        let tex_1200x600 = d3d_texture(&atlas, &tile_1200x600);
        let tex_700x700 = d3d_texture(&atlas, &tile_700x700);
        let tex_600x600 = d3d_texture(&atlas, &tile_600x600);
        assert_ne!(tex_1200x600, tex_700x700);
        assert_ne!(tex_700x700, tex_600x600);
        assert_ne!(tex_1200x600, tex_600x600);

        atlas.remove(&image_key(1));
        atlas.remove(&image_key(2));
        atlas.remove(&image_key(3));
        {
            let lock = atlas.0.lock();
            assert_eq!(lock.backend.fast_pool.cache.lock().polychrome.len(), 3);
            assert_eq!(lock.backend.fast_pool.cache.lock().freed_bytes, 0);
        }

        let reused = insert_polychrome(&atlas, 4, 600, 600);
        assert_eq!(d3d_texture(&atlas, &reused), tex_600x600);
        assert_eq!(texture_dimensions(&atlas, &reused), (600, 600));

        let fresh = insert_polychrome(&atlas, 5, 650, 650);
        let tex_fresh = d3d_texture(&atlas, &fresh);
        assert_ne!(tex_fresh, tex_1200x600);
        assert_ne!(tex_fresh, tex_700x700);
        assert_eq!(texture_dimensions(&atlas, &fresh), (650, 650));

        let reused = insert_polychrome(&atlas, 6, 700, 700);
        assert_eq!(d3d_texture(&atlas, &reused), tex_700x700);
        let lock = atlas.0.lock();
        let cache = lock.backend.fast_pool.cache.lock();
        assert_eq!(cache.polychrome.len(), 1);
        assert_eq!(
            cache.polychrome[0].size,
            Size {
                width: DevicePixels(1200),
                height: DevicePixels(600),
            }
        );
    }

    #[test]
    fn recycled_packed_pages_are_cleared_around_new_tiles() -> Result<()> {
        let (device, context) = warp();
        let (atlas, _clock) = manual_atlas(&device, &context);
        let old_bytes = make_pattern_bytes(200, 200, 5);
        let old = atlas.0.lock().backend.insert(
            AtlasTextureKind::Polychrome,
            device_size(200, 200),
            &old_bytes,
        )?;
        let page = d3d_texture(&atlas, &old);
        assert_eq!(texture_dimensions(&atlas, &old), (512, 512));
        atlas.0.lock().backend.remove(old);

        let new_bytes = make_pattern_bytes(150, 150, 9);
        let tile = atlas.0.lock().backend.insert(
            AtlasTextureKind::Polychrome,
            device_size(150, 150),
            &new_bytes,
        )?;
        assert_eq!(d3d_texture(&atlas, &tile), page);
        assert_tile_pixels_match(&device, &context, &atlas, &tile, 150, 150, &new_bytes)?;

        let (width, pixels) = read_back_bgra(&device, &context, &page)?;
        let left = tile.bounds.origin.x.0 as usize;
        let top = tile.bounds.origin.y.0 as usize;
        let inside =
            |x: usize, y: usize| (left..left + 150).contains(&x) && (top..top + 150).contains(&y);
        for (index, texel) in pixels.chunks_exact(4).enumerate() {
            let (x, y) = (index % width, index / width);
            if !inside(x, y) {
                assert_eq!(texel, &[0u8; 4][..], "stale texel at {x},{y}");
            }
        }
        Ok(())
    }

    #[test]
    fn pool_enforces_per_kind_caps_and_tracks_overflow_bytes() -> Result<()> {
        let (device, context) = warp();
        let (atlas, _clock) = manual_atlas(&device, &context);
        let size = device_size(600, 600);

        let mut lock = atlas.0.lock();
        let backend = &mut lock.backend;

        assert_eq!(MAX_MONOCHROME_POOL, 4);
        assert_eq!(MAX_POLYCHROME_POOL, 8);
        assert_eq!(MAX_SUBPIXEL_POOL, 2);
        for (kind, cap, bpp) in [
            (AtlasTextureKind::Monochrome, MAX_MONOCHROME_POOL, 1usize),
            (AtlasTextureKind::Polychrome, MAX_POLYCHROME_POOL, 4usize),
            (AtlasTextureKind::Subpixel, MAX_SUBPIXEL_POOL, 4usize),
        ] {
            let overflow = 2usize;
            let count = cap + overflow;
            let bytes = vec![0u8; 600 * 600 * bpp];
            let mut tiles = Vec::with_capacity(count);
            for _ in 0..count {
                tiles.push(backend.insert(kind, size, &bytes)?);
            }
            for tile in tiles {
                backend.remove(tile);
            }
            let expected_overflow_bytes = overflow * 600 * 600 * bpp;
            assert_eq!(
                backend.fast_pool.take_freed_bytes(),
                expected_overflow_bytes
            );
            assert_eq!(backend.fast_pool.take_freed_bytes(), 0);
        }

        assert_eq!(
            backend.fast_pool.cache.lock().monochrome.len(),
            MAX_MONOCHROME_POOL
        );
        assert_eq!(
            backend.fast_pool.cache.lock().polychrome.len(),
            MAX_POLYCHROME_POOL
        );
        assert_eq!(
            backend.fast_pool.cache.lock().subpixel.len(),
            MAX_SUBPIXEL_POOL
        );
        Ok(())
    }

    #[test]
    fn pool_skips_textures_over_size_limit() {
        let (device, context) = warp();
        let (atlas, _clock) = manual_atlas(&device, &context);

        assert_eq!(4096 * 2048 * 4, MAX_POOLED_TEXTURE_BYTES);
        let _over_limit = insert_polychrome(&atlas, 2, 4096, 2049);
        atlas.0.lock().backend.fast_pool.clear();
        atlas.remove(&image_key(2));
        {
            let mut lock = atlas.0.lock();
            assert!(lock.backend.fast_pool.cache.lock().polychrome.is_empty());
            assert!(lock.backend.fast_pool.cache.lock().deadline.is_none());
            assert_eq!(lock.backend.fast_pool.take_freed_bytes(), 4096 * 2049 * 4);
        }

        let _within_limit = insert_polychrome(&atlas, 1, 4096, 2048);
        atlas.remove(&image_key(1));
        {
            let mut lock = atlas.0.lock();
            assert_eq!(lock.backend.fast_pool.cache.lock().polychrome.len(), 1);
            assert_eq!(lock.backend.fast_pool.take_freed_bytes(), 0);
        }
    }

    #[test]
    fn pool_bounds_total_bytes_across_large_pages() {
        let (device, context) = warp();
        let (atlas, _clock) = manual_atlas(&device, &context);
        for id in 0..3 {
            insert_polychrome(&atlas, id, 2048, 2048);
        }
        for id in 0..3 {
            atlas.remove(&image_key(id));
        }
        let mut lock = atlas.0.lock();
        let pool = &mut lock.backend.fast_pool;
        assert_eq!(pool.cache.lock().polychrome.len(), 2);
        assert_eq!(pool.take_freed_bytes(), 16 * 1024 * 1024);
    }

    #[test]
    fn short_upload_leaves_key_and_page_available() -> Result<()> {
        let (device, context) = warp();
        let (atlas, _clock) = manual_atlas(&device, &context);
        let size = device_size(600, 600);
        let bytes = make_pattern_bytes(600, 600, 23);
        let short = &bytes[..bytes.len() - 1];
        let reject = || {
            assert!(
                atlas
                    .get_or_insert_with(image_key(2), &mut || Ok(Some((
                        size,
                        Cow::Borrowed(short)
                    ))))
                    .is_err()
            );
        };
        reject();
        {
            let lock = atlas.0.lock();
            assert!(lock.backend.polychrome_textures.textures.is_empty());
        }
        let first = insert_polychrome(&atlas, 1, 600, 600);
        let page = d3d_texture(&atlas, &first);
        atlas.remove(&image_key(1));
        reject();
        {
            let lock = atlas.0.lock();
            let pages = &lock.backend.polychrome_textures;
            assert_eq!(pages.free_list, [first.texture_id.index as usize]);
            assert_eq!(pages.textures.len(), 1);
            assert!(pages.textures[0].is_none());
            assert_eq!(lock.backend.fast_pool.cache.lock().polychrome.len(), 1);
        }
        let tile = atlas
            .get_or_insert_with(image_key(2), &mut || {
                Ok(Some((size, Cow::Borrowed(&bytes))))
            })?
            .expect("retry inserts the image");
        assert_eq!(d3d_texture(&atlas, &tile), page);
        assert_tile_pixels_match(&device, &context, &atlas, &tile, 600, 600, &bytes)
    }

    #[test]
    fn clearing_the_pool_drops_pages_and_staging() {
        let (device, context) = warp();
        let (atlas, _clock) = manual_atlas(&device, &context);
        let count = MAX_POLYCHROME_POOL + 1;
        for id in 0..count {
            insert_polychrome(&atlas, id, 600, 600);
        }
        for id in 0..count {
            atlas.remove(&image_key(id));
        }
        {
            let lock = atlas.0.lock();
            let cache = lock.backend.fast_pool.cache.lock();
            assert_eq!(cache.polychrome.len(), MAX_POLYCHROME_POOL);
            assert!(!cache.staging.large.is_empty());
            assert!(cache.staging.large.len() <= LARGE_LIMIT);
            assert_eq!(cache.freed_bytes, 600 * 600 * 4);
        }
        insert_polychrome(&atlas, count, 256, 256);
        assert!(
            !atlas
                .0
                .lock()
                .backend
                .fast_pool
                .cache
                .lock()
                .staging
                .small
                .is_empty()
        );
        super::AtlasPool::clear(&mut atlas.0.lock().backend.fast_pool);
        assert_released(&atlas);
    }

    fn mark_uploads(context: &ID3D11DeviceContext) -> Result<ID3D11Asynchronous> {
        let desc = D3D11_QUERY_DESC {
            Query: D3D11_QUERY_EVENT,
            MiscFlags: 0,
        };
        let mut query = None;
        unsafe { context.GetDevice()?.CreateQuery(&desc, Some(&mut query))? };
        let query = query.expect("event query");
        unsafe { context.End(&query) };
        Ok(query.cast()?)
    }

    fn assert_submitted(context: &ID3D11DeviceContext, marker: &ID3D11Asynchronous) -> Result<()> {
        let limit = Instant::now() + Duration::from_secs(5);
        loop {
            let status = unsafe {
                (Interface::vtable(context).GetData)(
                    context.as_raw(),
                    marker.as_raw(),
                    std::ptr::null_mut(),
                    0,
                    D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
                )
            };
            status.ok()?;
            if status == windows::Win32::Foundation::S_OK {
                return Ok(());
            }
            assert!(Instant::now() < limit, "atlas uploads were not submitted");
            std::thread::yield_now();
        }
    }

    fn fill_cache(atlas: &DirectXAtlas) -> Result<()> {
        let mut lock = atlas.0.lock();
        let backend = &mut lock.backend;
        for (kind, bpp) in [
            (AtlasTextureKind::Monochrome, 1),
            (AtlasTextureKind::Polychrome, 4),
            (AtlasTextureKind::Subpixel, 4),
        ] {
            let bytes = vec![0; 600 * 600 * bpp];
            let tile = backend.insert(kind, device_size(600, 600), &bytes)?;
            backend.remove(tile);
        }
        let small = backend.insert(AtlasTextureKind::Polychrome, device_size(1, 1), &[0; 4])?;
        backend.remove(small);
        assert_eq!(
            backend.fast_pool.retained_bytes(),
            (600 * 600 * 9 + 256 * 256 * 4, (256 * 256 + 640 * 640) * 4)
        );
        Ok(())
    }

    fn expire_idle(atlas: &DirectXAtlas, clock: &ManualClock) {
        let early = super::IDLE_TIMEOUT - Duration::from_millis(1);
        assert_eq!(advance(clock, early), 0);
        assert_ne!(atlas.0.lock().backend.fast_pool.retained_bytes(), (0, 0));
        assert_eq!(advance(clock, Duration::from_millis(1)), 1);
        assert_released(atlas);
    }

    fn assert_released(atlas: &DirectXAtlas) {
        let lock = atlas.0.lock();
        let pool = &lock.backend.fast_pool;
        assert_eq!(pool.retained_bytes(), (0, 0));
        let cache = pool.cache.lock();
        assert!(cache.monochrome.is_empty());
        assert!(cache.polychrome.is_empty());
        assert!(cache.subpixel.is_empty());
        assert!(cache.staging.small.is_empty());
        assert!(cache.staging.large.is_empty());
        assert!(cache.deadline.is_none());
    }

    #[test]
    fn only_future_deadlines_rearm_the_timer() {
        let now = Instant::now();
        let later = now + Duration::from_millis(1);
        assert_eq!(super::remaining(later, now), Some(Duration::from_millis(1)));
        assert_eq!(super::remaining(now, now), None);
        assert_eq!(super::remaining(now, later), None);
    }

    #[test]
    fn idle_without_frames_releases_cache_and_next_upload_is_exact() -> Result<()> {
        let (device, context) = warp();
        let (atlas, clock) = manual_atlas(&device, &context);
        fill_cache(&atlas)?;
        let old = atlas.0.lock().backend.fast_pool.cache.lock().polychrome[0]
            .texture
            .clone();
        let pump = super::IdlePump::new(&atlas);
        let marker = mark_uploads(&context)?;
        expire_idle(&atlas, &clock);
        pump.flush_one(Duration::ZERO);
        assert_submitted(&context, &marker)?;

        let bytes = make_pattern_bytes(600, 600, 17);
        let tile = atlas.0.lock().backend.insert(
            AtlasTextureKind::Polychrome,
            device_size(600, 600),
            &bytes,
        )?;
        assert_ne!(d3d_texture(&atlas, &tile), old);
        assert_tile_pixels_match(&device, &context, &atlas, &tile, 600, 600, &bytes)
    }

    #[test]
    fn idle_release_without_a_hook_needs_no_context() -> Result<()> {
        let (device, context) = warp();
        let (atlas, clock) = manual_atlas(&device, &context);
        fill_cache(&atlas)?;
        assert!(
            atlas
                .0
                .lock()
                .backend
                .fast_pool
                .cache
                .lock()
                .wake
                .upgrade()
                .is_none()
        );
        expire_idle(&atlas, &clock);
        Ok(())
    }

    #[test]
    fn idle_submissions_coalesce_per_device_and_expire_with_it() {
        use std::sync::Arc;

        let (device, context) = warp();
        let (atlas, _clock) = manual_atlas(&device, &context);
        let pump = super::IdlePump::new(&atlas);
        let wake = Arc::downgrade(&pump.registration);
        super::request_flush(wake.clone());
        super::request_flush(wake.clone());
        pump.flush_one(Duration::ZERO);

        super::request_flush(wake.clone());
        let task = pump.tasks.try_recv().expect("later release must rearm");
        assert!(!std::thread::spawn(task).join().unwrap());

        super::request_flush(wake.clone());
        let stale = pump.tasks.try_recv().expect("queued before device loss");
        drop(pump.registration);
        assert!(!stale());
        super::request_flush(wake);
        assert!(pump.tasks.try_recv().is_err());
    }

    #[test]
    fn glyph_uploads_do_not_extend_the_color_cache_deadline() -> Result<()> {
        let (device, context) = warp();
        let (atlas, clock) = manual_atlas(&device, &context);
        fill_cache(&atlas)?;
        let mut lock = atlas.0.lock();
        let backend = &mut lock.backend;
        let deadline = clock.lock().now + super::IDLE_TIMEOUT / 2;
        backend.fast_pool.cache.lock().deadline = Some(deadline);
        for (kind, bpp) in [
            (AtlasTextureKind::Monochrome, 1),
            (AtlasTextureKind::Subpixel, 4),
        ] {
            backend.insert(kind, device_size(1, 1), &[0; 4][..bpp])?;
            assert_eq!(backend.fast_pool.cache.lock().deadline, Some(deadline));
        }
        backend.insert(AtlasTextureKind::Polychrome, device_size(1, 1), &[0; 4])?;
        assert!(backend.fast_pool.cache.lock().deadline.unwrap() > deadline);
        Ok(())
    }

    #[test]
    fn uploads_keep_the_cache_alive_past_the_first_wake() -> Result<()> {
        let (device, context) = warp();
        let (atlas, clock) = manual_atlas(&device, &context);
        fill_cache(&atlas)?;
        let staging_alive = |atlas: &DirectXAtlas| {
            let lock = atlas.0.lock();
            let cache = lock.backend.fast_pool.cache.lock();
            cache.deadline.is_some() && cache.staging.large.len() == 1
        };
        let mut wakes = 0;
        for id in 0..6 {
            wakes += advance(&clock, Duration::from_secs(1));
            insert_polychrome(&atlas, id, 32, 32);
            assert!(staging_alive(&atlas));
        }
        assert_eq!(wakes, 1);
        assert_eq!(advance(&clock, Duration::from_secs(3)), 1);
        assert!(staging_alive(&atlas));
        assert_eq!(advance(&clock, Duration::from_secs(1)), 0);
        assert!(staging_alive(&atlas));
        assert_eq!(advance(&clock, Duration::from_secs(1)), 1);
        assert_released(&atlas);
        Ok(())
    }

    #[test]
    fn trimming_releases_cache_but_preserves_live_tiles() -> Result<()> {
        let (device, context) = warp();
        let (atlas, _clock) = manual_atlas(&device, &context);
        fill_cache(&atlas)?;
        let tile = insert_polychrome(&atlas, 0, 1100, 600);
        let live = d3d_texture(&atlas, &tile);
        assert!(super::release_unused(&atlas));
        assert_released(&atlas);
        assert_eq!(d3d_texture(&atlas, &tile), live);
        let guard = atlas.0.lock();
        assert!(!super::release_unused(&atlas));
        drop(guard);
        Ok(())
    }

    fn make_pattern_bytes(width: i32, height: i32, seed: i32) -> Vec<u8> {
        let mut bytes = Vec::with_capacity((width as usize) * (height as usize) * 4);
        for y in 0..height {
            for x in 0..width {
                bytes.push(((x + seed) & 0xff) as u8);
                bytes.push(((y + seed * 3) & 0xff) as u8);
                bytes.push(((x >> 8) ^ (y >> 8) ^ seed) as u8);
                bytes.push(((x + y + seed) | 1) as u8);
            }
        }
        bytes
    }

    fn assert_tile_pixels_match(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        atlas: &DirectXAtlas,
        tile: &AtlasTile,
        width: i32,
        height: i32,
        bytes: &[u8],
    ) -> Result<()> {
        let texture = d3d_texture(atlas, tile);
        let (tex_w, readback) = read_back_bgra(device, context, &texture)?;
        let ox = tile.bounds.origin.x.0 as usize;
        let oy = tile.bounds.origin.y.0 as usize;
        for y in 0..(height as usize) {
            let src_start = y * (width as usize) * 4;
            let dst_start = ((oy + y) * tex_w + ox) * 4;
            assert_eq!(
                &readback[dst_start..dst_start + (width as usize) * 4],
                &bytes[src_start..src_start + (width as usize) * 4],
                "mismatch at row {y}"
            );
        }
        Ok(())
    }

    #[test]
    fn staging_upload_writes_exact_pixels_across_multiple_strips() -> Result<()> {
        let (device, context) = warp();
        let (atlas, _clock) = manual_atlas(&device, &context);
        let width = (LARGE_SIDE as i32) + 76;
        let height = (LARGE_SIDE as i32) + 44;
        let bytes = make_pattern_bytes(width, height, 0);

        let tile = {
            let mut lock = atlas.0.lock();
            lock.backend.insert(
                AtlasTextureKind::Polychrome,
                device_size(width, height),
                &bytes,
            )?
        };
        {
            let lock = atlas.0.lock();
            let ring_len = lock.backend.fast_pool.cache.lock().staging.large.len();
            assert!((1..=LARGE_LIMIT).contains(&ring_len));
        }
        assert_tile_pixels_match(&device, &context, &atlas, &tile, width, height, &bytes)
    }

    #[test]
    fn staging_tiers_share_one_byte_budget() {
        let (device, context) = warp();
        let (atlas, _clock) = manual_atlas(&device, &context);
        atlas
            .0
            .lock()
            .backend
            .fast_pool
            .cache
            .lock()
            .staging
            .force_busy = true;
        reset_atlas_upload_stats();
        for id in 0..48 {
            insert_polychrome(&atlas, id, 256, 256);
        }
        let stats = take_atlas_upload_stats();
        assert_eq!(
            (stats.strip_hits, stats.strip_waits, stats.fallback_calls),
            (48, 0, 0)
        );
        for id in 48..54 {
            insert_polychrome(&atlas, id, 600, 600);
        }
        let lock = atlas.0.lock();
        let staging = &lock.backend.fast_pool.cache.lock().staging;
        assert_eq!(staging.small.len(), SMALL_LIMIT);
        assert_eq!(staging.large.len(), 5);
        assert!(staging.bytes() <= STAGING_BUDGET);
        let stats = take_atlas_upload_stats();
        assert_eq!(
            (stats.strip_hits, stats.strip_waits, stats.fallback_calls),
            (6, 1, 0)
        );
    }

    #[test]
    fn test_staging_switch_bypasses_staging_ring() {
        struct StagingReset;
        impl Drop for StagingReset {
            fn drop(&mut self) {
                POLYCHROME_STAGING_DISABLED.with(|flag| flag.set(false));
            }
        }
        let _reset = StagingReset;

        let (device, context) = warp();
        let (atlas, clock) = manual_atlas(&device, &context);
        POLYCHROME_STAGING_DISABLED.with(|flag| flag.set(true));
        reset_atlas_upload_stats();
        let _tile_unstaged = insert_polychrome(&atlas, 1, 600, 600);
        {
            let lock = atlas.0.lock();
            assert!(lock.backend.fast_pool.cache.lock().staging.large.is_empty());
            assert_eq!(lock.backend.fast_pool.cache.lock().staging.bytes(), 0);
        }
        let stats = take_atlas_upload_stats();
        assert_eq!(
            (
                stats.strip_hits,
                stats.strip_waits,
                stats.strips_busy,
                stats.fallback_calls,
                stats.fallback_bytes
            ),
            (0, 0, 0, 0, 0)
        );

        atlas.remove(&image_key(1));
        assert_eq!(
            atlas.0.lock().backend.fast_pool.retained_bytes(),
            (600 * 600 * 4, 0)
        );
        let pump = super::IdlePump::new(&atlas);
        let marker = mark_uploads(&context).expect("mark unstaged upload");
        expire_idle(&atlas, &clock);
        pump.flush_one(Duration::ZERO);
        assert_submitted(&context, &marker).expect("submit unstaged upload");

        POLYCHROME_STAGING_DISABLED.with(|flag| flag.set(false));
        reset_atlas_upload_stats();
        let _tile_staged = insert_polychrome(&atlas, 2, 600, 600);
        assert_eq!(super::UPLOAD_STATS.with(|stats| stats.get().strip_hits), 1);
        insert_polychrome(&atlas, 3, 600, 600);
        insert_polychrome(&atlas, 4, 600, 600);
        assert!(
            !atlas
                .0
                .lock()
                .backend
                .fast_pool
                .cache
                .lock()
                .staging
                .large
                .is_empty()
        );
        let stats = take_atlas_upload_stats();
        assert_eq!(
            (
                stats.strip_hits,
                stats.strip_waits,
                stats.fallback_calls,
                stats.fallback_bytes
            ),
            (3, 0, 0, 0)
        );
    }
}
