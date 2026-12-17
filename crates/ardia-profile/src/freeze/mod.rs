#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "macos", test))]
mod walk;
#[cfg(any(target_os = "macos", test))]
mod watch;

#[cfg(target_os = "macos")]
pub(crate) use macos::start;
#[cfg(test)]
pub(crate) use watch::reset_for_tests;
#[cfg(any(target_os = "macos", test))]
pub(crate) use watch::{busy_began, busy_ended, stop_watching};

use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::{Map, Value, json};

use crate::record::BUSY_SINCE_NS;

#[cfg(not(target_os = "macos"))]
pub(crate) fn start() -> bool {
    false
}

#[cfg(not(any(target_os = "macos", test)))]
pub(crate) fn stop_watching() {}

pub const MAX_FRAMES: usize = 24;
pub const MAX_SAMPLES: usize = 3;
pub const RAW_FIELDS: [&str; 3] = ["freeze_frames", "freeze_images", "freeze_system_cache"];
const SIGNATURE_FRAMES: usize = 3;
const ACTIVE_UNKNOWN: u8 = 0;
const ACTIVE_NO: u8 = 1;
const ACTIVE_YES: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Image {
    Ardia,
    Chromium,
    System,
    Other,
}

impl Image {
    pub const fn name(self) -> &'static str {
        match self {
            Image::Ardia => "Ardia",
            Image::Chromium => "Chromium Framework",
            Image::System => "system",
            Image::Other => "other",
        }
    }

    const fn is_own(self) -> bool {
        matches!(self, Image::Ardia | Image::Chromium)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub image: Image,
    pub offset: u64,
}

