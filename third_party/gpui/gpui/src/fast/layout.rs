//! Taffy layout nodes retained across frames, and the style fingerprint that decides whether a retained node can be left alone.

use crate::{
    AbsoluteLength, App, AvailableSpace, DefiniteLength, GridTemplate, LayoutId, Length, Pixels,
    Size, Style, Window,
    fast::stats::LayoutStats,
    taffy::{CompactStyle, LayoutArena, MeasureFn, TaffyLayoutEngine, ToTaffy as _},
    util::round_to_device_pixel,
};
use collections::{FxHashMap, FxHashSet, FxHasher};
use smallvec::SmallVec;
use std::{
    any::Any,
    cell::{Cell, RefCell},
    hash::Hasher as _,
    mem,
    num::NonZeroU16,
    rc::Rc,
};

/// What a Taffy call that cannot fail by construction panics with, as
/// upstream's layout engine does.
const EXPECT_MESSAGE: &str = "we should avoid taffy layout errors by construction if possible";

struct RetainedSlot {
    key: u64,
    active: bool,
    last_walk_pos: u32,
    node: RetainedNode,
}

#[derive(Default)]
struct RetainedTable {
    slots: Vec<RetainedSlot>,
    free: Vec<u32>,
    by_key: FxHashMap<u64, u32>,
    last_walk: Vec<(u64, u32)>,
    next_walk: Vec<(u64, u32)>,
    walk_cursor: usize,
    walk_diverged: bool,
}

impl RetainedTable {
    #[inline(always)]
    fn len(&self) -> usize {
        self.by_key.len()
    }

    #[inline(always)]
    fn get(&self, key: &u64) -> Option<&RetainedNode> {
        let &idx = self.by_key.get(key)?;
        Some(&self.slots[idx as usize].node)
    }

    #[inline(always)]
    fn get_mut_by_key(&mut self, key: &u64) -> Option<&mut RetainedNode> {
        let &idx = self.by_key.get(key)?;
        Some(&mut self.slots[idx as usize].node)
    }

    #[inline(always)]
    fn get_mut(&mut self, key: &u64) -> Option<&mut RetainedNode> {
        let k = *key;
        if let Some(&(pred_key, pred_idx)) = self.last_walk.get(self.walk_cursor)
            && pred_key == k
        {
            let idx = pred_idx as usize;
            if let Some(slot) = self.slots.get(idx)
                && slot.active
                && slot.key == k
            {
                self.walk_cursor += 1;
                let slot = &mut self.slots[idx];
                if self.walk_diverged {
                    slot.last_walk_pos = self.next_walk.len() as u32;
                    self.next_walk.push((k, pred_idx));
                }
                return Some(&mut slot.node);
            }
        }
        self.get_mut_miss(k)
    }

    #[cold]
    #[inline(never)]
    fn get_mut_miss(&mut self, k: u64) -> Option<&mut RetainedNode> {
        let &idx = self.by_key.get(&k)?;
        if !self.walk_diverged {
            self.walk_diverged = true;
            self.next_walk.clear();
            self.next_walk
                .extend_from_slice(&self.last_walk[..self.walk_cursor]);
        }
        let slot = &mut self.slots[idx as usize];
        let resync = (slot.last_walk_pos as usize).saturating_add(1);
        if resync <= self.last_walk.len() {
            self.walk_cursor = resync;
        }
        slot.last_walk_pos = self.next_walk.len() as u32;
        self.next_walk.push((k, idx));
        Some(&mut slot.node)
    }

    fn insert(&mut self, key: u64, node: RetainedNode) {
        if !self.walk_diverged {
            self.walk_diverged = true;
            self.next_walk.clear();
            self.next_walk
                .extend_from_slice(&self.last_walk[..self.walk_cursor]);
        }
        let pos = self.next_walk.len() as u32;
        let idx = if let Some(&existing) = self.by_key.get(&key) {
            self.slots[existing as usize] = RetainedSlot {
                key,
                active: true,
                last_walk_pos: pos,
                node,
            };
            existing
        } else if let Some(reused) = self.free.pop() {
            self.slots[reused as usize] = RetainedSlot {
                key,
                active: true,
                last_walk_pos: pos,
                node,
            };
            self.by_key.insert(key, reused);
            reused
        } else {
            let new_idx = u32::try_from(self.slots.len()).expect("retained node table exhausted");
            self.slots.push(RetainedSlot {
                key,
                active: true,
                last_walk_pos: pos,
                node,
            });
            self.by_key.insert(key, new_idx);
            new_idx
        };
        self.next_walk.push((key, idx));
    }

    fn values(&self) -> impl Iterator<Item = &RetainedNode> {
        self.by_key
            .values()
            .map(|&idx| &self.slots[idx as usize].node)
    }

    fn retain(&mut self, mut f: impl FnMut(&u64, &mut RetainedNode) -> bool) {
        let slots = &mut self.slots;
        let free = &mut self.free;
        self.by_key.retain(|&key, &mut idx| {
            let slot = &mut slots[idx as usize];
            if f(&key, &mut slot.node) {
                true
            } else {
                slot.active = false;
                slot.node.measurement = None;
                slot.node.measure_log = None;
                slot.node.direct_ascii_slot = None;
                free.push(idx);
                false
            }
        });
    }

    #[inline(always)]
    fn end_frame(&mut self) {
        if self.walk_diverged {
            mem::swap(&mut self.last_walk, &mut self.next_walk);
            self.next_walk.clear();
            self.walk_diverged = false;
        } else if self.walk_cursor != self.last_walk.len() {
            self.last_walk.truncate(self.walk_cursor);
        }
        self.walk_cursor = 0;
    }
}

/// The retained half of a [`TaffyLayoutEngine`]: the nodes it keeps from one
/// frame to the next, what it needs to tell whether a frame can leave them
/// alone, and the counters describing the work it did.
#[derive(Default)]
pub(crate) struct LayoutRetention {
    /// Nodes surviving from earlier frames, keyed by their position in the
    /// element tree. `push_layout_key` derives the keys.
    retained: RetainedTable,
    /// Nodes allocated this frame that are not retained, because the caller had
    /// no key for them or because their key was already claimed. Released at
    /// the end of the frame, which is what used to happen to every node.
    transient: Vec<LayoutId>,
    /// Styles as the element requested them, for the few nodes whose style
    /// Taffy no longer holds verbatim because [`TaffyLayoutEngine::stretch_auto_size_to_fill`]
    /// rewrote it. Without this, every frame would compare an unstretched
    /// request against a stretched style, find a difference, and dirty the
    /// window root.
    unstretched_styles: FxHashMap<LayoutId, CompactStyle>,
    /// Incremented once per frame; stamped onto nodes as they are claimed.
    frame: u64,
    /// How many retained entries have been claimed so far this frame. When it
    /// matches the size of `retained` at the end of the frame, nothing has been
    /// orphaned and the sweep can be skipped entirely.
    claimed_this_frame: usize,
    saved_claims: Vec<u64>,
    /// The keys claimed while [`TaffyLayoutEngine::record_claimed_keys`] is
    /// recording, for a retained subtree to keep its nodes by. See
    /// [`crate::fast::retained`].
    claimed_key_log: Vec<u64>,
    /// How many recordings are open, nested retained subtrees each having one.
    open_key_recordings: usize,
    pub(crate) stats: LayoutStats,
    /// Whether to time layout and measurements. See [`LayoutStats`].
    pub(crate) timed: bool,
    /// Counts every write that changes what a layout computes: a node created,
    /// a style or a child list rewritten, a measurement that no longer
    /// stands. A subtree laid out again without any of these has the layout
    /// it had. See [`TaffyLayoutEngine::layout_changes`].
    layout_changes: u64,
    /// Counts the measured nodes given a new measurement to take. Their
    /// measurement has to be taken again, since what it produces lives in
    /// state the element made afresh, though it is expected to come out as
    /// before. See [`TaffyLayoutEngine::remeasures`].
    remeasures: u64,
    /// The [`layout_fingerprint`] of the default style, which every text leaf
    /// asks for, under the rem size and scale factor it was taken at.
    default_fingerprint: Option<(Pixels, f32, u64)>,
    /// The leaves the layout being computed measured, kept between
    /// computations so that its table is not allocated for each one. See
    /// [`settle_measured_leaves`].
    pub(crate) measured_leaves: MeasuredLeaves,
    /// Measured nodes claimed again this frame after going unclaimed, that
    /// took over an earlier element's measurement instead of being measured.
    /// Taffy can answer for them from its cache, so nothing records them in
    /// `measured_leaves`, and what they carried may have been measured at
    /// another width elsewhere in the meantime. See [`settle_measured_leaves`].
    carried_leaves: Vec<taffy::NodeId>,
    /// Measured nodes given a new closure this frame and left clean for what
    /// their [`MeasureLog`] vouches for, to be measured with it before they
    /// are laid out. See [`replay_pending_measures`].
    pending_replays: Vec<(LayoutId, Rc<MeasureLog>)>,
    /// How many list rows are being laid out, nested. See
    /// [`RetainedNode::lingers`].
    list_rows: usize,
    /// Nodes another node took a child from. Taffy detaches a child from its
    /// old parent when a new one is given it, so the old parent no longer
    /// holds the tree it was laid out with. Requesting it again writes its
    /// children back, but a subtree kept without being requested would keep
    /// it as it is, so [`TaffyLayoutEngine::try_keep_retained`] refuses one
    /// holding any of these.
    robbed_parents: FxHashSet<LayoutId>,
    /// Whether a child taken from a node that claimed it earlier in the same
    /// frame has been reported. See [`TaffyLayoutEngine::set_children`].
    #[cfg(debug_assertions)]
    reported_double_parent: bool,
}

/// How many frames a node of a list row is kept unclaimed before it is
/// released. See [`RetainedNode::lingers`].
const LIST_ROW_NODE_LINGER_FRAMES: u64 = 240;

/// How many nodes of unclaimed list rows are kept at most, the youngest
/// first. The age limit alone lets a list that shows new rows on every frame,
/// as one following its tail or flung by a wheel does, keep the nodes of 240
/// frames of rows: tens of thousands, a hundred megabytes or more, which the
/// tree's storage grows to hold, each doubling a reallocation inside one
/// frame's layout. The rows last laid out, those a layer shows and those
/// around them, are the ones a repaint or a scroll back asks for again.
pub(crate) const LIST_ROW_NODE_LINGER_MAX: usize = 1024;

/// The age below which unclaimed row nodes are kept in `frame`: at most
/// [`LIST_ROW_NODE_LINGER_FRAMES`], and less while keeping every node that
/// young would keep more than [`LIST_ROW_NODE_LINGER_MAX`] of them.
fn row_node_linger_frames(retained: &RetainedTable, frame: u64) -> u64 {
    let mut by_age = [0_usize; LIST_ROW_NODE_LINGER_FRAMES as usize];
    for node in retained.values().filter(|node| node.lingers) {
        let age = frame - node.claimed_in_frame;
        if age > 0
            && let Some(count) = by_age.get_mut(age as usize)
        {
            *count += 1;
        }
    }
    let mut kept = 0_usize;
    let mut limit = 1;
    for (age, count) in by_age.iter().enumerate().skip(1) {
        kept += count;
        if kept > LIST_ROW_NODE_LINGER_MAX {
            return limit;
        }
        limit = age as u64 + 1;
    }
    LIST_ROW_NODE_LINGER_FRAMES
}

impl LayoutRetention {
    #[inline(always)]
    pub(crate) fn can_skip_clean_root_compute(&self) -> bool {
        !self.timed
            && self.pending_replays.is_empty()
            && self.measured_leaves.0.is_empty()
            && self.carried_leaves.is_empty()
    }
}

/// The leaves a layout computation measured, each with the width it was last
/// measured at: the width it was given, or the definite width it was offered,
/// or none when it was asked for its content size.
#[derive(Default)]
pub(crate) struct MeasuredLeaves(FxHashMap<taffy::NodeId, Option<Pixels>>);

impl MeasuredLeaves {
    /// Records that Taffy measured `node` under these constraints, replacing
    /// whatever it was measured at before in this computation.
    #[inline]
    pub(crate) fn note(
        &mut self,
        node: taffy::NodeId,
        known_dimensions: Size<Option<Pixels>>,
        available_space: Size<AvailableSpace>,
    ) {
        let width = known_dimensions.width.or(match available_space.width {
            AvailableSpace::Definite(width) => Some(width),
            AvailableSpace::MinContent | AvailableSpace::MaxContent => None,
        });
        self.0.insert(node, width);
    }
}

