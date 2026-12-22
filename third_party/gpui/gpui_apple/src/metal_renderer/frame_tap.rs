use anyhow::{Context as _, Result};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::{NSActivityOptions, NSString};
use objc2_metal::{
    MTLBuffer, MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandEncoder,
    MTLComputeCommandEncoder, MTLComputePipelineState, MTLDevice, MTLLibrary, MTLPixelFormat,
    MTLResourceOptions, MTLSize, MTLTexture,
};
use std::cell::Cell;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Once, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use std::{ptr, slice};

const FILM_FPS: f64 = 60.0;
const QUEUED_FRAMES: usize = 12;
const POOLED_FRAMES: usize = QUEUED_FRAMES + 2;
const LARGEST_H264_SIDE: usize = 4096;
const FILM_SOCKET_BYTES: libc::c_int = 8 << 20;
const FILM_QUALITY: &str = "90";
const FFMPEG_CANDIDATES: [&str; 3] = [
    "/opt/homebrew/bin/ffmpeg",
    "/usr/local/bin/ffmpeg",
    "ffmpeg",
];
const NV12_KERNEL_NAME: &str = "film_nv12";
const NV12_KERNEL: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct FilmSize {
    uint width;
    uint height;
};

constant float3 luma = float3(0.2126, 0.7152, 0.0722);
constant float behind_the_window = 0.5;

kernel void film_nv12(texture2d<float, access::read> frame [[texture(0)]],
                      device uchar *film [[buffer(0)]],
                      constant FilmSize &size [[buffer(1)]],
                      uint2 block [[thread_position_in_grid]]) {
    uint2 origin = block * 2;
    if (origin.x >= size.width || origin.y >= size.height) {
        return;
    }
    float3 sum = float3(0.0);
    for (uint row = 0; row < 2; row++) {
        for (uint column = 0; column < 2; column++) {
            uint2 at = origin + uint2(column, row);
            float4 drawn = frame.read(at);
            float3 rgb = saturate(drawn.rgb + (1.0 - saturate(drawn.a)) * behind_the_window);
            film[at.y * size.width + at.x] = uchar(rint(16.0 + 219.0 * dot(rgb, luma)));
            sum += rgb;
        }
    }
    float3 rgb = sum * 0.25;
    float y = dot(rgb, luma);
    uint chroma = size.width * size.height + block.y * size.width + origin.x;
    film[chroma] = uchar(rint(128.0 + 224.0 * (rgb.b - y) / 1.8556));
    film[chroma + 1] = uchar(rint(128.0 + 224.0 * (rgb.r - y) / 1.5748));
}
"#;

static NEXT_WINDOW: AtomicUsize = AtomicUsize::new(0);
static FILMING_STARTED: Once = Once::new();
static FFMPEG: OnceLock<Option<(&'static str, bool)>> = OnceLock::new();

fn start_filming() {
    FILMING_STARTED.call_once(|| {
        std::mem::forget(crate::AppleActivity::begin(
            "filming hidden windows",
            NSActivityOptions::UserInitiated | NSActivityOptions::LatencyCritical,
        ));
        let _ = std::thread::Builder::new()
            .name("frame-tap-ffmpeg".into())
            .spawn(ffmpeg);
    });
}

fn ffmpeg() -> Option<(&'static str, bool)> {
    *FFMPEG.get_or_init(|| {
        FFMPEG_CANDIDATES
            .into_iter()
            .find_map(|ffmpeg| has_videotoolbox(ffmpeg).map(|videotoolbox| (ffmpeg, videotoolbox)))
    })
}

fn write_films_at_interactive_priority() {
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
    }
}

struct FilmBuffer(Retained<ProtocolObject<dyn MTLBuffer>>);

unsafe impl Send for FilmBuffer {}

impl FilmBuffer {
    fn bytes(&self, length: usize) -> &[u8] {
        unsafe { slice::from_raw_parts(self.0.contents().as_ptr().cast::<u8>(), length) }
    }
}

struct TappedFrame {
    at: Instant,
    captured_at: SystemTime,
    buffer: FilmBuffer,
}

pub(crate) struct FramePool<T> {
    free: Receiver<T>,
    recycle: SyncSender<T>,
    made: usize,
    capacity: usize,
}

impl<T> FramePool<T> {
    pub(crate) fn new(capacity: usize) -> Self {
        let (recycle, free) = sync_channel(capacity);
        Self {
            free,
            recycle,
            made: 0,
            capacity,
        }
    }

