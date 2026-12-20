#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    WindowFirstFrame,
    FocusFollow,
    SubmitNavigate,
}

pub const KINDS: usize = 3;

impl Kind {
    pub const ALL: [Kind; KINDS] = [
        Kind::WindowFirstFrame,
        Kind::FocusFollow,
        Kind::SubmitNavigate,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::WindowFirstFrame => "window_first_frame",
            Kind::FocusFollow => "focus_follow",
            Kind::SubmitNavigate => "submit_navigate",
        }
    }

    pub fn deadline_ns(self) -> u64 {
        match self {
            Kind::WindowFirstFrame => 2_000_000_000,
            Kind::FocusFollow => 500_000_000,
            Kind::SubmitNavigate => 1_000_000_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Main,
    Little,
    Private,
    Settings,
    Onboarding,
    Import,
    Intro,
    Inspector,
}

impl Category {
    pub const ALL: [Category; 8] = [
        Category::Main,
        Category::Little,
        Category::Private,
        Category::Settings,
        Category::Onboarding,
        Category::Import,
        Category::Intro,
        Category::Inspector,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Category::Main => "main",
            Category::Little => "little",
            Category::Private => "private",
            Category::Settings => "settings",
            Category::Onboarding => "onboarding",
            Category::Import => "import",
            Category::Intro => "intro",
            Category::Inspector => "inspector",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Started,
    Queued,
    Provider,
}

impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Stage::Started => "started",
            Stage::Queued => "queued",
            Stage::Provider => "provider",
        }
    }
}

pub const HELD_BUCKETS_MS: [u64; 7] = [500, 1_000, 2_000, 5_000, 10_000, 30_000, 60_000];

pub fn held_bucket_ms(held_ns: u64) -> u64 {
    let held_ms = held_ns / 1_000_000;
    HELD_BUCKETS_MS
        .iter()
        .rev()
        .find(|bound| held_ms >= **bound)
        .copied()
        .unwrap_or(0)
}