/// Measures again, at the size it was laid out at, every leaf whose last
/// measurement in the layout just computed was taken at another width.
///
/// A measured leaf keeps what its last measurement produced, and that is what
/// it paints: text paints the lines it was last shaped into. Upstream lays
/// every node out afresh each frame, and Taffy's last question to a leaf is the
/// one that places it, at the width it ends up with. A retained node keeps the
/// layout Taffy placed it at, and Taffy answers that question from its cache,
/// while it can still ask the leaf for its size under other constraints when a
/// node above it is laid out again. Two such questions can even take turns
/// evicting each other from the one cache slot they share, so the leaf is
/// measured again each time it is asked. Its last measurement is then a probe:
/// a `flex_1` text whose row is sized to its content is measured at width zero,
/// and painted one glyph to a line in the box it was laid out in.
///
/// Leaves claimed again after going unclaimed that carried an earlier
/// element's measurement over (see
/// [`TaffyLayoutEngine::request_carried_measured_layout`]) are settled too
/// once a computation under them runs. A lingering list row's node keeps
/// Taffy's cache from its last place, so Taffy lays it out at that width
/// without measuring it, while text kept across frames may have been measured
/// at another width elsewhere in between (moved to another row, then back).
/// What they were last measured at is not known to this function, so they are
/// measured at their final size, which costs a comparison when it stands.
pub(crate) fn settle_measured_leaves(
    engine: &mut TaffyLayoutEngine,
    root: taffy::NodeId,
    window: &mut Window,
    cx: &mut App,
) {
    if engine.retention.measured_leaves.0.is_empty() && engine.retention.carried_leaves.is_empty() {
        return;
    }
    let mut leaves = mem::take(&mut engine.retention.measured_leaves);
    let scale_factor = window.scale_factor();
    let mut settled_carried = Vec::new();
    if !engine.retention.carried_leaves.is_empty() {
        let mut carried = mem::take(&mut engine.retention.carried_leaves);
        carried.retain(|node| {
            // Measured in this computation: the loop below settles it already.
            if leaves.0.contains_key(node) {
                return false;
            }
            // Under another root: left for the computation that lays it out.
            if !is_under(&engine.taffy, *node, root) {
                return true;
            }
            settled_carried.push(*node);
            false
        });
        engine.retention.carried_leaves = carried;
    }
    for (node, width) in leaves.0.drain() {
        settle_measured_leaf(engine, node, width, scale_factor, window, cx);
    }
    for node in settled_carried {
        settle_measured_leaf(engine, node, None, scale_factor, window, cx);
    }
    engine.retention.measured_leaves = leaves;
}

/// Measures `node` again at the size it was laid out at, unless `last_width`
/// says it was last measured at that width already.
///
/// `last_width` is `None` when that width is not known, as for a leaf last
/// asked for its content size (see [`MeasuredLeaves`]): it is then always
/// measured.
fn settle_measured_leaf(
    engine: &mut TaffyLayoutEngine,
    node: taffy::NodeId,
    last_width: Option<Pixels>,
    scale_factor: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let Ok(layout) = engine.taffy.layout(node) else {
        return;
    };
    let content = Size {
        width: Pixels(
            (layout.size.width
                - layout.padding.left
                - layout.padding.right
                - layout.border.left
                - layout.border.right)
                .max(0.)
                / scale_factor,
        ),
        height: Pixels(
            (layout.size.height
                - layout.padding.top
                - layout.padding.bottom
                - layout.border.top
                - layout.border.bottom)
                .max(0.)
                / scale_factor,
        ),
    };
    if last_width == Some(content.width) {
        return;
    }
    let Some(context) = engine.taffy.get_node_context_mut(node) else {
        return;
    };
    engine.retention.stats.measure_calls += 1;
    context(
        Size {
            width: Some(content.width),
            height: Some(content.height),
        },
        Size {
            width: AvailableSpace::Definite(content.width),
            height: AvailableSpace::Definite(content.height),
        },
        window,
        cx,
    );
}

/// Whether `node` is `root` or lies under it.
fn is_under(taffy: &LayoutArena, mut node: taffy::NodeId, root: taffy::NodeId) -> bool {
    loop {
        if node == root {
            return true;
        }
        match taffy.parent(node) {
            Some(parent) => node = parent,
            None => return false,
        }
    }
}

/// A node kept from one frame to the next, alongside enough of the request
/// that produced it to tell whether this frame can leave it alone.
///
/// Taffy caches layout results per node and discards that cache for a node and
/// all of its ancestors whenever the node is dirtied. Every mutating call —
/// `set_style`, `set_children`, `set_node_context` — dirties unconditionally,
/// so keeping nodes across frames is worth nothing on its own: the value comes
/// from *not writing* to them, which is only possible by remembering what the
/// previous frame asked for and comparing against it first.
struct RetainedNode {
    id: LayoutId,
    /// Frame in which this node was last claimed. A node that goes a whole
    /// frame unclaimed has left the element tree and is released.
    claimed_in_frame: u64,
    /// Whether the node measures its own size.
    measured: bool,
    /// [`layout_fingerprint`] of the style the node was last asked for. While
    /// the request is the same, converting it to a Taffy style and comparing
    /// that against the node's is work with only one possible outcome.
    style_fingerprint: u64,
    uses_rems: bool,
    /// What the element measuring this node left for the next frame's element
    /// to take its measurement over from. See
    /// [`TaffyLayoutEngine::request_retained_carried_measured_layout`].
    measurement: Option<Rc<dyn Any>>,
    /// The sizes Taffy has taken from the node since it was last dirtied,
    /// for a new measurement to be checked against. See [`MeasureLog`].
    measure_log: Option<Rc<MeasureLog>>,
    /// Whether the node was claimed laying out a list row, and is kept for
    /// [`LIST_ROW_NODE_LINGER_FRAMES`] after it goes unclaimed. A list lays
    /// out only the rows it shows, or, on a scroll layer, those it paints
    /// ahead of the viewport, so a row scrolled out and back in again would
    /// otherwise be laid out, and its text shaped, from scratch. It stays
    /// set when the node is claimed again elsewhere: a view in a row that
    /// moved is laid out again as the list prepaints the row, outside the
    /// row's own layout, and its nodes are still the row's.
    lingers: bool,
    direct_ascii_slot: Option<NonZeroU16>,
}

/// The measurements Taffy took of one measured node since the node was last
/// dirtied: the constraints of each and the size it came out at, in the
/// order they were last taken.
///
/// Taffy caches a node's sizes under the constraints it computed them for,
/// and reuses them until the node is dirtied. Any size it holds for the node
/// was computed from one of these measurements, so a new measurement giving
/// the same size under every one of them would leave all of it — the node's
/// cache and those above it — exactly as it is. Recording stops, and the log
/// can no longer vouch for anything, once it has more entries than a node
/// measured under steady constraints ever needs.
#[derive(Default)]
pub(crate) struct MeasureLog {
    entries: RefCell<SmallVec<[MeasureLogEntry; 4]>>,
    overflowed: Cell<bool>,
}

/// One measurement in a [`MeasureLog`]: the known dimensions and available
/// space it was taken under, and the size it gave.
type MeasureLogEntry = (Size<Option<Pixels>>, Size<AvailableSpace>, Size<Pixels>);

/// How many measurements a [`MeasureLog`] keeps before giving up. Taffy
/// caches ten results per node.
const MEASURE_LOG_CAPACITY: usize = 16;

impl MeasureLog {
    fn clear(&self) {
        self.overflowed.set(false);
        self.entries.borrow_mut().clear();
    }

    fn record(
        &self,
        known: Size<Option<Pixels>>,
        available: Size<AvailableSpace>,
        size: Size<Pixels>,
    ) {
        if self.overflowed.get() {
            return;
        }
        let mut entries = self.entries.borrow_mut();
        if let Some(ix) = entries
            .iter()
            .position(|(k, a, _)| *k == known && *a == available)
        {
            entries.remove(ix);
        } else if entries.len() == MEASURE_LOG_CAPACITY {
            self.overflowed.set(true);
            entries.clear();
            return;
        }
        entries.push((known, available, size));
    }

    /// Whether `measure` gives every recorded size under the constraints it
    /// was recorded under. The measurements are taken again in the order they
    /// were last taken, so what `measure` keeps of them is what the last one
    /// left, as it would be had Taffy taken them.
    fn replays(
        &self,
        measure: &mut impl FnMut(
            Size<Option<Pixels>>,
            Size<AvailableSpace>,
            &mut Window,
            &mut App,
        ) -> Size<Pixels>,
        stats: &mut LayoutStats,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if self.overflowed.get() {
            return false;
        }
        let entries = self.entries.borrow();
        !entries.is_empty()
            && entries.iter().all(|(known, available, size)| {
                stats.measure_calls += 1;
                measure(*known, *available, window, cx) == *size
            })
    }

    /// Whether the log holds every size Taffy took from its node since the
    /// node was last dirtied: it has some, and did not give up recording.
    fn vouches(&self) -> bool {
        !self.overflowed.get() && !self.entries.borrow().is_empty()
    }

    /// `measure`, boxed for a node, recording what it measures into `log`.
    fn logged(
        log: &Rc<MeasureLog>,
        mut measure: impl FnMut(
            Size<Option<Pixels>>,
            Size<AvailableSpace>,
            &mut Window,
            &mut App,
        ) -> Size<Pixels>
        + 'static,
    ) -> Box<MeasureFn> {
        let log = log.clone();
        Box::new(move |known, available, window: &mut Window, cx: &mut App| {
            let size = measure(known, available, window, cx);
            log.record(known, available, size);
            size
        })
    }
}

/// What an element made of the measurement the node it lays out was left
/// with. See [`TaffyLayoutEngine::request_retained_carried_measured_layout`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Adopted {
    /// The measurement does not stand for this element.
    No,
    /// The element took the measurement over, and measures the node from now
    /// on: it differs from the element before it in something measuring it
    /// again would use.
    Measurement,
    /// The element took the measurement over, and the node's closure measures
    /// it as its own would: the node is left as it is.
    Node,
}

/// What [`TaffyLayoutEngine::claim`] found for an element's key.
enum Claim<'a> {
    /// A node from an earlier frame, now claimed for this one.
    Reused(u64, &'a mut RetainedNode),
    /// No node yet; one should be allocated and retained under this key.
    Vacant(u64),
    /// No node may be retained for this element: either it has no key, or
    /// another element already claimed the one it has.
    Unkeyed,
}

const DUPLICATE_KEY_SALT: u64 = 0xD6E8_FEB8_6659_FD93;
const FAST_FINGERPRINT_SALT: u64 = 0x517C_C1B7_2722_0A95;

struct CarriedMeasureCell<S, M> {
    inner: RefCell<(S, M)>,
    log: MeasureLog,
}

const DIRECT_ASCII_SLOT_CAPACITY: usize = 1024;
const DIRECT_ASCII_SLOT_INIT_CAPACITY: usize = 256;

struct DirectAsciiSlotEntry {
    inputs: crate::DirectAsciiMeasureInputs,
    log: MeasureLog,
}

#[derive(Default)]
struct DirectAsciiSlotSlab {
    entries: Vec<Option<DirectAsciiSlotEntry>>,
    free: Vec<u16>,
}

thread_local! {
    static DIRECT_ASCII_SLOTS: RefCell<DirectAsciiSlotSlab> =
        RefCell::new(DirectAsciiSlotSlab::default());
}

struct DirectAsciiSlotGuard<const SLOT: usize>;

impl<const SLOT: usize> DirectAsciiSlotGuard<SLOT> {
    #[inline(always)]
    fn touch(&self) {}
}

impl<const SLOT: usize> Drop for DirectAsciiSlotGuard<SLOT> {
    #[inline]
    fn drop(&mut self) {
        release_direct_ascii_slot(SLOT as u16);
    }
}

const _: () = assert!(mem::size_of::<DirectAsciiSlotGuard<0>>() == 0);

fn alloc_direct_ascii_slot(
    inputs: crate::DirectAsciiMeasureInputs,
) -> Result<u16, crate::DirectAsciiMeasureInputs> {
    DIRECT_ASCII_SLOTS.with(|cell| {
        let mut slab = cell.borrow_mut();
        if let Some(slot) = slab.free.pop() {
            slab.entries[slot as usize] = Some(DirectAsciiSlotEntry {
                inputs,
                log: MeasureLog::default(),
            });
            return Ok(slot);
        }
        if slab.entries.len() >= DIRECT_ASCII_SLOT_CAPACITY {
            return Err(inputs);
        }
        if slab.entries.is_empty() {
            slab.entries.reserve(DIRECT_ASCII_SLOT_INIT_CAPACITY);
            slab.free.reserve(DIRECT_ASCII_SLOT_CAPACITY);
        }
        let slot = slab.entries.len() as u16;
        slab.entries.push(Some(DirectAsciiSlotEntry {
            inputs,
            log: MeasureLog::default(),
        }));
        Ok(slot)
    })
}

fn release_direct_ascii_slot(slot: u16) {
    let dropped = DIRECT_ASCII_SLOTS
        .try_with(|cell| {
            let mut slab = cell.borrow_mut();
            let entry = slab.entries.get_mut(slot as usize).and_then(Option::take);
            if entry.is_some() {
                slab.free.push(slot);
            }
            entry
        })
        .ok()
        .flatten();
    drop(dropped);
}

#[inline]
fn direct_ascii_slot_matches_fields(
    slot: usize,
    text: &crate::SharedString,
    white_space: crate::WhiteSpace,
    font_id: crate::FontId,
    font_size: Pixels,
    line_height: Pixels,
    font_generation: usize,
) -> bool {
    DIRECT_ASCII_SLOTS.with(|cell| {
        cell.borrow()
            .entries
            .get(slot)
            .and_then(Option::as_ref)
            .is_some_and(|entry| {
                crate::direct_ascii_fields_match(
                    text,
                    white_space,
                    font_id,
                    font_size,
                    line_height,
                    font_generation,
                    &entry.inputs,
                )
            })
    })
}