    pub(crate) fn recycler(&self) -> SyncSender<T> {
        self.recycle.clone()
    }

    pub(crate) fn take(&mut self, make: impl FnOnce() -> Option<T>) -> Option<T> {
        if let Ok(item) = self.free.try_recv() {
            return Some(item);
        }
        if self.made >= self.capacity {
            return None;
        }
        let item = make()?;
        self.made += 1;
        Some(item)
    }
}

pub(crate) struct FilmConverter {
    pipeline: Retained<ProtocolObject<dyn MTLComputePipelineState>>,
}

impl FilmConverter {
    pub(crate) fn new(device: &ProtocolObject<dyn MTLDevice>) -> Result<Self> {
        let library = device
            .newLibraryWithSource_options_error(&NSString::from_str(NV12_KERNEL), None)
            .map_err(|error| anyhow::anyhow!("{error}"))
            .context("compiling the film kernel")?;
        let function = library
            .newFunctionWithName(&NSString::from_str(NV12_KERNEL_NAME))
            .context("finding the film kernel")?;
        let pipeline = device
            .newComputePipelineStateWithFunction_error(&function)
            .map_err(|error| anyhow::anyhow!("{error}"))
            .context("building the film pipeline")?;
        Ok(Self { pipeline })
    }

    pub(crate) fn encode(
        &self,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        texture: &ProtocolObject<dyn MTLTexture>,
        film: &ProtocolObject<dyn MTLBuffer>,
        size: (usize, usize),
    ) -> bool {
        let Some(encoder) = command_buffer.computeCommandEncoder() else {
            return false;
        };
        let film_size = [size.0 as u32, size.1 as u32];
        encoder.setComputePipelineState(&self.pipeline);
        unsafe {
            encoder.setTexture_atIndex(Some(texture), 0);
            encoder.setBuffer_offset_atIndex(Some(film), 0, 0);
            encoder.setBytes_length_atIndex(
                ptr::NonNull::from(&film_size).cast(),
                size_of_val(&film_size),
                1,
            );
        }
        encoder.dispatchThreads_threadsPerThreadgroup(
            MTLSize {
                width: size.0 / 2,
                height: size.1 / 2,
                depth: 1,
            },
            MTLSize {
                width: 16,
                height: 16,
                depth: 1,
            },
        );
        encoder.endEncoding();
        true
    }
}

pub(crate) fn nv12_length(size: (usize, usize)) -> usize {
    size.0 * size.1 * 3 / 2
}

pub(crate) fn films_format(format: MTLPixelFormat) -> bool {
    matches!(
        format,
        MTLPixelFormat::BGRA8Unorm | MTLPixelFormat::RGBA16Float
    )
}

struct Segment {
    size: (usize, usize),
    frames: SyncSender<TappedFrame>,
    pool: FramePool<FilmBuffer>,
}

pub(crate) struct FrameTap {
    dir: PathBuf,
    window: usize,
    segments: usize,
    segment: Option<Segment>,
    converter: Option<Option<FilmConverter>>,
    dropped: Arc<AtomicU64>,
}

impl FrameTap {
    pub(crate) fn new(dir: &Path) -> Self {
        start_filming();
        Self {
            dir: dir.to_path_buf(),
            window: NEXT_WINDOW.fetch_add(1, Ordering::Relaxed),
            segments: 0,
            segment: None,
            converter: None,
            dropped: Arc::default(),
        }
    }

