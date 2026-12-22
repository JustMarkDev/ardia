pub(crate) use platform::start;
#[cfg(test)]
pub(crate) use stacks::set_images;
pub(crate) use watch::*;

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, PoisonError};

use serde_json::{Map, Value, json};

use cause::WaitKind;
use load::Load;

pub const MAX_FRAMES: usize = 32;
pub const RAW_FIELDS: [&str; 4] = [
    "freeze_frames",
    "freeze_late_frames",
    "freeze_images",
    "freeze_system_cache",
];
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

    pub fn from_frames(frames: &[Frame]) -> Self {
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
}

static IMAGES: Mutex<Images> = Mutex::new(Images::NONE);

fn images() -> Images {
    *IMAGES.lock().unwrap_or_else(PoisonError::into_inner)
}

static APP_ACTIVE: AtomicU8 = AtomicU8::new(ACTIVE_UNKNOWN);

pub fn set_app_active(active: bool) {
    crate::expect::app_active_changed(active);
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
    pub late_stack: Stack,
    pub wait: Option<WaitKind>,
    pub leaf_samples: Option<u8>,
    pub load: Load,
}

pub(crate) fn fnv1a(text: &str) -> u32 {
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

const fn letter(image: Image) -> char {
    match image {
        Image::Ardia => 'A',
        Image::Chromium => 'C',
        Image::System => 's',
        Image::Other => 'o',
    }
}

pub fn frames_text(stack: &Stack) -> String {
    let mut text = String::with_capacity(stack.frames().len() * 10);
    for frame in stack.frames() {
        if !text.is_empty() {
            text.push(' ');
        }
        let _ = write!(text, "{}{:x}", letter(frame.image), frame.offset);
    }
    text
}

fn images_json(stacks: [&Stack; 2], images: &Images) -> Value {
    let used = |image: Image| {
        stacks
            .iter()
            .any(|stack| stack.frames().iter().any(|frame| frame.image == image))
    };
    Value::Array(
        [Image::Ardia, Image::Chromium]
            .into_iter()
            .filter(|image| used(*image))
            .filter_map(|image| {
                let range = images.range(image)?;
                Some(json!({"name": image.name(), "uuid": uuid_text(&range.uuid)}))
            })
            .collect(),
    )
}

fn symbol_at(images: &Images, offset: u64) -> Option<&'static str> {
    platform::symbol(images.system?.low.checked_add(offset)?)
}

pub(crate) fn describe(hang: &crate::Hang, fields: &mut Map<String, Value>) {
    if let Some(active) = hang.app_active {
        fields.insert("app_active".into(), active.into());
    }
    let Some(samples) = hang.samples else {
        return;
    };
    fields.insert("samples".into(), samples.into());
    let images = images();
    let decisive = if hang.late_stack.is_empty() {
        &hang.stack
    } else {
        &hang.late_stack
    };
    let found = cause::classify(decisive, |offset| symbol_at(&images, offset));
    let wait = found.wait.or(hang.wait).map(|wait| hang.load.settle(wait));
    fields.insert("wait".into(), wait.map(WaitKind::name).into());
    fields.insert("cause".into(), found.cause.into());
    fields.insert("main_cpu_pct".into(), hang.load.main_cpu_pct.into());
    fields.insert("machine_cpu_pct".into(), hang.load.machine_cpu_pct.into());
    if let Some(count) = hang.load.page_ins.filter(|count| *count > 0) {
        fields.insert("page_ins".into(), count.into());
    }
    if hang.stack.is_empty() {
        return;
    }
    fields.insert("leaf_samples".into(), hang.leaf_samples.into());
    let stacks = [&hang.stack, &hang.late_stack];
    fields.insert(
        "signature".into(),
        signature("main", &hang.stack, &images).into(),
    );
    fields.insert("freeze_frames".into(), frames_text(&hang.stack).into());
    if !hang.late_stack.is_empty() && hang.late_stack != hang.stack {
        fields.insert(
            "freeze_late_frames".into(),
            frames_text(&hang.late_stack).into(),
        );
    }
    fields.insert("freeze_images".into(), images_json(stacks, &images));
    let in_system = stacks.iter().any(|stack| {
        stack
            .frames()
            .iter()
            .any(|frame| frame.image == Image::System)
    });
    fields.insert(
        "freeze_system_cache".into(),
        match images.system {
            Some(range) if in_system => uuid_text(&range.uuid).into(),
            _ => Value::Null,
        },
    );
}