#[inline]
fn direct_ascii_slot_matches(slot: usize, inputs: &crate::DirectAsciiMeasureInputs) -> bool {
    DIRECT_ASCII_SLOTS.with(|cell| {
        cell.borrow()
            .entries
            .get(slot)
            .and_then(Option::as_ref)
            .is_some_and(|entry| crate::direct_ascii_inputs_match(inputs, &entry.inputs))
    })
}

fn update_direct_ascii_slot(slot: usize, inputs: crate::DirectAsciiMeasureInputs, clear_log: bool) {
    let old = DIRECT_ASCII_SLOTS.with(|cell| {
        let mut slab = cell.borrow_mut();
        let entry = slab.entries[slot]
            .as_mut()
            .expect("live direct ascii measure slot");
        if clear_log {
            entry.log.clear();
        }
        mem::replace(&mut entry.inputs, inputs)
    });
    drop(old);
}

fn replays_direct_ascii_slot(
    slot: usize,
    inputs: &crate::DirectAsciiMeasureInputs,
    stats: &mut LayoutStats,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let entries: SmallVec<[MeasureLogEntry; 4]> = DIRECT_ASCII_SLOTS.with(|cell| {
        let slab = cell.borrow();
        let Some(entry) = slab.entries.get(slot).and_then(Option::as_ref) else {
            return SmallVec::new();
        };
        if entry.log.overflowed.get() {
            return SmallVec::new();
        }
        entry.log.entries.borrow().clone()
    });
    !entries.is_empty()
        && entries.iter().all(|&(known, available, size)| {
            stats.measure_calls += 1;
            crate::measure_direct_ascii(inputs, known, available, window, cx) == size
        })
}

fn measure_direct_ascii_slot(
    slot: usize,
    known: Size<Option<Pixels>>,
    available: Size<AvailableSpace>,
    window: &mut Window,
    cx: &mut App,
) -> Size<Pixels> {
    let inputs = DIRECT_ASCII_SLOTS.with(|cell| {
        cell.borrow().entries[slot]
            .as_ref()
            .expect("live direct ascii measure slot")
            .inputs
            .clone()
    });
    let size = crate::measure_direct_ascii(&inputs, known, available, window, cx);
    DIRECT_ASCII_SLOTS.with(|cell| {
        if let Some(entry) = cell.borrow().entries.get(slot).and_then(Option::as_ref) {
            entry.log.record(known, available, size);
        }
    });
    size
}

fn make_direct_ascii_slot_fn<const SLOT: usize>() -> Box<MeasureFn> {
    let guard = DirectAsciiSlotGuard::<SLOT>;
    let closure = move |known, available, window: &mut Window, cx: &mut App| {
        guard.touch();
        measure_direct_ascii_slot(SLOT, known, available, window, cx)
    };
    debug_assert_eq!(mem::size_of_val(&closure), 0);
    Box::new(closure)
}

macro_rules! direct_ascii_slot_row {
    ($base:expr) => {
        [
            make_direct_ascii_slot_fn::<{ $base }>,
            make_direct_ascii_slot_fn::<{ $base + 1 }>,
            make_direct_ascii_slot_fn::<{ $base + 2 }>,
            make_direct_ascii_slot_fn::<{ $base + 3 }>,
            make_direct_ascii_slot_fn::<{ $base + 4 }>,
            make_direct_ascii_slot_fn::<{ $base + 5 }>,
            make_direct_ascii_slot_fn::<{ $base + 6 }>,
            make_direct_ascii_slot_fn::<{ $base + 7 }>,
            make_direct_ascii_slot_fn::<{ $base + 8 }>,
            make_direct_ascii_slot_fn::<{ $base + 9 }>,
            make_direct_ascii_slot_fn::<{ $base + 10 }>,
            make_direct_ascii_slot_fn::<{ $base + 11 }>,
            make_direct_ascii_slot_fn::<{ $base + 12 }>,
            make_direct_ascii_slot_fn::<{ $base + 13 }>,
            make_direct_ascii_slot_fn::<{ $base + 14 }>,
            make_direct_ascii_slot_fn::<{ $base + 15 }>,
        ]
    };
}

macro_rules! direct_ascii_slot_table {
    ($($row:expr),* $(,)?) => {
        [$(direct_ascii_slot_row!($row * 16)),*]
    };
}

static DIRECT_ASCII_SLOT_MAKERS: [[fn() -> Box<MeasureFn>; 16]; 64] = direct_ascii_slot_table!(
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49,
    50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63,
);

#[inline]
fn make_direct_ascii_slot_context(slot: u16) -> crate::taffy::NodeContext {
    let idx = slot as usize;
    let boxed = DIRECT_ASCII_SLOT_MAKERS[idx >> 4][idx & 15]();
    #[cfg(feature = "stacker")]
    let boxed = crate::taffy::StackSafe::new(boxed);
    boxed
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub(crate) fn request_direct_ascii_layout(
    window: &mut Window,
    text: &crate::SharedString,
    text_style: &Rc<crate::TextStyle>,
    font_id: crate::FontId,
    font_size: Pixels,
    line_height: Pixels,
    font_generation: usize,
    cx: &mut App,
) -> LayoutId {
    window.invalidator.debug_assert_prepaint();
    let rem_size = window.current_rem_size();
    let scale_factor = window.scale_factor();
    let key = crate::fast::layout_key::layout_key(window);
    let engine = window.layout_engine.as_mut().unwrap();
    engine.requested_this_frame += 1;
    let style_fingerprint = match engine.retention.default_fingerprint {
        Some((rem, scale, fingerprint)) if rem == rem_size && scale == scale_factor => fingerprint,
        _ => {
            let fingerprint = layout_fingerprint(&Style::default(), rem_size, scale_factor);
            engine.retention.default_fingerprint = Some((rem_size, scale_factor, fingerprint));
            fingerprint
        }
    };
    let mut slow_reuse = None;
    if let Some(k) = key {
        let frame = engine.retention.frame;
        if let Some(node) = engine.retention.retained.get_mut(&k)
            && node.claimed_in_frame != frame
            && node.measured
            && node.style_fingerprint == style_fingerprint
        {
            if let Some(slot_nz) = node.direct_ascii_slot {
                let slot = (slot_nz.get() - 1) as usize;
                if direct_ascii_slot_matches_fields(
                    slot,
                    text,
                    text_style.white_space,
                    font_id,
                    font_size,
                    line_height,
                    font_generation,
                ) && engine.taffy.has_context(node.id.into())
                {
                    let last_claimed = node.claimed_in_frame;
                    let id = node.id;
                    node.claimed_in_frame = frame;
                    node.lingers |= engine.retention.list_rows > 0;
                    engine.retention.claimed_this_frame += 1;
                    engine.retention.stats.nodes_reused += 1;
                    engine.retention.stats.measurements_kept += 1;
                    if engine.retention.open_key_recordings > 0 {
                        engine.retention.claimed_key_log.push(k);
                    }
                    if last_claimed.saturating_add(1) < frame {
                        engine.retention.carried_leaves.push(id.into());
                    }
                    return id;
                }
                slow_reuse = Some((k, slot, node.claimed_in_frame));
            } else if node.measurement.is_some() {
                engine.requested_this_frame -= 1;
                let inputs = crate::DirectAsciiMeasureInputs {
                    text: text.clone(),
                    text_style: text_style.clone(),
                    font_id,
                    font_size,
                    line_height,
                    font_generation,
                };
                return window.request_carried_measured_layout(
                    inputs,
                    crate::adopt_direct_ascii,
                    crate::forget_direct_ascii,
                    crate::measure_direct_ascii,
                    cx,
                );
            }
        }
    }
    request_direct_ascii_layout_slow(
        window,
        key,
        slow_reuse,
        style_fingerprint,
        rem_size,
        scale_factor,
        text,
        text_style,
        font_id,
        font_size,
        line_height,
        font_generation,
        cx,
    )
}

#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn request_direct_ascii_layout_slow(
    window: &mut Window,
    key: Option<u64>,
    slow_reuse: Option<(u64, usize, u64)>,
    style_fingerprint: u64,
    rem_size: Pixels,
    scale_factor: f32,
    text: &crate::SharedString,
    text_style: &Rc<crate::TextStyle>,
    font_id: crate::FontId,
    font_size: Pixels,
    line_height: Pixels,
    font_generation: usize,
    cx: &mut App,
) -> LayoutId {
    let inputs = crate::DirectAsciiMeasureInputs {
        text: text.clone(),
        text_style: text_style.clone(),
        font_id,
        font_size,
        line_height,
        font_generation,
    };
    let mut layout_engine = window.layout_engine.take().unwrap();
    let id = layout_engine.request_retained_direct_ascii_layout_slow(
        key,
        slow_reuse,
        style_fingerprint,
        rem_size,
        scale_factor,
        inputs,
        window,
        cx,
    );
    window.layout_engine = Some(layout_engine);
    id
}