    pub(crate) fn capture(
        &mut self,
        device: &ProtocolObject<dyn MTLDevice>,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        texture: &ProtocolObject<dyn MTLTexture>,
    ) {
        if !films_format(texture.pixelFormat()) {
            return;
        }
        let size = film_size(texture.width(), texture.height());
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        let converter = self.converter.get_or_insert_with(|| {
            FilmConverter::new(device)
                .inspect_err(|error| log::error!("frame tap: {error:#}"))
                .ok()
        });
        let Some(converter) = converter.as_ref() else {
            return;
        };
        let Some(segment) = open_segment(
            &mut self.segment,
            &self.dir,
            self.window,
            &mut self.segments,
            &self.dropped,
            size,
        ) else {
            return;
        };
        let length = nv12_length(size);
        let Some(buffer) = segment.pool.take(|| {
            device
                .newBufferWithLength_options(length, MTLResourceOptions::StorageModeShared)
                .map(FilmBuffer)
        }) else {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        };
        let recycle = segment.pool.recycler();
        if !converter.encode(command_buffer, texture, &buffer.0, size) {
            let _ = recycle.try_send(buffer);
            return;
        }
        let at = Instant::now();
        let captured_at = SystemTime::now();
        let frames = segment.frames.clone();
        let dropped = self.dropped.clone();
        let pending = Cell::new(Some(buffer));
        let block = RcBlock::new(
            move |command_buffer: ptr::NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
                let Some(buffer) = pending.take() else {
                    return;
                };
                let completed = unsafe { command_buffer.as_ref() }.status()
                    == MTLCommandBufferStatus::Completed;
                if !completed {
                    let _ = recycle.try_send(buffer);
                    return;
                }
                match frames.try_send(TappedFrame {
                    at,
                    captured_at,
                    buffer,
                }) {
                    Ok(()) => {}
                    Err(TrySendError::Full(frame)) => {
                        dropped.fetch_add(1, Ordering::Relaxed);
                        let _ = recycle.try_send(frame.buffer);
                    }
                    Err(TrySendError::Disconnected(frame)) => {
                        let _ = recycle.try_send(frame.buffer);
                    }
                }
            },
        );
        unsafe {
            command_buffer.addCompletedHandler(RcBlock::as_ptr(&block));
        }
    }
}

fn open_segment<'a>(
    segment: &'a mut Option<Segment>,
    dir: &Path,
    window: usize,
    segments: &mut usize,
    dropped: &Arc<AtomicU64>,
    size: (usize, usize),
) -> Option<&'a mut Segment> {
    if segment.as_ref().is_some_and(|segment| segment.size == size) {
        return segment.as_mut();
    }
    *segment = None;
    let stem = segment_stem(window, *segments);
    *segments += 1;
    if let Err(error) = std::fs::create_dir_all(dir) {
        log::error!("frame tap: creating {dir:?}: {error}");
        return None;
    }
    let (frames, receiver) = sync_channel(QUEUED_FRAMES);
    let pool = FramePool::new(POOLED_FRAMES);
    let recycle = pool.recycler();
    let film = dir.join(format!("{stem}.mp4"));
    let log = dir.join(format!("{stem}.frames.txt"));
    let dropped = dropped.clone();
    let spawned = std::thread::Builder::new()
        .name(format!("frame-tap-{stem}"))
        .spawn(move || write_segment(receiver, recycle, size, &film, &log, &dropped));
    if let Err(error) = spawned {
        log::error!("frame tap: starting the writer: {error}");
        return None;
    }
    Some(segment.insert(Segment { size, frames, pool }))
}

pub(crate) fn film_size(width: usize, height: usize) -> (usize, usize) {
    (width & !1, height & !1)
}

pub(crate) fn segment_stem(window: usize, segment: usize) -> String {
    format!("window-{window}-{segment}")
}

#[derive(Debug, Default)]
pub(crate) struct Pacer {
    start: Option<Instant>,
    written: u64,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Paced {
    pub slot: u64,
    pub since_start_ms: f64,
    pub repeats_of_previous: u64,
    pub writes_frame: bool,
}

impl Pacer {
    pub(crate) fn place(&mut self, at: Instant, has_previous: bool) -> Paced {
        let start = *self.start.get_or_insert(at);
        let since_start = at.saturating_duration_since(start).as_secs_f64();
        let slot = (since_start * FILM_FPS).round() as u64;
        let repeats_of_previous = if has_previous {
            slot.saturating_sub(self.written)
        } else {
            0
        };
        self.written += repeats_of_previous;
        let writes_frame = !(has_previous && self.written > slot);
        if writes_frame {
            self.written += 1;
        }
        Paced {
            slot,
            since_start_ms: since_start * 1000.0,
            repeats_of_previous,
            writes_frame,
        }
    }
}

pub(crate) fn encoder_args(size: (usize, usize), videotoolbox: bool) -> Vec<&'static str> {
    match videotoolbox {
        true if size.0.max(size.1) <= LARGEST_H264_SIDE => vec![
            "-c:v",
            "h264_videotoolbox",
            "-q:v",
            FILM_QUALITY,
            "-realtime",
            "1",
        ],
        true => vec![
            "-c:v",
            "hevc_videotoolbox",
            "-q:v",
            FILM_QUALITY,
            "-realtime",
            "1",
            "-tag:v",
            "hvc1",
        ],
        false => vec!["-c:v", "libx264", "-crf", "14", "-preset", "ultrafast"],
    }
}

fn has_videotoolbox(ffmpeg: &str) -> Option<bool> {
    let output = Command::new(ffmpeg)
        .args(["-hide_banner", "-h", "encoder=h264_videotoolbox"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&output.stdout).contains("Encoder h264_videotoolbox"))
}

