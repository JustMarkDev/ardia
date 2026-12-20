pub(crate) use platform::start;
pub(crate) use watch::*;

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, PoisonError};

use serde_json::{Map, Value, json};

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

pub fn top_signature(thread: &str, stack: &Stack, images: &Images) -> String {
    let top: Vec<String> = stack
        .frames()
        .iter()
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
    format!("top_{:08x}", fnv1a(&format!("{thread}|{}", top.join("|"))))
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

pub(crate) fn describe(
    app_active: Option<bool>,
    samples: Option<u8>,
    stacks: [&Stack; 2],
    fields: &mut Map<String, Value>,
) {
    if let Some(active) = app_active {
        fields.insert("app_active".into(), active.into());
    }
    let Some(samples) = samples else {
        return;
    };
    fields.insert("samples".into(), samples.into());
    let [stack, late] = stacks;
    if stack.is_empty() {
        return;
    }
    let images = images();
    fields.insert("signature".into(), signature("main", stack, &images).into());
    fields.insert(
        "top_signature".into(),
        top_signature("main", stack, &images).into(),
    );
    fields.insert("freeze_frames".into(), frames_json(stack));
    if !late.is_empty() {
        fields.insert(
            "late_signature".into(),
            signature("main", late, &images).into(),
        );
        fields.insert(
            "late_top_signature".into(),
            top_signature("main", late, &images).into(),
        );
        fields.insert("freeze_late_frames".into(), frames_json(late));
    }
    fields.insert("freeze_images".into(), images_json(stacks, &images));
    let in_system = stacks
        .iter()
        .any(|stack| stack.frames().iter().any(|frame| frame.image == Image::System));
    fields.insert(
        "freeze_system_cache".into(),
        match images.system {
            Some(range) if in_system => uuid_text(&range.uuid).into(),
            _ => Value::Null,
        },
    );
}