impl TaffyLayoutEngine {
    /// How many nodes the tree is currently holding, retained and transient
    /// alike. Used by tests to check that retention does not leak.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn node_count(&self) -> usize {
        self.taffy.total_node_count()
    }

    #[inline]
    fn resolve_key(&self, key: Option<u64>) -> Option<u64> {
        let key = key?;
        let frame = self.retention.frame;
        match self.retention.retained.get(&key) {
            Some(node) if node.claimed_in_frame == frame => {
                let alt = key ^ DUPLICATE_KEY_SALT;
                match self.retention.retained.get(&alt) {
                    Some(alt_node) if alt_node.claimed_in_frame == frame => None,
                    _ => Some(alt),
                }
            }
            _ => Some(key),
        }
    }

    /// Takes the node retained under `key` for use in this frame.
    fn claim(&mut self, key: Option<u64>) -> Claim<'_> {
        let Some(key) = self.resolve_key(key) else {
            return Claim::Unkeyed;
        };
        let retention = &mut self.retention;
        let frame = retention.frame;
        let Some(node) = retention.retained.get_mut(&key) else {
            return Claim::Vacant(key);
        };
        node.claimed_in_frame = frame;
        node.lingers |= retention.list_rows > 0;
        retention.claimed_this_frame += 1;
        retention.stats.nodes_reused += 1;
        if retention.open_key_recordings > 0 {
            retention.claimed_key_log.push(key);
        }
        Claim::Reused(key, node)
    }

    /// Starts recording the keys of the nodes claimed or allocated from now
    /// on, returning where the recording starts. Recordings nest.
    pub(crate) fn record_claimed_keys(&mut self) -> usize {
        self.retention.open_key_recordings += 1;
        self.retention.claimed_key_log.len()
    }

    /// The keys an open recording saw since `start`, where the log was then.
    pub(crate) fn claimed_keys_since(&self, start: usize) -> &[u64] {
        let log = &self.retention.claimed_key_log;
        &log[start.min(log.len())..]
    }

    pub(crate) fn end_recording_claimed_keys(&mut self) {
        let retention = &mut self.retention;
        retention.open_key_recordings -= 1;
        if retention.open_key_recordings == 0 {
            retention.claimed_key_log.clear();
        }
    }

    pub(crate) fn finish_recording_claimed_keys(&mut self, start: usize) -> Vec<u64> {
        let retention = &mut self.retention;
        let keys = retention.claimed_key_log[start..].to_vec();
        retention.open_key_recordings -= 1;
        if retention.open_key_recordings == 0 {
            retention.claimed_key_log.clear();
        }
        keys
    }

    /// Keeps the nodes retained under `keys` for another frame without
    /// requesting them, for a subtree drawn from what it drew last frame
    /// rather than laid out again: they are there to be reused when it is
    /// built next. Keys already claimed this frame, or no longer retained,
    /// are passed over.
    pub(crate) fn keep_retained(&mut self, keys: &[u64]) {
        let retention = &mut self.retention;
        let frame = retention.frame;
        for key in keys {
            if let Some(node) = retention.retained.get_mut(key)
                && node.claimed_in_frame != frame
            {
                node.claimed_in_frame = frame;
                retention.claimed_this_frame += 1;
                if retention.open_key_recordings > 0 {
                    retention.claimed_key_log.push(*key);
                }
            }
        }
    }

    /// Takes over nodes claimed this frame by a layout request made before
    /// the one being recorded, as if it had claimed them itself: they are
    /// kept, and recorded as its own.
    pub(crate) fn adopt_claimed(&mut self, keys: &[u64]) {
        let retention = &mut self.retention;
        let frame = retention.frame;
        for key in keys {
            let Some(node) = retention.retained.get_mut(key) else {
                continue;
            };
            if node.claimed_in_frame != frame {
                node.claimed_in_frame = frame;
                retention.claimed_this_frame += 1;
            }
            if retention.open_key_recordings > 0 {
                retention.claimed_key_log.push(*key);
            }
        }
    }

    /// Keeps the nodes retained under `keys` for another frame, as
    /// [`Self::keep_retained`] does, but only if every one of them is still
    /// retained and unclaimed this frame; otherwise keeps none of them and
    /// returns false. A subtree whose layout is reused without being requested
    /// again needs all of its nodes, just as they were.
    /// The layouts last computed for the retained nodes `keys`, to tell once
    /// layout is computed again whether it changed them. See
    /// [`Self::layouts_unchanged`].
    pub(crate) fn retained_layouts(
        &self,
        keys: &[u64],
        layouts: &mut Vec<(LayoutId, taffy::Layout)>,
    ) {
        layouts.reserve(keys.len());
        layouts.extend(
            keys.iter()
                .filter_map(|key| self.retention.retained.get(key))
                .filter_map(|node| Some((node.id, *self.taffy.layout(node.id.into()).ok()?))),
        );
    }

    /// Whether computing layout at `root` reaches `id`. Element ancestry
    /// does not imply layout ancestry: list items and other children placed
    /// with `prepaint_as_root` belong to separate Taffy trees.
    pub(crate) fn layout_reaches(&self, root: LayoutId, id: LayoutId) -> bool {
        let root = root.into();
        let mut node = id.into();
        loop {
            if node == root {
                return true;
            }
            let Some(parent) = self.taffy.parent(node) else {
                return false;
            };
            node = parent;
        }
    }

    /// Whether the nodes [`Self::retained_layouts`] returned still have the
    /// layouts they had then.
    pub(crate) fn layouts_unchanged(&self, layouts: &[(LayoutId, taffy::Layout)]) -> bool {
        layouts.iter().all(|(id, layout)| {
            self.taffy
                .layout((*id).into())
                .is_ok_and(|now| now == layout)
        })
    }

    pub(crate) fn try_keep_retained(&mut self, keys: &[u64]) -> bool {
        let retention = &mut self.retention;
        let frame = retention.frame;
        let mut uses_rems = false;
        retention.saved_claims.clear();
        for key in keys {
            let Some(node) = retention.retained.get_mut(key).filter(|node| {
                node.claimed_in_frame != frame && !retention.robbed_parents.contains(&node.id)
            }) else {
                for (key, previous) in keys.iter().zip(retention.saved_claims.drain(..)) {
                    retention
                        .retained
                        .get_mut_by_key(key)
                        .unwrap()
                        .claimed_in_frame = previous;
                }
                return false;
            };
            uses_rems |= node.uses_rems;
            retention.saved_claims.push(node.claimed_in_frame);
            node.claimed_in_frame = frame;
        }
        if uses_rems {
            crate::geometry::note_rems_read();
        }
        if retention.open_key_recordings > 0 {
            retention.claimed_key_log.extend_from_slice(keys);
        }
        retention.claimed_this_frame += keys.len();
        retention.stats.nodes_reused += keys.len() as u64;
        true
    }

    /// Undoes [`Self::try_keep_retained`] for `keys`, so that the subtree can
    /// be laid out again after all this frame and claim its nodes itself.
    pub(crate) fn release_kept(&mut self, keys: &[u64]) {
        let retention = &mut self.retention;
        let frame = retention.frame;
        for key in keys {
            if let Some(node) = retention.retained.get_mut_by_key(key)
                && node.claimed_in_frame == frame
            {
                node.claimed_in_frame = frame.wrapping_sub(1);
                retention.claimed_this_frame -= 1;
                retention.stats.nodes_reused = retention.stats.nodes_reused.saturating_sub(1);
            }
        }
    }

    /// How many nodes allocated this frame are not retained. A subtree that
    /// allocated any cannot have its layout reused, since they go at the end
    /// of the frame.
    pub(crate) fn transient_count(&self) -> usize {
        self.retention.transient.len()
    }

    /// See [`LayoutRetention::layout_changes`] on the field.
    pub(crate) fn layout_changes(&self) -> u64 {
        self.retention.layout_changes
    }

    /// See [`LayoutRetention::remeasures`] on the field.
    pub(crate) fn remeasures(&self) -> u64 {
        self.retention.remeasures
    }

    /// Records a freshly allocated node under `key`, or as transient when there
    /// is no key to record it under.
    fn retain(
        &mut self,
        key: Option<u64>,
        id: LayoutId,
        measure_log: Option<Rc<MeasureLog>>,
        style_fingerprint: u64,
        uses_rems: bool,
    ) {
        let retention = &mut self.retention;
        let Some(key) = key else {
            retention.transient.push(id);
            return;
        };
        retention.retained.insert(
            key,
            RetainedNode {
                id,
                claimed_in_frame: retention.frame,
                measured: measure_log.is_some(),
                style_fingerprint,
                uses_rems,
                measurement: None,
                measure_log,
                lingers: retention.list_rows > 0,
                direct_ascii_slot: None,
            },
        );
        retention.claimed_this_frame += 1;
        if retention.open_key_recordings > 0 {
            retention.claimed_key_log.push(key);
        }
    }

    /// Brings a retained node's style up to date with `style`, converting and
    /// comparing it only when it is not the request the node was last given.
    fn requested_style_change(
        node: &mut RetainedNode,
        style: &Style,
        rem_size: Pixels,
        scale_factor: f32,
    ) -> Option<CompactStyle> {
        let fingerprint = layout_fingerprint(style, rem_size, scale_factor);
        if node.style_fingerprint == fingerprint {
            if node.uses_rems {
                crate::geometry::note_rems_read();
            }
            return None;
        }
        node.style_fingerprint = fingerprint;
        let (taffy_style, uses_rems) = converted_to_taffy(style, rem_size, scale_factor);
        node.uses_rems = uses_rems;
        Some(taffy_style)
    }

    fn apply_requested_style(
        &mut self,
        change: Option<CompactStyle>,
        id: LayoutId,
        style: &Style,
        rem_size: Pixels,
        scale_factor: f32,
    ) {
        if let Some(change) = change {
            self.apply_style(id, change);
        } else {
            self.retention.stats.style_compares += 1;
            // A field `layout_fingerprint` fails to read would leave the node
            // with a stale style whenever only that field changed, and nothing
            // would say so; debug builds compare in full to catch one.
            debug_assert!(
                self.retention
                    .unstretched_styles
                    .get(&id)
                    .unwrap_or_else(|| self.taffy.style(id.into()).expect(EXPECT_MESSAGE))
                    == &style.to_taffy(rem_size, scale_factor),
                "layout_fingerprint matched a style that converts differently; \
                 it has to read every field to_taffy does"
            );
        }
    }

    /// Writes `style` to a node, but only if it differs from what the node was
    /// last asked for.
    fn apply_style(&mut self, id: LayoutId, style: CompactStyle) {
        let retention = &mut self.retention;
        retention.stats.style_compares += 1;
        let previous = retention
            .unstretched_styles
            .get(&id)
            .unwrap_or_else(|| self.taffy.style(id.into()).expect(EXPECT_MESSAGE));
        if previous == &style {
            return;
        }
        // Taffy now holds exactly what was requested, so the stretched-style
        // bookkeeping no longer applies.
        retention.unstretched_styles.remove(&id);
        retention.stats.style_writes += 1;
        retention.layout_changes += 1;
        self.taffy
            .set_style(id.into(), style)
            .expect(EXPECT_MESSAGE);
    }

    /// Writes `children` to a retained node, but only if Taffy holds a
    /// different list. Comparing against Taffy rather than against the last
    /// request catches a child another node took since.
    #[inline(always)]
    fn apply_children(&mut self, id: LayoutId, children: &[LayoutId]) {
        let retention = &mut self.retention;
        if !retention.robbed_parents.is_empty() {
            retention.robbed_parents.remove(&id);
        }
        if self.taffy.children(id.into()).expect(EXPECT_MESSAGE)
            == LayoutId::to_taffy_slice(children)
        {
            return;
        }
        self.apply_children_changed(id, children);
    }

    #[cold]
    #[inline(never)]
    fn apply_children_changed(&mut self, id: LayoutId, children: &[LayoutId]) {
        self.retention.stats.children_writes += 1;
        self.retention.layout_changes += 1;
        self.set_children(id, children);
    }

    /// Gives `id` its `children`, noting each node a child is taken from in
    /// [`LayoutRetention::robbed_parents`].
    fn set_children(&mut self, id: LayoutId, children: &[LayoutId]) {
        let retention = &mut self.retention;
        self.taffy.set_children(
            id.into(),
            LayoutId::to_taffy_slice(children),
            |parent, _child| {
                let parent = LayoutId::from(parent);
                #[cfg(debug_assertions)]
                Self::report_double_parent(retention, parent, _child.into());
                retention.robbed_parents.insert(parent);
            },
        );
    }

    /// Reports, once, a child requested under two parents in the same frame.
    /// Each takes it from the other as it is requested, so both, and every
    /// node above them, are laid out again every frame.
    #[cfg(debug_assertions)]
    fn report_double_parent(retention: &mut LayoutRetention, parent: LayoutId, child: LayoutId) {
        if retention.reported_double_parent {
            return;
        }
        let frame = retention.frame;
        if retention
            .retained
            .values()
            .any(|node| node.id == parent && node.claimed_in_frame == frame)
        {
            retention.reported_double_parent = true;
            log::warn!(
                "layout node {child:?} was given to two parents in one frame; \
                 an element is passing the same LayoutId as a child twice"
            );
        }
    }

    /// Adds a self-measuring leaf to the layout tree as
    /// [`request_retained_measured_layout`] does, but lets the element
    /// take over the measurement of the node retained under `key`, rather
    /// than have it taken again.
    ///
    /// The element measuring the node last frame left what it measured from,
    /// `state`, there; `adopt` is given this element's and that one, and takes
    /// the measurement over if it still stands, in which case the node is not
    /// dirtied, and keeps what Taffy cached for it and the nodes above it.
    /// When `adopt` finds the node's measurement stands as it is, the node
    /// keeps its closure and state too, and this element's `state` is dropped;
    /// otherwise the node is given this element's, to measure it from and to
    /// leave for the next frame's.
    ///
    /// When the measurement does not stand — a text element whose text
    /// changed — the node is still left clean if `measure` gives every size
    /// Taffy has taken from the node since it was last dirtied, under the
    /// same constraints: what Taffy cached for the node, and for the nodes
    /// above it, is then what measuring it afresh would produce. A price that
    /// ticks in a cell keeps its width, and the row, the list and the window
    /// around it are not laid out again. See [`MeasureLog`].
    ///
    /// Otherwise the node is measured afresh, and `forget` is first given
    /// `state` to drop what those measurements left in it: a measurement
    /// taken under the last element's constraints is not one Taffy asked this
    /// element for, and `measure` may answer later questions from it.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn request_retained_carried_measured_layout<S: 'static, M>(
        &mut self,
        key: Option<u64>,
        rem_size: Pixels,
        scale_factor: f32,
        state: S,
        adopt: impl FnOnce(&S, &dyn Any) -> Adopted,
        forget: impl FnOnce(&S),
        measure: M,
        window: &mut Window,
        cx: &mut App,
    ) -> LayoutId
    where
        M: Fn(
                &S,
                Size<Option<Pixels>>,
                Size<AvailableSpace>,
                &mut Window,
                &mut App,
            ) -> Size<Pixels>
            + 'static,
    {
        self.requested_this_frame += 1;
        let style_fingerprint = match self.retention.default_fingerprint {
            Some((rem, scale, fingerprint)) if rem == rem_size && scale == scale_factor => {
                fingerprint
            }
            _ => {
                let fingerprint = layout_fingerprint(&Style::default(), rem_size, scale_factor);
                self.retention.default_fingerprint = Some((rem_size, scale_factor, fingerprint));
                fingerprint
            }
        };
        if let Some(k) = key {
            let frame = self.retention.frame;
            if let Some(node) = self.retention.retained.get_mut(&k)
                && node.claimed_in_frame != frame
                && node.measured
                && node.style_fingerprint == style_fingerprint
            {
                let mut adopt = Some(adopt);
                let adopted = node
                    .measurement
                    .as_deref()
                    .and_then(|previous| previous.downcast_ref::<CarriedMeasureCell<S, M>>())
                    .map_or(Adopted::No, |cell| {
                        let guard = cell.inner.borrow();
                        (adopt.take().unwrap())(&state, &guard.0 as &dyn Any)
                    });
                if adopted == Adopted::Node && self.taffy.has_context(node.id.into()) {
                    let last_claimed = node.claimed_in_frame;
                    let id = node.id;
                    node.claimed_in_frame = frame;
                    node.lingers |= self.retention.list_rows > 0;
                    self.retention.claimed_this_frame += 1;
                    self.retention.stats.nodes_reused += 1;
                    self.retention.stats.measurements_kept += 1;
                    if self.retention.open_key_recordings > 0 {
                        self.retention.claimed_key_log.push(k);
                    }
                    if last_claimed.saturating_add(1) < frame {
                        self.retention.carried_leaves.push(id.into());
                    }
                    return id;
                }
                let slow = (k, adopted, node.claimed_in_frame);
                return self.request_retained_carried_measured_layout_slow(
                    key,
                    Some(slow),
                    style_fingerprint,
                    rem_size,
                    scale_factor,
                    state,
                    adopt,
                    forget,
                    measure,
                    window,
                    cx,
                );
            }
        }
        self.request_retained_carried_measured_layout_slow(
            key,
            None,
            style_fingerprint,
            rem_size,
            scale_factor,
            state,
            Some(adopt),
            forget,
            measure,
            window,
            cx,
        )
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn request_retained_carried_measured_layout_slow<S: 'static, M>(
        &mut self,
        key: Option<u64>,
        mut slow_reuse: Option<(u64, Adopted, u64)>,
        style_fingerprint: u64,
        rem_size: Pixels,
        scale_factor: f32,
        state: S,
        mut adopt: Option<impl FnOnce(&S, &dyn Any) -> Adopted>,
        forget: impl FnOnce(&S),
        measure: M,
        window: &mut Window,
        cx: &mut App,
    ) -> LayoutId
    where
        M: Fn(
                &S,
                Size<Option<Pixels>>,
                Size<AvailableSpace>,
                &mut Window,
                &mut App,
            ) -> Size<Pixels>
            + 'static,
    {
        let frame = self.retention.frame;
        let mut resolved_key = key;
        if let Some(k) = key {
            if slow_reuse.is_none()
                && let Some(node) = self.retention.retained.get(&k)
                && node.claimed_in_frame == frame
            {
                let alt = k ^ DUPLICATE_KEY_SALT;
                if let Some(alt_node) = self.retention.retained.get_mut(&alt) {
                    if alt_node.claimed_in_frame != frame {
                        resolved_key = Some(alt);
                        if alt_node.measured && alt_node.style_fingerprint == style_fingerprint {
                            let adopted = alt_node
                                .measurement
                                .as_deref()
                                .and_then(|previous| {
                                    previous.downcast_ref::<CarriedMeasureCell<S, M>>()
                                })
                                .map_or(Adopted::No, |cell| {
                                    let guard = cell.inner.borrow();
                                    (adopt.take().unwrap())(&state, &guard.0 as &dyn Any)
                                });
                            if adopted == Adopted::Node
                                && self.taffy.has_context(alt_node.id.into())
                            {
                                let last_claimed = alt_node.claimed_in_frame;
                                let id = alt_node.id;
                                alt_node.claimed_in_frame = frame;
                                alt_node.lingers |= self.retention.list_rows > 0;
                                self.retention.claimed_this_frame += 1;
                                self.retention.stats.nodes_reused += 1;
                                self.retention.stats.measurements_kept += 1;
                                if self.retention.open_key_recordings > 0 {
                                    self.retention.claimed_key_log.push(alt);
                                }
                                if last_claimed.saturating_add(1) < frame {
                                    self.retention.carried_leaves.push(id.into());
                                }
                                return id;
                            }
                            slow_reuse = Some((alt, adopted, alt_node.claimed_in_frame));
                        }
                    } else {
                        resolved_key = None;
                    }
                } else {
                    resolved_key = Some(alt);
                }
            }
            if let Some((k, adopted, last_claimed)) = slow_reuse {
                let existing_cell = self.retention.retained.get(&k).and_then(|node| {
                    node.measurement.as_ref().and_then(|memo| {
                        Rc::clone(memo).downcast::<CarriedMeasureCell<S, M>>().ok()
                    })
                });
                let kept = if adopted != Adopted::No {
                    self.retention.stats.measurements_kept += 1;
                    true
                } else if let Some(cell) = &existing_cell
                    && cell.log.replays(
                        &mut |known, available, window: &mut Window, cx: &mut App| {
                            measure(&state, known, available, window, cx)
                        },
                        &mut self.retention.stats,
                        window,
                        cx,
                    )
                {
                    self.retention.stats.measurements_replayed += 1;
                    true
                } else {
                    false
                };
                if let Some(cell) = existing_cell
                    && let Claim::Reused(_, node) = self.claim(Some(k))
                    && let id = node.id
                    && self.taffy.has_context(id.into())
                {
                    if kept {
                        if last_claimed.saturating_add(1) < frame {
                            self.retention.carried_leaves.push(id.into());
                        }
                        *cell.inner.borrow_mut() = (state, measure);
                        return id;
                    }
                    forget(&state);
                    *cell.inner.borrow_mut() = (state, measure);
                    cell.log.clear();
                    self.apply_children(id, &[]);
                    self.retention.stats.measure_rebinds += 1;
                    self.retention.remeasures += 1;
                    self.retention.layout_changes += 1;
                    self.taffy.mark_dirty(id.into()).expect(EXPECT_MESSAGE);
                    return id;
                }
                if !kept {
                    forget(&state);
                }
            }
        }
        let key = resolved_key;

        let cell = Rc::new(CarriedMeasureCell {
            inner: RefCell::new((state, measure)),
            log: MeasureLog::default(),
        });
        let memo: Rc<dyn Any> = cell.clone();
        let boxed: Box<MeasureFn> =
            Box::new(move |known, available, window: &mut Window, cx: &mut App| {
                let size = {
                    let inner = cell.inner.borrow();
                    (inner.1)(&inner.0, known, available, window, cx)
                };
                cell.log.record(known, available, size);
                size
            });
        #[cfg(feature = "stacker")]
        let boxed = crate::taffy::StackSafe::new(boxed);

        self.retention.stats.measure_rebinds += 1;
        let default_style = Style::default();
        match self.claim(key) {
            Claim::Reused(claimed_key, node) => {
                let id = node.id;
                node.measured = true;
                node.measurement = Some(memo);
                node.measure_log = None;
                node.direct_ascii_slot = None;
                let change = TaffyLayoutEngine::requested_style_change(
                    node,
                    &default_style,
                    rem_size,
                    scale_factor,
                );
                self.apply_requested_style(change, id, &default_style, rem_size, scale_factor);
                self.apply_children(id, &[]);
                self.retention.remeasures += 1;
                self.retention.layout_changes += 1;
                if let Some(context) = self.taffy.get_node_context_mut(id.into()) {
                    *context = boxed;
                } else {
                    self.taffy
                        .set_node_context(id.into(), Some(boxed))
                        .expect(EXPECT_MESSAGE);
                }
                self.taffy.mark_dirty(id.into()).expect(EXPECT_MESSAGE);
                let _ = claimed_key;
                id
            }
            claim => {
                let retain_key = match claim {
                    Claim::Vacant(k) => Some(k),
                    _ => None,
                };
                let (taffy_style, uses_rems) =
                    converted_to_taffy(&default_style, rem_size, scale_factor);
                self.retention.stats.nodes_created += 1;
                self.retention.layout_changes += 1;
                let id: LayoutId = self.taffy.new_leaf(taffy_style, Some(boxed)).into();
                self.retain(retain_key, id, None, style_fingerprint, uses_rems);
                if let Some(node) =
                    retain_key.and_then(|k| self.retention.retained.get_mut_by_key(&k))
                    && node.id == id
                {
                    node.measured = true;
                    node.measurement = Some(memo);
                }
                id
            }
        }
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn request_retained_direct_ascii_layout_slow(
        &mut self,
        key: Option<u64>,
        mut slow_reuse: Option<(u64, usize, u64)>,
        style_fingerprint: u64,
        rem_size: Pixels,
        scale_factor: f32,
        inputs: crate::DirectAsciiMeasureInputs,
        window: &mut Window,
        cx: &mut App,
    ) -> LayoutId {
        let frame = self.retention.frame;
        let mut resolved_key = key;
        if let Some(k) = key {
            if slow_reuse.is_none()
                && let Some(node) = self.retention.retained.get(&k)
                && node.claimed_in_frame == frame
            {
                let alt = k ^ DUPLICATE_KEY_SALT;
                if let Some(alt_node) = self.retention.retained.get_mut(&alt) {
                    if alt_node.claimed_in_frame != frame {
                        resolved_key = Some(alt);
                        if alt_node.measured && alt_node.style_fingerprint == style_fingerprint {
                            if let Some(slot_nz) = alt_node.direct_ascii_slot {
                                let slot = (slot_nz.get() - 1) as usize;
                                if direct_ascii_slot_matches(slot, &inputs)
                                    && self.taffy.has_context(alt_node.id.into())
                                {
                                    let last_claimed = alt_node.claimed_in_frame;
                                    let id = alt_node.id;
                                    alt_node.claimed_in_frame = frame;
                                    alt_node.lingers |= self.retention.list_rows > 0;
                                    self.retention.claimed_this_frame += 1;
                                    self.retention.stats.nodes_reused += 1;
                                    self.retention.stats.measurements_kept += 1;
                                    if self.retention.open_key_recordings > 0 {
                                        self.retention.claimed_key_log.push(alt);
                                    }
                                    if last_claimed.saturating_add(1) < frame {
                                        self.retention.carried_leaves.push(id.into());
                                    }
                                    return id;
                                }
                                slow_reuse = Some((alt, slot, alt_node.claimed_in_frame));
                            } else if alt_node.measurement.is_some() {
                                return self.request_retained_carried_measured_layout_slow(
                                    key,
                                    None,
                                    style_fingerprint,
                                    rem_size,
                                    scale_factor,
                                    inputs,
                                    Some(crate::adopt_direct_ascii),
                                    crate::forget_direct_ascii,
                                    crate::measure_direct_ascii,
                                    window,
                                    cx,
                                );
                            }
                        }
                    } else {
                        resolved_key = None;
                    }
                } else {
                    resolved_key = Some(alt);
                }
            }
            if let Some((k, slot, last_claimed)) = slow_reuse {
                let kept =
                    replays_direct_ascii_slot(slot, &inputs, &mut self.retention.stats, window, cx);
                if kept {
                    self.retention.stats.measurements_replayed += 1;
                }
                if let Claim::Reused(_, node) = self.claim(Some(k))
                    && let id = node.id
                    && self.taffy.has_context(id.into())
                {
                    if kept {
                        if last_claimed.saturating_add(1) < frame {
                            self.retention.carried_leaves.push(id.into());
                        }
                        update_direct_ascii_slot(slot, inputs, false);
                        return id;
                    }
                    update_direct_ascii_slot(slot, inputs, true);
                    self.apply_children(id, &[]);
                    self.retention.stats.measure_rebinds += 1;
                    self.retention.remeasures += 1;
                    self.retention.layout_changes += 1;
                    self.taffy.mark_dirty(id.into()).expect(EXPECT_MESSAGE);
                    return id;
                }
            }
        }

        let slot = match alloc_direct_ascii_slot(inputs) {
            Ok(slot) => slot,
            Err(inputs) => {
                return self.request_retained_carried_measured_layout_slow(
                    key,
                    None,
                    style_fingerprint,
                    rem_size,
                    scale_factor,
                    inputs,
                    Some(crate::adopt_direct_ascii),
                    crate::forget_direct_ascii,
                    crate::measure_direct_ascii,
                    window,
                    cx,
                );
            }
        };
        let boxed = make_direct_ascii_slot_context(slot);
        let slot_nz = NonZeroU16::new(slot + 1);

        self.retention.stats.measure_rebinds += 1;
        let default_style = Style::default();
        match self.claim(resolved_key) {
            Claim::Reused(claimed_key, node) => {
                let id = node.id;
                node.measured = true;
                node.measurement = None;
                node.measure_log = None;
                node.direct_ascii_slot = slot_nz;
                let change = TaffyLayoutEngine::requested_style_change(
                    node,
                    &default_style,
                    rem_size,
                    scale_factor,
                );
                self.apply_requested_style(change, id, &default_style, rem_size, scale_factor);
                self.apply_children(id, &[]);
                self.retention.remeasures += 1;
                self.retention.layout_changes += 1;
                if let Some(context) = self.taffy.get_node_context_mut(id.into()) {
                    *context = boxed;
                } else {
                    self.taffy
                        .set_node_context(id.into(), Some(boxed))
                        .expect(EXPECT_MESSAGE);
                }
                self.taffy.mark_dirty(id.into()).expect(EXPECT_MESSAGE);
                let _ = claimed_key;
                id
            }
            claim => {
                let retain_key = match claim {
                    Claim::Vacant(k) => Some(k),
                    _ => None,
                };
                let (taffy_style, uses_rems) =
                    converted_to_taffy(&default_style, rem_size, scale_factor);
                self.retention.stats.nodes_created += 1;
                self.retention.layout_changes += 1;
                let id: LayoutId = self.taffy.new_leaf(taffy_style, Some(boxed)).into();
                self.retain(retain_key, id, None, style_fingerprint, uses_rems);
                if let Some(node) =
                    retain_key.and_then(|k| self.retention.retained.get_mut_by_key(&k))
                    && node.id == id
                {
                    node.measured = true;
                    node.direct_ascii_slot = slot_nz;
                }
                id
            }
        }
    }

    /// Lays out again the subtree under `id`, a node already placed by its
    /// parent this frame, within `available_space`, leaving it where its
    /// parent put it.
    ///
    /// Computing a layout from a node treats it as a root and moves it to the
    /// origin; its absolute position, worked out before, is put back so that
    /// the bounds of everything under it are found relative to it as before.
    ///
    /// A root is sized by its own style, so a node its parent stretched would
    /// shrink to its content. It is held at the size its parent gave it while
    /// it is laid out, and given back the style it asked for afterwards.
    pub(crate) fn relayout_in_place(
        &mut self,
        id: LayoutId,
        available_space: Size<AvailableSpace>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let scale_factor = window.scale_factor();
        let bounds = self.layout_bounds(id, scale_factor);
        let origin = self
            .cached_bounds
            .get(&id)
            .expect("layout_bounds caches the absolute origin")
            .outer_origin;
        let requested = self.taffy.style(id.into()).expect(EXPECT_MESSAGE).clone();
        let given = self.taffy.layout(id.into()).expect(EXPECT_MESSAGE).size;
        let mut held = requested.clone();
        held.size = taffy::geometry::Size {
            width: taffy::style::Dimension::length(given.width),
            height: taffy::style::Dimension::length(given.height),
        };
        held.min_size = taffy::geometry::Size {
            width: taffy::style::LengthPercentageAuto::length(given.width),
            height: taffy::style::LengthPercentageAuto::length(given.height),
        };
        held.max_size = held.min_size;
        self.taffy.set_style(id.into(), held).expect(EXPECT_MESSAGE);
        self.compute_layout(id, available_space, window, cx);
        self.taffy
            .set_style(id.into(), requested)
            .expect(EXPECT_MESSAGE);
        let stack = &mut self.layout_bounds_scratch_space;
        stack.push(id);
        while let Some(id) = stack.pop() {
            self.cached_bounds.remove(&id);
            stack.extend(
                self.taffy
                    .children(id.into())
                    .expect(EXPECT_MESSAGE)
                    .iter()
                    .copied()
                    .map(LayoutId::from),
            );
        }
        self.cached_bounds.insert(
            id,
            crate::taffy::CachedLayoutBounds {
                outer_origin: origin,
                bounds,
            },
        );
    }
}