pub(crate) fn film_socket() -> std::io::Result<(UnixStream, OwnedFd)> {
    let (ours, theirs) = UnixStream::pair()?;
    for socket in [&ours, &theirs] {
        for option in [libc::SO_SNDBUF, libc::SO_RCVBUF] {
            unsafe {
                libc::setsockopt(
                    socket.as_raw_fd(),
                    libc::SOL_SOCKET,
                    option,
                    ptr::from_ref(&FILM_SOCKET_BYTES).cast(),
                    size_of_val(&FILM_SOCKET_BYTES) as libc::socklen_t,
                );
            }
        }
    }
    Ok((ours, theirs.into()))
}

fn spawn_ffmpeg(size: (usize, usize), film: &Path) -> Option<(Child, UnixStream)> {
    let Some((ffmpeg, videotoolbox)) = ffmpeg() else {
        log::error!("frame tap: no ffmpeg in {FFMPEG_CANDIDATES:?}; logging frame times only");
        return None;
    };
    let (frames, ffmpeg_stdin) = match film_socket() {
        Ok(socket) => socket,
        Err(error) => {
            log::error!("frame tap: opening the film socket: {error}; logging frame times only");
            return None;
        }
    };
    let dimensions = format!("{}x{}", size.0, size.1);
    let rate = format!("{FILM_FPS}");
    let spawned = Command::new(ffmpeg)
        .args([
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "nv12",
            "-s",
            &dimensions,
            "-r",
            &rate,
            "-color_range",
            "tv",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "iec61966-2-1",
            "-i",
            "-",
        ])
        .args(encoder_args(size, videotoolbox))
        .args(["-movflags", "frag_keyframe+empty_moov"])
        .arg(film)
        .stdin(Stdio::from(ffmpeg_stdin))
        .spawn();
    match spawned {
        Ok(child) => Some((child, frames)),
        Err(error) => {
            log::error!("frame tap: starting {ffmpeg}: {error}; logging frame times only");
            None
        }
    }
}