const NO_FRAME: Frame = Frame {
    image: Image::Other,
    offset: 0,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stack {
    len: u8,
    frames: [Frame; MAX_FRAMES],
}

impl Stack {
    pub const EMPTY: Stack = Stack {
        len: 0,
        frames: [NO_FRAME; MAX_FRAMES],
    };

    #[cfg(test)]
    pub(crate) fn from_frames(frames: &[Frame]) -> Self {
        let mut stack = Self::EMPTY;
        for frame in frames.iter().take(MAX_FRAMES) {
            stack.frames[usize::from(stack.len)] = *frame;
            stack.len += 1;
        }
        stack
    }

    pub fn frames(&self) -> &[Frame] {
        &self.frames[..usize::from(self.len)]
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Default for Stack {
    fn default() -> Self {
        Self::EMPTY
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub low: u64,
    pub high: u64,
    pub uuid: [u8; 16],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Images {
    pub ardia: Option<Range>,
    pub chromium: Option<Range>,
    pub system: Option<Range>,
}

impl Images {
    const NONE: Images = Images {
        ardia: None,
        chromium: None,
        system: None,
    };

    fn range(&self, image: Image) -> Option<Range> {
        match image {
            Image::Ardia => self.ardia,
            Image::Chromium => self.chromium,
            Image::System => self.system,
            Image::Other => None,
        }
    }

    pub fn resolve(&self, address: u64) -> Frame {
        [Image::Ardia, Image::Chromium, Image::System]
            .into_iter()
            .find_map(|image| {
                let range = self.range(image)?;
                (address >= range.low && address < range.high).then(|| Frame {
                    image,
                    offset: address - range.low,
                })
            })
            .unwrap_or(NO_FRAME)
    }
}

static IMAGES: Mutex<Images> = Mutex::new(Images::NONE);

#[cfg(any(target_os = "macos", test))]
fn set_images(images: Images) {
    *IMAGES.lock().unwrap_or_else(PoisonError::into_inner) = images;
}

fn images() -> Images {
    *IMAGES.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Copy)]
struct RawStack {
    at_ns: u64,
    len: usize,
    addresses: [u64; MAX_FRAMES],
}

impl RawStack {
    const EMPTY: RawStack = RawStack {
        at_ns: 0,
        len: 0,
        addresses: [0; MAX_FRAMES],
    };

    fn resolved(&self, images: &Images) -> Stack {
        let mut stack = Stack::EMPTY;
        for address in &self.addresses[..self.len] {
            stack.frames[usize::from(stack.len)] = images.resolve(*address);
            stack.len += 1;
        }
        stack
    }
}

#[cfg(any(target_os = "macos", test))]
impl RawStack {
    fn push(&mut self, address: u64) -> bool {
        match self.addresses.get_mut(self.len) {
            Some(slot) => {
                *slot = address;
                self.len += 1;
                true
            }
            None => false,
        }
    }

    fn len(&self) -> usize {
        self.len
    }
}

struct Pending {
    since_ns: u64,
    active: Option<bool>,
    taken: u8,
    stacks: [RawStack; MAX_SAMPLES],
    #[cfg(any(target_os = "macos", test))]
    progress: watch::Progress,
}

impl Pending {
    const EMPTY: Pending = Pending {
        since_ns: 0,
        active: None,
        taken: 0,
        stacks: [RawStack::EMPTY; MAX_SAMPLES],
        #[cfg(any(target_os = "macos", test))]
        progress: watch::Progress::EMPTY,
    };
}

static PENDING: Mutex<Pending> = Mutex::new(Pending::EMPTY);
static APP_ACTIVE: AtomicU8 = AtomicU8::new(ACTIVE_UNKNOWN);
static SAMPLING: AtomicBool = AtomicBool::new(false);

fn pending() -> MutexGuard<'static, Pending> {
    PENDING.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn set_app_active(active: bool) {
    APP_ACTIVE.store(
        if active { ACTIVE_YES } else { ACTIVE_NO },
        Ordering::Relaxed,
    );
}

fn app_active() -> Option<bool> {
    match APP_ACTIVE.load(Ordering::Relaxed) {
        ACTIVE_YES => Some(true),
        ACTIVE_NO => Some(false),
        _ => None,
    }
}

pub(crate) struct Captured {
    pub app_active: Option<bool>,
    pub samples: Option<u8>,
    pub stack: Stack,
}

pub(crate) fn take(at_ns: u64) -> Captured {
    let sampling = SAMPLING.load(Ordering::Acquire);
    let busy = BUSY_SINCE_NS.load(Ordering::SeqCst);
    let images = images();
    let mut pending = pending();
    let ours = pending.since_ns != 0 && (pending.since_ns == at_ns || pending.since_ns == busy);
    let kept = usize::from(pending.taken);
    let mut matched = pending.stacks[..kept]
        .iter()
        .filter(|stack| ours && stack.at_ns >= at_ns);
    let first = matched.next().copied();
    let samples = u8::from(first.is_some()) + u8::try_from(matched.count()).unwrap_or(u8::MAX);
    let at_mark = ours.then_some(pending.active).flatten();
    let active = at_mark.or_else(app_active);
    if pending.since_ns == at_ns {
        *pending = Pending::EMPTY;
    }
    Captured {
        app_active: active,
        samples: sampling.then_some(samples),
        stack: first.map_or(Stack::EMPTY, |raw| raw.resolved(&images)),
    }
}

fn fnv1a(text: &str) -> u32 {
    text.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

fn uuid_text(bytes: &[u8; 16]) -> String {
    let mut text = String::with_capacity(36);
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn build_of(images: &Images, image: Image) -> String {
    images
        .range(image)
        .map(|range| uuid_text(&range.uuid))
        .unwrap_or_default()
}

pub fn signature(thread: &str, stack: &Stack, images: &Images) -> String {
    let own: Vec<String> = stack
        .frames()
        .iter()
        .filter(|frame| frame.image.is_own())
        .take(SIGNATURE_FRAMES)
        .map(|frame| {
            format!(
                "{}@{}+{:x}",
                frame.image.name(),
                build_of(images, frame.image),
                frame.offset
            )
        })
        .collect();
    if own.is_empty() {
        format!("none_{thread}")
    } else {
        format!("sig_{:08x}", fnv1a(&format!("{thread}|{}", own.join("|"))))
    }
}

fn frames_json(stack: &Stack) -> Value {
    Value::Array(
        stack
            .frames()
            .iter()
            .rev()
            .map(|frame| {
                let name = frame.image.name();
                let offset = format!("0x{:x}", frame.offset);
                json!({
                    "platform": "custom",
                    "lang": "native",
                    "function": format!("{name} + {offset}"),
                    "module": name,
                    "filename": name,
                    "lineno": Value::Null,
                    "colno": Value::Null,
                    "resolved": false,
                    "in_app": frame.image.is_own(),
                    "image_offset": offset,
                })
            })
            .collect(),
    )
}

fn images_json(stack: &Stack, images: &Images) -> Value {
    Value::Array(
        [Image::Ardia, Image::Chromium]
            .into_iter()
            .filter(|image| stack.frames().iter().any(|frame| frame.image == *image))
            .filter_map(|image| {
                let range = images.range(image)?;
                Some(json!({"name": image.name(), "uuid": uuid_text(&range.uuid)}))
            })
            .collect(),
    )
}

pub(crate) fn describe(
    app_active: Option<bool>,
    samples: Option<u8>,
    stack: &Stack,
    fields: &mut Map<String, Value>,
) {
    if let Some(active) = app_active {
        fields.insert("app_active".into(), active.into());
    }
    let Some(samples) = samples else {
        return;
    };
    fields.insert("samples".into(), samples.into());
    if stack.is_empty() {
        return;
    }
    let images = images();
    fields.insert("signature".into(), signature("main", stack, &images).into());
    fields.insert("freeze_frames".into(), frames_json(stack));
    fields.insert("freeze_images".into(), images_json(stack, &images));
    let in_system = stack
        .frames()
        .iter()
        .any(|frame| frame.image == Image::System);
    fields.insert(
        "freeze_system_cache".into(),
        match images.system {
            Some(range) if in_system => uuid_text(&range.uuid).into(),
            _ => Value::Null,
        },
    );
}