/// Ends the frame for the retained nodes: releases nodes that no longer
/// appear in the element tree. See [`TaffyLayoutEngine::clear`].
///
/// Nodes that were claimed this frame stay, along with their Taffy layout
/// caches, which is what lets the next frame skip recomputing the parts of
/// the tree that did not change.
#[inline]
pub(crate) fn release_unclaimed_nodes(engine: &mut TaffyLayoutEngine) {
    // A measured node left clean but not laid out this frame is measured
    // afresh the next time it is.
    for (id, _) in engine.retention.pending_replays.drain(..) {
        let _ = engine.taffy.mark_dirty(id.into());
    }
    let retention = &mut engine.retention;
    retention.stats.frames += 1;

    for id in retention.transient.drain(..) {
        retention.unstretched_styles.remove(&id);
        if !retention.robbed_parents.is_empty() {
            retention.robbed_parents.remove(&id);
        }
        engine.taffy.remove(id.into());
        retention.stats.nodes_freed += 1;
    }

    // In a steady frame every retained node was claimed, and there is
    // nothing to sweep.
    if retention.retained.len() != retention.claimed_this_frame {
        let frame = retention.frame;
        let linger_frames =
            if retention.retained.len() - retention.claimed_this_frame > LIST_ROW_NODE_LINGER_MAX {
                row_node_linger_frames(&retention.retained, frame)
            } else {
                LIST_ROW_NODE_LINGER_FRAMES
            };
        let taffy = &mut engine.taffy;
        let unstretched_styles = &mut retention.unstretched_styles;
        let robbed_parents = &mut retention.robbed_parents;
        let freed = &mut retention.stats.nodes_freed;
        retention.retained.retain(|_, node| {
            if node.claimed_in_frame == frame
                || node.lingers && frame - node.claimed_in_frame < linger_frames
            {
                return true;
            }
            unstretched_styles.remove(&node.id);
            robbed_parents.remove(&node.id);
            taffy.remove(node.id.into());
            *freed += 1;
            false
        });
    }

    retention.retained.end_frame();
    retention.claimed_this_frame = 0;
    retention.carried_leaves.clear();
    retention.frame += 1;
}

