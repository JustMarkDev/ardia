use serde_json::{Map, Value};

use super::kinds::Category;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlatformFocus {
    pub key: bool,
    pub main: bool,
    pub visible: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Presenting {
    pub display_link_attached: bool,
    pub drawables_parked: bool,
    pub pending_presents: u32,
    pub renderer: Option<Renderer>,
    pub stall_recoveries: u64,
    pub stalled_with: StalledWith,
}

pub const STALL_FLAG_NAMES: [&str; 10] = [
    "display_link_attached",
    "display_link_paused",
    "frame_demand_pending",
    "gesture_mode",
    "pending_material_motion",
    "presents_with_transaction",
    "uses_chrome_surfaces",
    "chrome_surfaces_bound",
    "observing_commit",
    "deferred_presents_pending",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StalledWith(pub u16);

impl StalledWith {
    pub const ALL: Self = Self((1 << STALL_FLAG_NAMES.len()) - 1);

    pub fn from_bits(bits: u16) -> Self {
        Self(bits & Self::ALL.0)
    }

    pub fn names(self) -> impl Iterator<Item = &'static str> {
        STALL_FLAG_NAMES
            .into_iter()
            .enumerate()
            .filter(move |(bit, _)| self.0 & (1 << bit) != 0)
            .map(|(_, name)| name)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PresentPath {
    pub gesture_mode: bool,
    pub pending_material_motion: bool,
    pub presents_with_transaction: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Handoff {
    pub uses_chrome_surfaces: bool,
    pub chrome_surfaces_bound: bool,
    pub observing_commit: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Renderer {
    pub presentation: &'static str,
    pub path: PresentPath,
    pub handoff: Handoff,
    pub unpresented_frames: u32,
    pub unavailable_drawables: u64,
    pub deferred_presents_pending: u32,
    pub deferred_presents_presented: u64,
    pub deferred_presents_superseded: u64,
    pub link_frames_deferred: u64,
    pub composited_frames: u64,
    pub composited_live: u32,
    pub composited_placed: u32,
}

impl Renderer {
    fn json(&self) -> Value {
        serde_json::json!({
            "presentation": self.presentation,
            "gesture_mode": self.path.gesture_mode,
            "pending_material_motion": self.path.pending_material_motion,
            "presents_with_transaction": self.path.presents_with_transaction,
            "uses_chrome_surfaces": self.handoff.uses_chrome_surfaces,
            "chrome_surfaces_bound": self.handoff.chrome_surfaces_bound,
            "observing_commit": self.handoff.observing_commit,
            "unpresented_frames": self.unpresented_frames,
            "unavailable_drawables": self.unavailable_drawables,
            "deferred_presents_pending": self.deferred_presents_pending,
            "deferred_presents_presented": self.deferred_presents_presented,
            "deferred_presents_superseded": self.deferred_presents_superseded,
            "link_frames_deferred": self.link_frames_deferred,
            "composited_frames": self.composited_frames,
            "composited_live": self.composited_live,
            "composited_placed": self.composited_placed,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AppFocus {
    pub gpui_active: bool,
    pub ardia_focused: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Health {
    pub platform: PlatformFocus,
    pub presenting: Presenting,
    pub focus: AppFocus,
    pub queued_keys: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frames {
    pub count: u64,
    pub last_ns: u64,
}

#[derive(Clone, Copy, Debug)]
struct Row {
    window: u64,
    category: Option<Category>,
    health: Health,
    frames: Frames,
}

#[derive(Clone)]
pub struct Table {
    rows: Vec<Row>,
}

impl Default for Table {
    fn default() -> Self {
        Self::new()
    }
}

impl Table {
    pub const fn new() -> Self {
        Self { rows: Vec::new() }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn opened(&mut self, window: u64, category: Category) -> bool {
        match self.row(window) {
            Some(row) => {
                row.category = Some(category);
                row.frames.count > 0
            }
            None => {
                self.rows.push(Row {
                    window,
                    category: Some(category),
                    health: Health::default(),
                    frames: Frames::default(),
                });
                false
            }
        }
    }

    pub fn closed(&mut self, window: u64) {
        self.rows.retain(|row| row.window != window);
    }

    pub fn update(&mut self, window: u64, change: impl FnOnce(&mut Health)) -> bool {
        match self.row(window) {
            Some(row) => {
                change(&mut row.health);
                true
            }
            None => false,
        }
    }

    pub fn set_focused(&mut self, focused: Option<u64>) {
        for row in &mut self.rows {
            row.health.focus.ardia_focused = Some(row.window) == focused;
        }
    }

    pub fn presented(&mut self, window: u64, at_ns: u64) {
        if self.row(window).is_none() {
            self.rows.push(Row {
                window,
                category: None,
                health: Health::default(),
                frames: Frames::default(),
            });
        }
        if let Some(row) = self.row(window).filter(|row| at_ns > row.frames.last_ns) {
            row.frames.count = row.frames.count.saturating_add(1);
            row.frames.last_ns = at_ns;
        }
    }

    pub fn category(&self, window: u64) -> Option<Category> {
        self.find(window).and_then(|row| row.category)
    }

    pub fn snapshot(&self, window: u64, now_ns: u64) -> Option<Map<String, Value>> {
        self.find(window)
            .filter(|row| row.category.is_some())
            .map(|row| describe(row, now_ns))
    }

    pub fn all(&self, now_ns: u64) -> Vec<Map<String, Value>> {
        let mut rows: Vec<&Row> = self
            .rows
            .iter()
            .filter(|row| row.category.is_some())
            .collect();
        rows.sort_by_key(|row| {
            Category::ALL
                .iter()
                .position(|category| Some(*category) == row.category)
        });
        rows.into_iter()
            .map(|row| {
                let mut described = describe(row, now_ns);
                described.insert(
                    "renderer".into(),
                    row.health
                        .presenting
                        .renderer
                        .as_ref()
                        .map_or(Value::Null, Renderer::json),
                );
                described
            })
            .collect()
    }

    fn find(&self, window: u64) -> Option<&Row> {
        self.rows.iter().find(|row| row.window == window)
    }

    fn row(&mut self, window: u64) -> Option<&mut Row> {
        self.rows.iter_mut().find(|row| row.window == window)
    }
}

fn describe(row: &Row, now_ns: u64) -> Map<String, Value> {
    let Health {
        platform,
        presenting,
        focus,
        queued_keys,
    } = row.health;
    let drawn = row.frames.count > 0;
    let last_frame_age_ms = drawn.then(|| now_ns.saturating_sub(row.frames.last_ns) / 1_000_000);
    Map::from_iter([
        (
            "category".into(),
            row.category.map_or("unknown", Category::name).into(),
        ),
        ("platform_key".into(), platform.key.into()),
        ("platform_main".into(), platform.main.into()),
        ("gpui_active".into(), focus.gpui_active.into()),
        ("ardia_focused".into(), focus.ardia_focused.into()),
        ("visible".into(), platform.visible.into()),
        (
            "display_link_attached".into(),
            presenting.display_link_attached.into(),
        ),
        (
            "drawables_parked".into(),
            presenting.drawables_parked.into(),
        ),
        (
            "pending_presents".into(),
            presenting.pending_presents.into(),
        ),
        (
            "stall_recoveries".into(),
            presenting.stall_recoveries.into(),
        ),
        ("stalled_with".into(), presenting.stalled_with.0.into()),
        ("first_frame_drawn".into(), drawn.into()),
        ("frame_count".into(), row.frames.count.into()),
        ("last_frame_age_ms".into(), last_frame_age_ms.into()),
        ("queued_keys".into(), queued_keys.into()),
    ])
}