fn write_segment(
    frames: Receiver<TappedFrame>,
    recycle: SyncSender<FilmBuffer>,
    size: (usize, usize),
    film: &Path,
    log: &Path,
    dropped: &AtomicU64,
) {
    write_films_at_interactive_priority();
    let mut log = match File::create(log) {
        Ok(file) => BufWriter::new(file),
        Err(error) => {
            log::error!("frame tap: creating {log:?}: {error}");
            return;
        }
    };
    let length = nv12_length(size);
    let mut encoder = spawn_ffmpeg(size, film);
    let mut pacer = Pacer::default();
    let mut previous: Option<TappedFrame> = None;
    while let Ok(frame) = frames.recv() {
        let paced = pacer.place(frame.at, previous.is_some());
        let _ = writeln!(
            log,
            "{:.3} slot {} dropped {} capture_unix_ms {}",
            paced.since_start_ms,
            paced.slot,
            dropped.load(Ordering::Relaxed),
            frame
                .captured_at
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        );
        let _ = log.flush();
        if let Some((_, stdin)) = encoder.as_mut() {
            let mut failed = false;
            if let Some(previous) = previous.as_ref() {
                let bytes = previous.buffer.bytes(length);
                for _ in 0..paced.repeats_of_previous {
                    failed |= stdin.write_all(bytes).is_err();
                }
            }
            if paced.writes_frame {
                failed |= stdin.write_all(frame.buffer.bytes(length)).is_err();
            }
            if failed {
                log::error!("frame tap: ffmpeg stopped taking frames for {film:?}");
                encoder = None;
            }
        }
        if let Some(previous) = previous.replace(frame) {
            let _ = recycle.try_send(previous.buffer);
        }
    }
    if let Some((mut child, stdin)) = encoder {
        drop(stdin);
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_metal::{
        MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLOrigin, MTLRegion, MTLStorageMode,
        MTLTextureDescriptor, MTLTextureUsage,
    };
    use std::time::Duration;

    fn place_all(offsets_ms: &[u64]) -> Vec<Paced> {
        let start = Instant::now();
        let mut pacer = Pacer::default();
        offsets_ms
            .iter()
            .enumerate()
            .map(|(index, offset)| pacer.place(start + Duration::from_millis(*offset), index > 0))
            .collect()
    }

    #[test]
    fn a_film_holds_the_last_frame_across_missed_slots() {
        let placed = place_all(&[0, 17, 50]);
        assert_eq!(
            placed
                .iter()
                .map(|paced| (paced.slot, paced.repeats_of_previous, paced.writes_frame))
                .collect::<Vec<_>>(),
            [(0, 0, true), (1, 0, true), (3, 1, true)]
        );
    }

    #[test]
    fn frames_faster_than_the_film_rate_keep_only_the_first_per_slot() {
        let placed = place_all(&[0, 4, 8, 17]);
        assert_eq!(
            placed
                .iter()
                .map(|paced| paced.writes_frame)
                .collect::<Vec<_>>(),
            [true, false, false, true]
        );
    }

    #[test]
    fn films_have_even_sizes_and_one_file_per_window_segment() {
        assert_eq!(film_size(1601, 999), (1600, 998));
        assert_eq!(film_size(1, 1), (0, 0));
        assert_eq!(segment_stem(2, 1), "window-2-1");
        assert_eq!(nv12_length((4, 2)), 12);
        assert!(films_format(MTLPixelFormat::BGRA8Unorm));
        assert!(films_format(MTLPixelFormat::RGBA16Float));
        assert!(!films_format(MTLPixelFormat::R8Unorm));
    }

    #[test]
    fn a_busy_writer_costs_dropped_frames_never_new_buffers() {
        let mut pool = FramePool::new(2);
        let made = Cell::new(0);
        let make = || {
            made.set(made.get() + 1);
            Some(made.get())
        };
        assert_eq!(pool.take(make), Some(1));
        assert_eq!(pool.take(make), Some(2));
        assert_eq!(pool.take(make), None);
        pool.recycler().try_send(1).expect("a free slot");
        assert_eq!(pool.take(make), Some(1));
        assert_eq!(pool.take(make), None);
        assert_eq!(made.get(), 2);
    }

    #[test]
    fn the_film_socket_takes_whole_frames_without_waiting_for_ffmpeg() {
        let (mut ours, _theirs) = film_socket().expect("a film socket");
        ours.set_nonblocking(true).expect("a non-blocking end");
        let frame = vec![0u8; 1 << 20];
        let mut taken = 0;
        while taken < 4 << 20 {
            match ours.write(&frame) {
                Ok(written) => taken += written,
                Err(error) => panic!("the socket took only {taken} bytes: {error}"),
            }
        }
    }

    #[test]
    fn films_encode_on_the_media_engine_when_ffmpeg_has_it() {
        assert_eq!(
            encoder_args((2720, 1720), true)[..2],
            ["-c:v", "h264_videotoolbox"]
        );
        assert_eq!(
            encoder_args((6016, 3384), true)[..2],
            ["-c:v", "hevc_videotoolbox"]
        );
        assert_eq!(encoder_args((2720, 1720), false)[..2], ["-c:v", "libx264"]);
    }

    fn nv12_reference(width: usize, height: usize, rgb: &[[f32; 3]]) -> Vec<u8> {
        let luma = |[red, green, blue]: [f32; 3]| 0.2126 * red + 0.7152 * green + 0.0722 * blue;
        let byte = |value: f32| value.round_ties_even() as u8;
        let mut film = vec![0u8; nv12_length((width, height))];
        for (index, pixel) in rgb.iter().enumerate() {
            let pixel = pixel.map(|value| value.clamp(0., 1.));
            film[index] = byte(16. + 219. * luma(pixel));
        }
        for block_y in 0..height / 2 {
            for block_x in 0..width / 2 {
                let mut sum = [0f32; 3];
                for (row, column) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                    let pixel = rgb[(block_y * 2 + row) * width + block_x * 2 + column];
                    for channel in 0..3 {
                        sum[channel] += pixel[channel].clamp(0., 1.);
                    }
                }
                let average = sum.map(|value| value * 0.25);
                let y = luma(average);
                let chroma = width * height + block_y * width + block_x * 2;
                film[chroma] = byte(128. + 224. * (average[2] - y) / 1.8556);
                film[chroma + 1] = byte(128. + 224. * (average[0] - y) / 1.5748);
            }
        }
        film
    }

    fn half_bits(value: f32) -> u16 {
        if value == 0. {
            return 0;
        }
        let bits = value.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
        let fraction = ((bits >> 13) & 0x3ff) as u16;
        sign | ((exponent as u16) << 10) | fraction
    }

    fn filmed_on_the_gpu(
        format: MTLPixelFormat,
        width: usize,
        height: usize,
        pixels: &[u8],
    ) -> Vec<u8> {
        let device = MTLCreateSystemDefaultDevice().expect("a Metal device");
        let converter = FilmConverter::new(&device).expect("the film kernel builds");
        let descriptor = MTLTextureDescriptor::new();
        unsafe {
            descriptor.setWidth(width);
            descriptor.setHeight(height);
        }
        descriptor.setPixelFormat(format);
        descriptor.setUsage(MTLTextureUsage::ShaderRead);
        descriptor.setStorageMode(MTLStorageMode::Shared);
        let texture = device
            .newTextureWithDescriptor(&descriptor)
            .expect("a drawable-sized texture");
        unsafe {
            texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                MTLRegion {
                    origin: MTLOrigin { x: 0, y: 0, z: 0 },
                    size: MTLSize {
                        width,
                        height,
                        depth: 1,
                    },
                },
                0,
                ptr::NonNull::new(pixels.as_ptr().cast_mut().cast()).expect("pixels"),
                pixels.len() / height,
            );
        }
        let length = nv12_length((width, height));
        let film = device
            .newBufferWithLength_options(length, MTLResourceOptions::StorageModeShared)
            .expect("a film buffer");
        let queue = device.newCommandQueue().expect("a command queue");
        let command_buffer = queue.commandBuffer().expect("a command buffer");
        assert!(converter.encode(&command_buffer, &texture, &film, (width, height)));
        command_buffer.commit();
        crate::metal_renderer::wait_until_rendered(&command_buffer)
            .expect("the film frame renders");
        FilmBuffer(film).bytes(length).to_vec()
    }

    fn assert_close(filmed: &[u8], expected: &[u8], label: &str) {
        assert_eq!(filmed.len(), expected.len(), "{label}");
        for (index, (filmed, expected)) in filmed.iter().zip(expected).enumerate() {
            assert!(
                filmed.abs_diff(*expected) <= 1,
                "{label}: byte {index} filmed {filmed}, expected {expected}"
            );
        }
    }

    #[test]
    fn see_through_pixels_film_over_grey_instead_of_black() {
        let (width, height) = (4, 2);
        let pixels = [
            [0u8, 0, 0, 0],
            [0, 0, 0, 255],
            [255, 255, 255, 255],
            [51, 102, 0, 102],
        ];
        let filmed: Vec<[f32; 3]> = (0..width * height)
            .map(|index| {
                let [blue, green, red, alpha] =
                    pixels[index % 4].map(|channel| f32::from(channel) / 255.);
                [red, green, blue].map(|channel| channel + (1. - alpha) * 0.5)
            })
            .collect();
        assert_eq!(filmed[0], [0.5; 3], "glass and vibrancy film as grey");
        let bytes: Vec<u8> = (0..width * height)
            .flat_map(|index| pixels[index % 4])
            .collect();
        assert_close(
            &filmed_on_the_gpu(MTLPixelFormat::BGRA8Unorm, width, height, &bytes),
            &nv12_reference(width, height, &filmed),
            "see-through pixels",
        );
    }

    #[test]
    fn the_gpu_films_both_drawable_formats_as_bt709_nv12() {
        let (width, height) = (8, 6);
        let levels = [0., 0.25, 0.5, 0.75, 1., 1.25, -0.5, 0.125];
        let deep: Vec<[f32; 3]> = (0..width * height)
            .map(|index| {
                [
                    levels[index % 8],
                    levels[(index / 3) % 8],
                    levels[(index * 5 + 1) % 8],
                ]
            })
            .collect();
        let halves: Vec<u8> = deep
            .iter()
            .flat_map(|&[red, green, blue]| [red, green, blue, 1.])
            .flat_map(|value| half_bits(value).to_le_bytes())
            .collect();
        assert_close(
            &filmed_on_the_gpu(MTLPixelFormat::RGBA16Float, width, height, &halves),
            &nv12_reference(width, height, &deep),
            "deep colour",
        );

        let bgra: Vec<u8> = (0..width * height)
            .flat_map(|index| {
                [
                    (index * 37 % 256) as u8,
                    (index * 91 % 256) as u8,
                    (index * 53 % 256) as u8,
                    255,
                ]
            })
            .collect();
        let rgb: Vec<[f32; 3]> = bgra
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&[blue, green, red, _]| [red, green, blue].map(|value| f32::from(value) / 255.))
            .collect();
        assert_close(
            &filmed_on_the_gpu(MTLPixelFormat::BGRA8Unorm, width, height, &bgra),
            &nv12_reference(width, height, &rgb),
            "8-bit",
        );
    }
}