pub(crate) fn release_lingering_nodes(engine: &mut TaffyLayoutEngine) {
    let retention = &mut engine.retention;
    let last_frame = retention.frame.saturating_sub(1);
    let taffy = &mut engine.taffy;
    let unstretched_styles = &mut retention.unstretched_styles;
    let robbed_parents = &mut retention.robbed_parents;
    let freed = &mut retention.stats.nodes_freed;
    retention.retained.retain(|_, node| {
        if !node.lingers || node.claimed_in_frame >= last_frame {
            return true;
        }
        unstretched_styles.remove(&node.id);
        robbed_parents.remove(&node.id);
        taffy.remove(node.id.into());
        *freed += 1;
        false
    });
}

/// [`Window::request_layout`] for a style the caller keeps, and children it
/// holds in a slice: neither is copied on the way to the layout engine, where
/// the window's method takes a style of 600-odd bytes by value, and copies it
/// at every call it passes through.
#[inline]
pub(crate) fn request_fast_layout(
    window: &mut Window,
    layout: &crate::style::FastLayoutData,
    children: &[LayoutId],
) -> LayoutId {
    window.invalidator.debug_assert_prepaint();
    let rem_size = window.current_rem_size();
    let scale_factor = window.scale_factor();
    let key = crate::fast::layout_key::layout_key(window);
    request_retained_fast_layout(
        window.layout_engine.as_mut().unwrap(),
        key,
        layout,
        rem_size,
        scale_factor,
        children,
    )
}

#[inline(always)]
fn fast_layout_fingerprint(
    layout: &crate::style::FastLayoutData,
    rem_size: Pixels,
    scale_factor: f32,
) -> u64 {
    let mut hash = FxHasher::default();
    hash.write_u64(FAST_FINGERPRINT_SALT);
    hash.write_u64(
        u64::from(rem_size.0.to_bits().rotate_left(9))
            | (u64::from(scale_factor.to_bits().rotate_left(9)) << 32),
    );
    hash.write_u64(layout.layout_header_u64());
    hash.write_u64(u64::from(layout.width.to_bits()) | (u64::from(layout.height.to_bits()) << 32));
    hash.write_u64(u64::from(layout.len_tags));
    if layout.bits & crate::style::FAST_LAYOUT_EXTENDED_BITS != 0 {
        hash.write_u64(
            u64::from(layout.pad_x.to_bits()) | (u64::from(layout.pad_y.to_bits()) << 32),
        );
        hash.write_u64(u64::from(layout.gap.to_bits()));
    }
    hash.finish()
}

#[inline]
fn request_retained_fast_layout(
    engine: &mut TaffyLayoutEngine,
    key: Option<u64>,
    layout: &crate::style::FastLayoutData,
    rem_size: Pixels,
    scale_factor: f32,
    children: &[LayoutId],
) -> LayoutId {
    engine.requested_this_frame += 1;
    let fingerprint = fast_layout_fingerprint(layout, rem_size, scale_factor);
    if let Some(k) = key {
        let frame = engine.retention.frame;
        if let Some(node) = engine.retention.retained.get_mut(&k)
            && node.claimed_in_frame != frame
            && !node.measured
            && node.style_fingerprint == fingerprint
        {
            node.claimed_in_frame = frame;
            node.lingers |= engine.retention.list_rows > 0;
            engine.retention.claimed_this_frame += 1;
            engine.retention.stats.nodes_reused += 1;
            engine.retention.stats.style_compares += 1;
            if engine.retention.open_key_recordings > 0 {
                engine.retention.claimed_key_log.push(k);
            }
            if node.uses_rems {
                crate::geometry::note_rems_read();
            }
            let id = node.id;
            debug_assert!(
                engine
                    .retention
                    .unstretched_styles
                    .get(&id)
                    .unwrap_or_else(|| engine.taffy.style(id.into()).expect(EXPECT_MESSAGE))
                    == &layout.to_compact_style(rem_size, scale_factor).0
            );
            engine.apply_children(id, children);
            return id;
        }
    }
    request_retained_fast_layout_slow(
        engine,
        key,
        layout,
        rem_size,
        scale_factor,
        fingerprint,
        children,
    )
}

#[cold]
#[inline(never)]
fn request_retained_fast_layout_slow(
    engine: &mut TaffyLayoutEngine,
    key: Option<u64>,
    layout: &crate::style::FastLayoutData,
    rem_size: Pixels,
    scale_factor: f32,
    fingerprint: u64,
    children: &[LayoutId],
) -> LayoutId {
    let mut retain_key = key;
    if let Some(k) = key {
        let frame = engine.retention.frame;
        let mut hit: Option<(LayoutId, bool, Option<CompactStyle>)> = None;
        let mut dup_k = false;
        if let Some(node) = engine.retention.retained.get_mut(&k) {
            if node.claimed_in_frame != frame {
                node.claimed_in_frame = frame;
                node.lingers |= engine.retention.list_rows > 0;
                engine.retention.claimed_this_frame += 1;
                engine.retention.stats.nodes_reused += 1;
                if engine.retention.open_key_recordings > 0 {
                    engine.retention.claimed_key_log.push(k);
                }
                let id = node.id;
                let measured = node.measured;
                if measured {
                    node.measured = false;
                    node.measurement = None;
                    node.measure_log = None;
                    node.direct_ascii_slot = None;
                }
                if node.style_fingerprint == fingerprint {
                    if node.uses_rems {
                        crate::geometry::note_rems_read();
                    }
                    engine.retention.stats.style_compares += 1;
                    hit = Some((id, measured, None));
                } else {
                    node.style_fingerprint = fingerprint;
                    let (taffy_style, uses_rems) = layout.to_compact_style(rem_size, scale_factor);
                    node.uses_rems = uses_rems;
                    hit = Some((id, measured, Some(taffy_style)));
                }
            } else {
                dup_k = true;
            }
        }
        if dup_k {
            let alt = k ^ DUPLICATE_KEY_SALT;
            if let Some(alt_node) = engine.retention.retained.get_mut(&alt) {
                if alt_node.claimed_in_frame != frame {
                    alt_node.claimed_in_frame = frame;
                    alt_node.lingers |= engine.retention.list_rows > 0;
                    engine.retention.claimed_this_frame += 1;
                    engine.retention.stats.nodes_reused += 1;
                    if engine.retention.open_key_recordings > 0 {
                        engine.retention.claimed_key_log.push(alt);
                    }
                    let id = alt_node.id;
                    let measured = alt_node.measured;
                    if measured {
                        alt_node.measured = false;
                        alt_node.measurement = None;
                        alt_node.measure_log = None;
                        alt_node.direct_ascii_slot = None;
                    }
                    if alt_node.style_fingerprint == fingerprint {
                        if alt_node.uses_rems {
                            crate::geometry::note_rems_read();
                        }
                        engine.retention.stats.style_compares += 1;
                        hit = Some((id, measured, None));
                    } else {
                        alt_node.style_fingerprint = fingerprint;
                        let (taffy_style, uses_rems) =
                            layout.to_compact_style(rem_size, scale_factor);
                        alt_node.uses_rems = uses_rems;
                        hit = Some((id, measured, Some(taffy_style)));
                    }
                } else {
                    retain_key = None;
                }
            } else {
                retain_key = Some(alt);
            }
        }
        if let Some((id, measured, style_change)) = hit {
            if let Some(taffy_style) = style_change {
                engine.apply_style(id, taffy_style);
            } else {
                debug_assert!(
                    engine
                        .retention
                        .unstretched_styles
                        .get(&id)
                        .unwrap_or_else(|| engine.taffy.style(id.into()).expect(EXPECT_MESSAGE))
                        == &layout.to_compact_style(rem_size, scale_factor).0
                );
            }
            engine.apply_children(id, children);
            if measured {
                engine
                    .taffy
                    .set_node_context(id.into(), None)
                    .expect(EXPECT_MESSAGE);
            }
            return id;
        }
    }

    engine.retention.stats.nodes_created += 1;
    engine.retention.layout_changes += 1;
    let (taffy_style, uses_rems) = layout.to_compact_style(rem_size, scale_factor);
    let id: LayoutId = engine.taffy.new_leaf(taffy_style, None).into();
    if !children.is_empty() {
        engine.set_children(id, children);
    }
    engine.retain(retain_key, id, None, fingerprint, uses_rems);
    id
}

#[inline]
pub(crate) fn request_layout(
    window: &mut Window,
    style: &Style,
    children: &[LayoutId],
) -> LayoutId {
    window.invalidator.debug_assert_prepaint();
    let rem_size = window.current_rem_size();
    let scale_factor = window.scale_factor();
    let key = crate::fast::layout_key::layout_key(window);
    request_retained_layout(
        window.layout_engine.as_mut().unwrap(),
        key,
        style,
        rem_size,
        scale_factor,
        children,
    )
}

/// Adds a node to the layout tree, reusing the one retained under `key`
/// when there is one. See [`TaffyLayoutEngine::request_layout`].
///
/// `key` identifies this element's position in the element tree across
/// frames; `None` opts out of reuse, and the node is released at the end of
/// the frame.
#[inline]
pub(crate) fn request_retained_layout(
    engine: &mut TaffyLayoutEngine,
    key: Option<u64>,
    style: &Style,
    rem_size: Pixels,
    scale_factor: f32,
    children: &[LayoutId],
) -> LayoutId {
    engine.requested_this_frame += 1;
    let key = match engine.claim(key) {
        Claim::Reused(_, node) => {
            let id = node.id;
            let change =
                TaffyLayoutEngine::requested_style_change(node, style, rem_size, scale_factor);
            let measured = node.measured;
            if measured {
                node.measured = false;
                node.measurement = None;
                node.measure_log = None;
                node.direct_ascii_slot = None;
            }
            engine.apply_requested_style(change, id, style, rem_size, scale_factor);
            engine.apply_children(id, children);
            if measured {
                engine
                    .taffy
                    .set_node_context(id.into(), None)
                    .expect(EXPECT_MESSAGE);
            }
            return id;
        }
        Claim::Vacant(key) => Some(key),
        Claim::Unkeyed => None,
    };

    engine.retention.stats.nodes_created += 1;
    engine.retention.layout_changes += 1;
    let style_fingerprint = layout_fingerprint(style, rem_size, scale_factor);
    let (taffy_style, uses_rems) = converted_to_taffy(style, rem_size, scale_factor);
    let id: LayoutId = engine.taffy.new_leaf(taffy_style, None).into();
    if !children.is_empty() {
        // A retained child can arrive here still listed under the parent
        // it had last frame. `new_with_children` would leave it listed
        // there, so when that parent's children were next rewritten the
        // child would lose its parent link, and with it the offset
        // `layout_bounds` adds up from its ancestors. `set_children`
        // detaches each child from wherever it was first.
        engine.set_children(id, children);
    }
    engine.retain(key, id, None, style_fingerprint, uses_rems);
    id
}

/// Adds a engine-measuring leaf to the layout tree, reusing the node retained
/// under `key` when there is one. See
/// [`TaffyLayoutEngine::request_measured_layout`].
///
/// Nothing says what the measurement depends on, so a reused node is given
/// the new closure, and `measure` is guaranteed to run: before the node is
/// laid out, under every constraint Taffy measured the node under since it
/// was last dirtied, when its [`MeasureLog`] holds them all, and the node is
/// dirtied only if a size comes out different (see
/// [`replay_pending_measures`]); as Taffy lays it out otherwise.
struct KeyedMeasureCell<K, F> {
    key: K,
    measure: F,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn request_retained_keyed_measure<K, F>(
    engine: &mut TaffyLayoutEngine,
    key: Option<u64>,
    style: &Style,
    rem_size: Pixels,
    scale_factor: f32,
    mut measure_key: K,
    reuse: fn(&mut K, &mut K) -> bool,
    measure: F,
) -> LayoutId
where
    K: 'static,
    F: FnMut(
            &K,
            Size<Option<Pixels>>,
            Size<AvailableSpace>,
            bool,
            &mut Window,
            &mut App,
        ) -> Size<Pixels>
        + 'static,
{
    engine.requested_this_frame += 1;
    let claim = engine.claim(key);
    if let Claim::Reused(retained_key, node) = claim {
        let id = node.id;
        let measured = node.measured;
        let same_cell = node.measurement.as_ref().and_then(|memo| {
            Rc::clone(memo)
                .downcast::<RefCell<KeyedMeasureCell<K, F>>>()
                .ok()
        });
        let existing_log = node.measure_log.clone();
        if measured
            && let Some(cell) = same_cell
            && engine.taffy.has_context(id.into())
        {
            let reused = {
                let mut slot = cell.borrow_mut();
                let reused = reuse(&mut measure_key, &mut slot.key);
                slot.key = measure_key;
                slot.measure = measure;
                reused
            };
            let change = {
                let node = engine
                    .retention
                    .retained
                    .get_mut(&retained_key)
                    .expect("a claimed key is always present");
                TaffyLayoutEngine::requested_style_change(node, style, rem_size, scale_factor)
            };
            let vouching = if reused {
                None
            } else {
                existing_log.filter(|log| log.vouches())
            };
            engine.apply_requested_style(change, id, style, rem_size, scale_factor);
            engine.apply_children(id, &[]);
            if reused {
                engine.retention.stats.measurements_kept += 1;
            } else {
                engine.retention.stats.measure_rebinds += 1;
                engine.retention.remeasures += 1;
                match vouching {
                    Some(log) => engine.retention.pending_replays.push((id, log)),
                    None => engine.taffy.mark_dirty(id.into()).expect(EXPECT_MESSAGE),
                }
            }
            return id;
        }
        let cell = Rc::new(RefCell::new(KeyedMeasureCell {
            key: measure_key,
            measure,
        }));
        let memo: Rc<dyn Any> = cell.clone();
        let vouching = existing_log.filter(|log| log.vouches());
        let log = vouching.clone().unwrap_or_default();
        let boxed = MeasureLog::logged(&log, move |known, available, window, cx| {
            let mut slot = cell.borrow_mut();
            let KeyedMeasureCell { key, measure } = &mut *slot;
            measure(key, known, available, true, window, cx)
        });
        #[cfg(feature = "stacker")]
        let boxed = crate::taffy::StackSafe::new(boxed);
        let change = {
            let node = engine
                .retention
                .retained
                .get_mut(&retained_key)
                .expect("a claimed key is always present");
            node.measured = true;
            node.measurement = Some(memo);
            node.measure_log = Some(log);
            node.direct_ascii_slot = None;
            TaffyLayoutEngine::requested_style_change(node, style, rem_size, scale_factor)
        };
        engine.apply_requested_style(change, id, style, rem_size, scale_factor);
        engine.apply_children(id, &[]);
        engine.retention.stats.measure_rebinds += 1;
        engine.retention.remeasures += 1;
        if let Some(context) = engine.taffy.get_node_context_mut(id.into()) {
            *context = boxed;
        } else {
            engine
                .taffy
                .set_node_context(id.into(), Some(boxed))
                .expect(EXPECT_MESSAGE);
        }
        match vouching {
            Some(log) => engine.retention.pending_replays.push((id, log)),
            None => engine.taffy.mark_dirty(id.into()).expect(EXPECT_MESSAGE),
        }
        return id;
    }

    let key_to_retain = match claim {
        Claim::Vacant(k) => Some(k),
        _ => None,
    };
    let cell = Rc::new(RefCell::new(KeyedMeasureCell {
        key: measure_key,
        measure,
    }));
    let memo: Rc<dyn Any> = cell.clone();
    let log = Rc::<MeasureLog>::default();
    let boxed = MeasureLog::logged(&log, move |known, available, window, cx| {
        let mut slot = cell.borrow_mut();
        let KeyedMeasureCell { key, measure } = &mut *slot;
        measure(key, known, available, true, window, cx)
    });
    #[cfg(feature = "stacker")]
    let boxed = crate::taffy::StackSafe::new(boxed);
    let style_fingerprint = layout_fingerprint(style, rem_size, scale_factor);
    let (taffy_style, uses_rems) = converted_to_taffy(style, rem_size, scale_factor);
    engine.retention.stats.measure_rebinds += 1;
    engine.retention.stats.nodes_created += 1;
    engine.retention.layout_changes += 1;
    let id: LayoutId = engine.taffy.new_leaf(taffy_style, Some(boxed)).into();
    engine.retain(key_to_retain, id, Some(log), style_fingerprint, uses_rems);
    if let Some(node) = key_to_retain.and_then(|k| engine.retention.retained.get_mut(&k))
        && node.id == id
    {
        node.measurement = Some(memo);
    }
    id
}

#[allow(dead_code)]
#[inline]
pub(crate) fn request_retained_measured_layout(
    engine: &mut TaffyLayoutEngine,
    key: Option<u64>,
    style: &Style,
    rem_size: Pixels,
    scale_factor: f32,
    measure: impl FnMut(
        Size<Option<Pixels>>,
        Size<AvailableSpace>,
        &mut Window,
        &mut App,
    ) -> Size<Pixels>
    + 'static,
) -> LayoutId {
    engine.requested_this_frame += 1;
    request_measured_node(engine, key, style, rem_size, scale_factor, measure, true)
}

/// [`request_retained_measured_layout`], checking a reused node's new closure
/// against its [`MeasureLog`] only when `replay`.
fn request_measured_node(
    engine: &mut TaffyLayoutEngine,
    key: Option<u64>,
    style: &Style,
    rem_size: Pixels,
    scale_factor: f32,
    measure: impl FnMut(
        Size<Option<Pixels>>,
        Size<AvailableSpace>,
        &mut Window,
        &mut App,
    ) -> Size<Pixels>
    + 'static,
    replay: bool,
) -> LayoutId {
    engine.retention.stats.measure_rebinds += 1;
    // What the node measured since it was last dirtied, if it can vouch for
    // it: the new closure is then checked against it before the node is laid
    // out, rather than the node dirtied now.
    let claim = engine.claim(key);
    let vouching = match &claim {
        Claim::Reused(_, node) if replay => node.measure_log.clone().filter(|log| log.vouches()),
        _ => None,
    };
    let log = vouching.clone().unwrap_or_default();
    let measure = MeasureLog::logged(&log, measure);
    #[cfg(feature = "stacker")]
    let measure = crate::taffy::StackSafe::new(measure);

    let (id, change) = match claim {
        Claim::Reused(_, node) => {
            node.measured = true;
            node.measurement = None;
            node.measure_log = Some(log);
            node.direct_ascii_slot = None;
            (
                node.id,
                TaffyLayoutEngine::requested_style_change(node, style, rem_size, scale_factor),
            )
        }
        claim => {
            let key = match claim {
                Claim::Vacant(key) => Some(key),
                _ => None,
            };
            let style_fingerprint = layout_fingerprint(style, rem_size, scale_factor);
            let (taffy_style, uses_rems) = converted_to_taffy(style, rem_size, scale_factor);
            engine.retention.stats.nodes_created += 1;
            engine.retention.layout_changes += 1;
            let id: LayoutId = engine.taffy.new_leaf(taffy_style, Some(measure)).into();
            engine.retain(key, id, Some(log), style_fingerprint, uses_rems);
            return id;
        }
    };

    engine.apply_requested_style(change, id, style, rem_size, scale_factor);
    engine.apply_children(id, &[]);

    // Nothing says whether the measurement still stands, and what it
    // produces lives in state the element made afresh this frame, so it
    // has to be taken again: before the node is laid out, against what it
    // measured before, when that is known, or as Taffy lays it out.
    engine.retention.remeasures += 1;
    if let Some(context) = engine.taffy.get_node_context_mut(id.into()) {
        *context = measure;
    } else {
        engine
            .taffy
            .set_node_context(id.into(), Some(measure))
            .expect(EXPECT_MESSAGE);
    }
    match vouching {
        Some(log) => engine.retention.pending_replays.push((id, log)),
        None => engine.taffy.mark_dirty(id.into()).expect(EXPECT_MESSAGE),
    }

    id
}

/// Measures, with the closures they were given this frame, the measured
/// nodes [`request_retained_measured_layout`] left clean, under every
/// constraint their [`MeasureLog`] holds, dirtying those whose size came out
/// different under any of them. Called before a layout is computed, as the
/// closures need the window to measure.
///
/// A node every one of whose sizes stands keeps what Taffy cached for it and
/// for the nodes above it: a list row whose text is laid out again, as it is
/// on every frame the row is built, is not laid out afresh. The measurements
/// are taken in the order they were last taken, so what the element keeps of
/// them is what the last one left, as it would be had Taffy taken them.
pub(crate) fn replay_pending_measures(
    engine: &mut TaffyLayoutEngine,
    window: &mut Window,
    cx: &mut App,
) {
    if engine.retention.pending_replays.is_empty() {
        return;
    }
    let pending = mem::take(&mut engine.retention.pending_replays);
    for (id, log) in &pending {
        let entries = log.entries.borrow().clone();
        let Some(context) = engine.taffy.get_node_context_mut((*id).into()) else {
            continue;
        };
        let stands = entries.iter().all(|(known, available, size)| {
            engine.retention.stats.measure_calls += 1;
            context(*known, *available, window, cx) == *size
        });
        if stands {
            engine.retention.stats.measurements_replayed += 1;
            // What the element keeps is what the last measurement left; the
            // node is measured again at the width it is laid out at, should
            // that be another, once the layout is computed.
            if let Some((known, available, _)) = entries.last() {
                engine
                    .retention
                    .measured_leaves
                    .note((*id).into(), *known, *available);
            }
        } else {
            engine.retention.layout_changes += 1;
            engine.taffy.mark_dirty((*id).into()).expect(EXPECT_MESSAGE);
        }
    }
    engine.retention.pending_replays = pending;
    engine.retention.pending_replays.clear();
}

/// Runs `f`, laying out a list row: the nodes it claims linger. See
/// [`RetainedNode::lingers`].
pub(crate) fn laying_out_list_row<R>(window: &mut Window, f: impl FnOnce(&mut Window) -> R) -> R {
    window.layout_engine.as_mut().unwrap().retention.list_rows += 1;
    let result = f(window);
    window.layout_engine.as_mut().unwrap().retention.list_rows -= 1;
    result
}

/// Whether a list row is being laid out: see [`laying_out_list_row`].
pub(crate) fn is_laying_out_list_row(window: &Window) -> bool {
    window
        .layout_engine
        .as_ref()
        .is_some_and(|engine| engine.retention.list_rows > 0)
}

/// Treats any `auto` dimension of the given node's style as filling `size`.
/// See [`TaffyLayoutEngine::stretch_auto_size_to_fill`].
///
/// The style Taffy ends up holding is not the one the element asked for, and
/// the difference is not recoverable from the result — a stretched `auto`
/// looks exactly like an explicit length. The requested style is therefore
/// kept aside so the next frame compares like with like instead of
/// rewriting, and dirtying, the root on every frame.
#[inline]
pub(crate) fn stretch_retained_auto_size_to_fill(
    engine: &mut TaffyLayoutEngine,
    id: LayoutId,
    size: Size<Pixels>,
    scale_factor: f32,
) {
    let retention = &mut engine.retention;
    let requested = match retention.unstretched_styles.get(&id) {
        Some(requested) => requested,
        None => engine.taffy.style(id.into()).expect(EXPECT_MESSAGE),
    };
    let stretch_width = requested.size.width.is_auto();
    let stretch_height = requested.size.height.is_auto();
    if !stretch_width && !stretch_height {
        return;
    }

    let requested = requested.clone();
    let mut style = requested.clone();
    if stretch_width {
        style.size.width =
            taffy::style::Dimension::length(round_to_device_pixel(size.width.0, scale_factor));
    }
    if stretch_height {
        style.size.height =
            taffy::style::Dimension::length(round_to_device_pixel(size.height.0, scale_factor));
    }
    if engine.taffy.style(id.into()).expect(EXPECT_MESSAGE) != &style {
        retention.stats.style_writes += 1;
        engine
            .taffy
            .set_style(id.into(), style)
            .expect(EXPECT_MESSAGE);
    }
    retention.unstretched_styles.insert(id, requested);
}

/// A hash of everything in `style` that its conversion to a Taffy style reads,
/// and of what that conversion resolves lengths against.
///
/// It has to read exactly the fields [`ToTaffy`](crate::taffy::ToTaffy) does:
/// a field it misses leaves a retained node with a stale style whenever only
/// that field changes. Debug builds check every match against a full conversion.
fn converted_to_taffy(style: &Style, rem_size: Pixels, scale_factor: f32) -> (CompactStyle, bool) {
    let outer = crate::geometry::take_rems_read();
    let taffy_style = style.to_taffy(rem_size, scale_factor);
    let uses_rems = crate::geometry::take_rems_read();
    crate::geometry::restore_rems_read(outer || uses_rems);
    (taffy_style, uses_rems)
}

fn layout_fingerprint(style: &Style, rem_size: Pixels, scale_factor: f32) -> u64 {
    #[inline(always)]
    fn pair(first: f32, second: f32) -> u64 {
        u64::from(first.to_bits().rotate_left(9))
            | (u64::from(second.to_bits().rotate_left(9)) << 32)
    }

    #[inline(always)]
    fn absolute(length: AbsoluteLength) -> u64 {
        match length {
            AbsoluteLength::Pixels(px) => u64::from(px.0.to_bits()) << 2,
            AbsoluteLength::Rems(rem) => (u64::from(rem.0.to_bits()) << 2) | 1,
        }
    }

    #[inline(always)]
    fn definite(length: DefiniteLength) -> u64 {
        match length {
            DefiniteLength::Absolute(value) => absolute(value),
            DefiniteLength::Fraction(value) => (u64::from(value.to_bits()) << 2) | 2,
        }
    }

    const AUTO: u64 = 3;

    #[inline(always)]
    fn length(length: Length) -> u64 {
        match length {
            Length::Definite(value) => definite(value),
            Length::Auto => AUTO,
        }
    }

    fn template(value: Option<GridTemplate>) -> u64 {
        value.map_or(0, |grid| {
            (u64::from(grid.repeat) << 2) | (grid.min_size as u64 + 1)
        })
    }

    fn placement(value: crate::GridPlacement) -> u64 {
        match value {
            crate::GridPlacement::Auto => 0,
            crate::GridPlacement::Line(n) => (u64::from(n as u16) << 2) | 1,
            crate::GridPlacement::Span(n) => (u64::from(n) << 2) | 2,
        }
    }

    let mut hash = FxHasher::default();
    hash.write_u64(pair(rem_size.0, scale_factor));
    hash.write_u64(pair(style.flex_grow, style.flex_shrink));
    hash.write_u64(u64::from_le_bytes([
        style.display as u8,
        style.position as u8,
        style.overflow.x as u8,
        style.overflow.y as u8,
        style.flex_direction as u8,
        style.flex_wrap as u8,
        style.aspect_ratio.is_some() as u8,
        style.grid_location.is_some() as u8,
    ]));
    hash.write_u32(u32::from_le_bytes([
        style.align_items.map_or(0, |v| v as u8 + 1),
        style.align_self.map_or(0, |v| v as u8 + 1),
        style.align_content.map_or(0, |v| v as u8 + 1),
        style.justify_content.map_or(0, |v| v as u8 + 1),
    ]));
    if let Some(ratio) = style.aspect_ratio {
        hash.write_u32(ratio.to_bits());
    }
    if let Some(location) = &style.grid_location {
        for line in [&location.row, &location.column] {
            hash.write_u64(placement(line.start) | (placement(line.end) << 32));
        }
    }
    let mut field = |tag: u64, bits: u64| {
        if bits != 0 {
            hash.write_u64((bits << 5) | tag);
        }
    };
    field(1, absolute(style.scrollbar_width));
    field(2, length(style.inset.top) ^ AUTO);
    field(3, length(style.inset.right) ^ AUTO);
    field(4, length(style.inset.bottom) ^ AUTO);
    field(5, length(style.inset.left) ^ AUTO);
    field(6, length(style.size.width) ^ AUTO);
    field(7, length(style.size.height) ^ AUTO);
    field(8, length(style.min_size.width) ^ AUTO);
    field(9, length(style.min_size.height) ^ AUTO);
    field(10, length(style.max_size.width) ^ AUTO);
    field(11, length(style.max_size.height) ^ AUTO);
    field(12, length(style.flex_basis) ^ AUTO);
    field(13, length(style.margin.top));
    field(14, length(style.margin.right));
    field(15, length(style.margin.bottom));
    field(16, length(style.margin.left));
    field(17, definite(style.padding.top));
    field(18, definite(style.padding.right));
    field(19, definite(style.padding.bottom));
    field(20, definite(style.padding.left));
    field(21, absolute(style.border_widths.top));
    field(22, absolute(style.border_widths.right));
    field(23, absolute(style.border_widths.bottom));
    field(24, absolute(style.border_widths.left));
    field(25, definite(style.gap.width));
    field(26, definite(style.gap.height));
    field(27, template(style.grid_rows));
    field(28, template(style.grid_cols));
    hash.finish()
}

#[cfg(test)]
mod tests {
    use super::layout_fingerprint;
    use crate::px;
    use crate::{GridTemplate, Style, taffy::ToTaffy as _};

    /// Every field the conversion to a Taffy style reads has to reach the
    /// fingerprint too: a change the fingerprint cannot see is one a retained
    /// node never receives. Each case changes one field that the conversion
    /// reads, and both have to notice.
    #[test]
    fn sparse_fingerprints_keep_units_and_field_positions_distinct() {
        let mut seen = collections::FxHashSet::default();
        let base = Style::default();
        seen.insert(layout_fingerprint(&base, px(16.), 1.));
        for value in [
            px(0.).into(),
            px(1.).into(),
            crate::rems(1.).into(),
            crate::relative(1.).into(),
        ] {
            for index in 0..11 {
                let mut style = base.clone();
                let fields = [
                    &mut style.inset.top,
                    &mut style.inset.right,
                    &mut style.inset.bottom,
                    &mut style.inset.left,
                    &mut style.size.width,
                    &mut style.size.height,
                    &mut style.min_size.width,
                    &mut style.min_size.height,
                    &mut style.max_size.width,
                    &mut style.max_size.height,
                    &mut style.flex_basis,
                ];
                *fields[index] = value;
                assert!(seen.insert(layout_fingerprint(&style, px(16.), 1.)));
            }
        }
    }

    #[test]
    fn the_layout_fingerprint_sees_every_field_the_taffy_style_is_made_from() {
        use crate::{
            AlignContent, AlignItems, Display, FlexDirection, FlexWrap, GridLocation,
            GridPlacement, GridTemplateMinSize, Overflow, Position, relative, rems,
        };

        let (rem_size, scale_factor) = (px(16.), 2.);
        let base = Style::default();
        let cases: Vec<(&str, Box<dyn Fn(&mut Style)>)> = vec![
            ("display", Box::new(|s| s.display = Display::Grid)),
            ("overflow.x", Box::new(|s| s.overflow.x = Overflow::Hidden)),
            ("overflow.y", Box::new(|s| s.overflow.y = Overflow::Scroll)),
            (
                "scrollbar_width",
                Box::new(|s| s.scrollbar_width = px(7.).into()),
            ),
            ("position", Box::new(|s| s.position = Position::Absolute)),
            ("inset", Box::new(|s| s.inset.left = px(3.).into())),
            ("size", Box::new(|s| s.size.width = px(40.).into())),
            ("size in rems", Box::new(|s| s.size.width = rems(2.).into())),
            (
                "size as a fraction",
                Box::new(|s| s.size.width = relative(0.5).into()),
            ),
            ("min_size", Box::new(|s| s.min_size.height = px(5.).into())),
            ("max_size", Box::new(|s| s.max_size.width = px(90.).into())),
            ("aspect_ratio", Box::new(|s| s.aspect_ratio = Some(1.5))),
            ("margin", Box::new(|s| s.margin.top = px(2.).into())),
            ("padding", Box::new(|s| s.padding.bottom = px(4.).into())),
            (
                "border_widths",
                Box::new(|s| s.border_widths.right = px(1.).into()),
            ),
            (
                "align_items",
                Box::new(|s| s.align_items = Some(AlignItems::Center)),
            ),
            (
                "align_self",
                Box::new(|s| s.align_self = Some(AlignItems::End)),
            ),
            (
                "align_content",
                Box::new(|s| s.align_content = Some(AlignContent::End)),
            ),
            (
                "justify_content",
                Box::new(|s| s.justify_content = Some(AlignContent::Center)),
            ),
            ("gap", Box::new(|s| s.gap.width = px(6.).into())),
            (
                "flex_direction",
                Box::new(|s| s.flex_direction = FlexDirection::Column),
            ),
            ("flex_wrap", Box::new(|s| s.flex_wrap = FlexWrap::Wrap)),
            ("flex_basis", Box::new(|s| s.flex_basis = px(12.).into())),
            ("flex_grow", Box::new(|s| s.flex_grow = 1.)),
            ("flex_shrink", Box::new(|s| s.flex_shrink = 0.)),
            (
                "grid_rows",
                Box::new(|s| {
                    s.grid_rows = Some(GridTemplate {
                        repeat: 3,
                        min_size: GridTemplateMinSize::Zero,
                    })
                }),
            ),
            (
                "grid_cols",
                Box::new(|s| {
                    s.grid_cols = Some(GridTemplate {
                        repeat: 2,
                        min_size: GridTemplateMinSize::MinContent,
                    })
                }),
            ),
            (
                "grid_location",
                Box::new(|s| {
                    s.grid_location = Some(GridLocation {
                        row: GridPlacement::Line(1)..GridPlacement::Span(2),
                        column: GridPlacement::Auto..GridPlacement::Auto,
                    })
                }),
            ),
        ];

        let base_fingerprint = layout_fingerprint(&base, rem_size, scale_factor);
        let base_taffy = base.to_taffy(rem_size, scale_factor);
        for (field, change) in &cases {
            let mut style = base.clone();
            change(&mut style);
            assert_ne!(
                style.to_taffy(rem_size, scale_factor),
                base_taffy,
                "changing {field} should change the Taffy style, or this case tests nothing"
            );
            assert_ne!(
                layout_fingerprint(&style, rem_size, scale_factor),
                base_fingerprint,
                "changing {field} changes the Taffy style but not the fingerprint"
            );
        }

        // Lengths are resolved against these, so they are inputs as much as
        // the style is.
        let mut in_rems = base;
        in_rems.size.width = rems(2.).into();
        assert_ne!(
            layout_fingerprint(&in_rems, rem_size, scale_factor),
            layout_fingerprint(&in_rems, px(20.), scale_factor)
        );
        assert_ne!(
            layout_fingerprint(&in_rems, rem_size, scale_factor),
            layout_fingerprint(&in_rems, rem_size, 1.)
        );
    }

    #[test]
    fn direct_ascii_slot_slab_recycles_on_drop_and_handles_capacity() {
        use super::{
            DIRECT_ASCII_SLOT_CAPACITY, alloc_direct_ascii_slot, direct_ascii_slot_matches_fields,
            make_direct_ascii_slot_context,
        };
        use std::rc::Rc;

        let style = Rc::new(crate::TextStyle::default());
        let make_inputs = |n: usize| crate::DirectAsciiMeasureInputs {
            text: crate::SharedString::from(format!("row-{n}")),
            text_style: style.clone(),
            font_id: crate::FontId(1),
            font_size: px(14.),
            line_height: px(20.),
            font_generation: 1,
        };
        let mut contexts = Vec::with_capacity(DIRECT_ASCII_SLOT_CAPACITY);
        let mut slots = Vec::with_capacity(DIRECT_ASCII_SLOT_CAPACITY);
        for i in 0..DIRECT_ASCII_SLOT_CAPACITY {
            let slot = alloc_direct_ascii_slot(make_inputs(i))
                .ok()
                .expect("slot within capacity");
            assert!(direct_ascii_slot_matches_fields(
                slot as usize,
                &crate::SharedString::from(format!("row-{i}")),
                style.white_space,
                crate::FontId(1),
                px(14.),
                px(20.),
                1,
            ));
            contexts.push(make_direct_ascii_slot_context(slot));
            slots.push(slot);
        }
        assert!(alloc_direct_ascii_slot(make_inputs(DIRECT_ASCII_SLOT_CAPACITY)).is_err());

        let released_slot = slots.pop().unwrap();
        contexts.pop();
        let reused_slot = alloc_direct_ascii_slot(make_inputs(9999))
            .ok()
            .expect("released slot is reusable");
        assert_eq!(reused_slot, released_slot);
        contexts.push(make_direct_ascii_slot_context(reused_slot));
        drop(contexts);

        let after_drop_all = alloc_direct_ascii_slot(make_inputs(0))
            .ok()
            .expect("all slots freed");
        let guard = make_direct_ascii_slot_context(after_drop_all);
        drop(guard);
    }
}
