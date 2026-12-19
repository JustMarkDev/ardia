//! The playback and action lifecycle, as a pure decision: one `step` takes the state and one
//! event and returns the effects to perform. No clock, thread, file, network or platform type is
//! touched here, so every app and `tear` drive the same transitions.
//!
//! The machine holds what plays where and why, never the bytes or a decoder's pixels: a player
//! handle `C` exists only inside [`Phase::Live`] and leaves through [`Effect::StopAndRelease`],
//! so a dropped effect list still drops its clips (and `C`'s own `Drop` releases the player,
//! spool or object URL).
//!
//! Ownership and policy:
//!
//! * **Slots** are a sorted map keyed by [`MediaKey`]: effects come out in key order, never in
//!   hash order.
//! * **Generations** fence every asynchronous answer. `Opened`, `Ended` and `BackendError` carry
//!   the [`Ticket`] they answered; a ticket the state no longer holds changes nothing and its
//!   payload drops.
//! * **Focus** is claimed at one choke point (`Playback::start_playing`): at most one slot is
//!   `Playing` per document, and at most one audible slot in the process. A muted or silent slot
//!   still holds its document alone, but never contends for the process's audio.
//! * **Resources** are capped at [`Caps::max_players`]: opening another live slot evicts the
//!   least recently used paused or ended one.
//! * **Inline video** off screen is given [`Caps::off_screen_ms`] (150 ms) before it stops, so a
//!   scroll that passes over a clip does not tear it down.
//! * **No autoplay**: a page open, page visibility or other document-driven event never starts
//!   playback. Only a user gesture does.
//!
//! The ISO tables this follows: `/OP 0..=4` of a rendition action (ISO 32000-2 Table 218),
//! `/RichMediaExecute` (Table 222) and media play parameters (Table 291).

use crate::media::{MediaKind, MediaRepeat, MediaRendition, MediaSource, MediaWindow, RenditionOp};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// A media annotation's process-wide name. `doc` is `Document::id`, `page` a 0-based page index,
/// `annot` the place in that page's `/Annots` (the editor's and `hidden_annot`'s index).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MediaKey {
    pub doc: u64,
    pub page: u32,
    pub annot: u32,
}

impl MediaKey {
    pub const fn new(doc: u64, page: u32, annot: u32) -> Self {
        Self { doc, page, annot }
    }
}

impl std::fmt::Display for MediaKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}/{}", self.doc, self.page, self.annot)
    }
}

/// The right to answer for one preparation. Every effect that reaches a player and every
/// asynchronous answer carries it; a generation mismatch is a stale answer and is dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ticket {
    pub key: MediaKey,
    pub generation: u64,
}

/// What the overlay and the controls show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Known, not prepared (never started, or stopped and unbound).
    Idle,
    Preparing,
    Playing,
    Paused,
    /// Played to the end of its last repetition; the player is parked for a replay.
    Ended,
    /// An external URL waiting for the person's consent.
    BlockedExternal { uri: Arc<str> },
    /// A clip this build can't play (3D, Flash, an external file, a broken stream).
    Unsupported { reason: Arc<str> },
    Failed { message: Arc<str> },
}

/// Where a live clip shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WindowMode {
    #[default]
    Inline,
    Floating,
    Fullscreen,
    /// The app's bar for an audio clip with no window of its own.
    AudioBar,
}

pub use super::TabAudio;

/// What the player may do, and what the machine's budgets are. The defaults are a desktop:
/// four decoders, 150 ms of scroll tolerance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub max_players: usize,
    pub off_screen_ms: u64,
}

impl Default for Caps {
    fn default() -> Self {
        Self { max_players: 4, off_screen_ms: 150 }
    }
}

/// The keys a viewport shows, on the stack: a scroll must not allocate to describe itself.
/// Eight is a working set, not a document limit; keys past the eighth are read as off screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OnScreen {
    n: u8,
    keys: [MediaKey; ON_SCREEN],
}

const ON_SCREEN: usize = 8;

impl OnScreen {
    pub fn new(keys: &[MediaKey]) -> Self {
        let mut out = Self::default();
        for key in keys.iter().take(ON_SCREEN) {
            out.keys[out.n as usize] = *key;
            out.n += 1;
        }
        out
    }

    pub fn contains(&self, key: MediaKey) -> bool {
        self.keys[..self.n as usize].contains(&key)
    }

    pub fn keys(&self) -> &[MediaKey] {
        &self.keys[..self.n as usize]
    }

    pub fn len(&self) -> usize {
        self.n as usize
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }
}

/// One operation the caller performs, outside this module. Nothing here touches a player: a clip
/// leaves only inside [`Effect::StopAndRelease`], which the caller drops after the step.
#[derive(Debug)]
pub enum Effect<C> {
    /// Extract `source` and open a player; answer with `Event::Opened { ticket, .. }` or
    /// `Event::BackendError { ticket, .. }`.
    Prepare { ticket: Ticket, key: MediaKey, source: MediaSource },
    Play { ticket: Ticket },
    Pause { ticket: Ticket },
    Seek { ticket: Ticket, seconds: f64 },
    SetVolume { ticket: Ticket, volume: f32 },
    SetMuted { ticket: Ticket, muted: bool },
    SetLooping { ticket: Ticket, looping: bool },
    /// Drop the player (which releases its spool or object URL) after the step.
    StopAndRelease { ticket: Ticket, clip: C },
    /// Ask the person before any network access; answer with `Event::ConfirmExternal`.
    PromptExternalUrl { key: MediaKey, uri: Arc<str> },
    ShowUnsupported { key: MediaKey, reason: Arc<str> },
    ShowError { key: MediaKey, message: Arc<str> },
    /// Ask the host's clock to wake us at `ms` so the off-screen dwell can be finished.
    WakeAt { ms: u64 },
}

impl<C> Effect<C> {
    /// The ticket the effect is issued for (none for the display-only effects).
    pub fn ticket(&self) -> Option<Ticket> {
        match self {
            Self::Prepare { ticket, .. }
            | Self::Play { ticket }
            | Self::Pause { ticket }
            | Self::Seek { ticket, .. }
            | Self::SetVolume { ticket, .. }
            | Self::SetMuted { ticket, .. }
            | Self::SetLooping { ticket, .. }
            | Self::StopAndRelease { ticket, .. } => Some(*ticket),
            _ => None,
        }
    }

    /// The effect's name, for a host's log or a test's witness.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Prepare { .. } => "prepare",
            Self::Play { .. } => "play",
            Self::Pause { .. } => "pause",
            Self::Seek { .. } => "seek",
            Self::SetVolume { .. } => "volume",
            Self::SetMuted { .. } => "muted",
            Self::SetLooping { .. } => "looping",
            Self::StopAndRelease { .. } => "stop",
            Self::PromptExternalUrl { .. } => "prompt",
            Self::ShowUnsupported { .. } => "unsupported",
            Self::ShowError { .. } => "error",
            Self::WakeAt { .. } => "wake",
        }
    }
}

/// An ordered list of effects. Steady state is [`Effects::none`], which allocates nothing.
#[derive(Debug)]
pub struct Effects<E> {
    items: Vec<E>,
}

impl<E> Default for Effects<E> {
    fn default() -> Self {
        Self { items: Vec::new() }
    }
}

impl<E> Effects<E> {
    pub fn none() -> Self {
        Self::default()
    }

    pub fn one(item: E) -> Self {
        Self { items: vec![item] }
    }

    pub fn push(&mut self, item: E) {
        self.items.push(item);
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, E> {
        self.items.iter()
    }

    pub fn as_slice(&self) -> &[E] {
        &self.items
    }

    pub fn into_vec(self) -> Vec<E> {
        self.items
    }
}

impl<E> IntoIterator for Effects<E> {
    type Item = E;
    type IntoIter = std::vec::IntoIter<E>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.into_iter()
    }
}

impl<'a, E> IntoIterator for &'a Effects<E> {
    type Item = &'a E;
    type IntoIter = std::slice::Iter<'a, E>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

/// What the caller tells the machine. Async answers carry the ticket they answer.
#[derive(Debug)]
pub enum Event<C> {
    /// A page's media was discovered (or an edit added it). Idempotent.
    Media { key: MediaKey, rendition: Arc<MediaRendition> },
    /// The person clicked the clip or otherwise asked for it. `user_gesture: false` is a page
    /// open, page visibility or another document-driven trigger: it never starts playback.
    Activate { key: MediaKey, user_gesture: bool },
    /// A rendition action's `/OP` (ISO 32000-2 Table 218).
    Rendition { key: MediaKey, op: RenditionOp, rendition: Option<Arc<MediaRendition>>, user_gesture: bool },
    /// A `/RichMediaExecute` command (Table 222). Closed set; unknown names are no-ops.
    Execute { key: MediaKey, command: Arc<str>, args: Vec<f64>, user_gesture: bool },
    /// The prepared player is ready.
    Opened { ticket: Ticket, clip: C, duration: Option<f64> },
    /// The player reached the end of the section it was given.
    Ended { ticket: Ticket },
    /// The browser's autoplay gate rejected an unmuted `play()` (`NotAllowedError`): fall back
    /// to muted playback so the muted state is visible and one click unmutes; if already muted,
    /// pause rather than retrying in a loop.
    AutoplayBlocked { ticket: Ticket },
    /// The player failed after it was issued.
    BackendError { ticket: Ticket, message: Arc<str> },
    Seek { key: MediaKey, seconds: f64 },
    SetVolume { key: MediaKey, volume: f32 },
    SetMuted { key: MediaKey, muted: bool },
    ToggleMute { key: MediaKey },
    /// Per-document / per-tab mute (desktop, web, and tablet tabs): mutes or unmutes all live
    /// and future clips of `doc` without affecting other documents.
    SetDocumentMuted { doc: u64, muted: bool },
    ToggleDocumentMute { doc: u64 },
    /// Phone single-visible-document rule: pause every playing clip (audio and video) of `doc`.
    PauseDocument { doc: u64 },
    SetLooping { key: MediaKey, looping: bool },
    /// The keys the viewport shows. Unchanged from the last report is a no-op.
    PageVisibility { doc: u64, on_screen: OnScreen, now_ms: u64 },
    /// A tab or window holding `doc` went to the background.
    TabHidden { doc: u64 },
    /// The chrome entered or left a window mode (fullscreen is exclusive).
    SetWindow { key: MediaKey, window: WindowMode },
    /// The person accepted an external URL's prompt.
    ConfirmExternal { key: MediaKey },
    /// Every slot of a closed document, in key order.
    DocumentClosed { doc: u64 },
    /// An open document was replaced by an edited overlay (new `Document::id`): clips listed in
    /// `remap` are rekeyed in place without stopping playback; all other slots of `old_doc` stop.
    DocumentReplaced { old_doc: u64, new_doc: u64, remap: Vec<(MediaKey, MediaKey)> },
    /// An annotation or clip was removed (an edit).
    Close { key: MediaKey },
    /// Virtual time advanced, for the off-screen dwell.
    Tick { now_ms: u64 },
}

/// What a slot's player is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Run {
    Playing,
    Paused,
    Ended,
}

/// The resource side of a slot. Only `Live` holds a player handle.
enum Phase<C> {
    Idle,
    Preparing { ticket: Ticket },
    Live { clip: C, run: Run },
    Blocked { uri: Arc<str> },
    Unsupported { reason: Arc<str> },
    Failed { message: Arc<str> },
}

struct Slot<C> {
    kind: MediaKind,
    rendition: Arc<MediaRendition>,
    phase: Phase<C>,
    window: WindowMode,
    prev_window: Option<WindowMode>,
    volume: f32,
    muted: bool,
    section_start: f64,
    section_end: Option<f64>,
    /// The end in force for this repetition (a fractional repeat's last pass is partial).
    play_end: Option<f64>,
    duration: Option<f64>,
    position: f64,
    /// Repetitions left after this one; `None` is forever.
    remaining: Option<f64>,
    stamp: u64,
    generation: u64,
    /// When the inline video left the viewport, with no answer yet.
    hidden_at: Option<u64>,
}

impl<C> Slot<C> {
    fn audible(&self) -> bool {
        matches!(self.phase, Phase::Live { run: Run::Playing, .. }) && !self.muted && self.volume > 0.0
    }

    fn live(&self) -> bool {
        matches!(self.phase, Phase::Live { .. })
    }

    fn playing(&self) -> bool {
        matches!(self.phase, Phase::Live { run: Run::Playing, .. })
    }

    fn paused(&self) -> bool {
        matches!(self.phase, Phase::Live { run: Run::Paused, .. })
    }

    fn ended(&self) -> bool {
        matches!(self.phase, Phase::Live { run: Run::Ended, .. })
    }

    fn ticket(&self, key: MediaKey) -> Ticket {
        Ticket { key, generation: self.generation }
    }

    /// The range a seek is clamped to: the section, narrowed by a fractional pass.
    fn bounds(&self) -> (f64, Option<f64>) {
        (self.section_start, self.play_end.or(self.section_end).or(self.duration))
    }
}

/// The playback machine: every open document's slots in one sorted map.
pub struct Playback<C> {
    slots: BTreeMap<MediaKey, Slot<C>>,
    caps: Caps,
    revision: u64,
    stamp: u64,
    focus: Option<MediaKey>,
    /// The off-screen set last reported for each document, to make a repeat report free.
    visible: BTreeMap<u64, OnScreen>,
    /// Documents currently muted (per-tab mute: survives edits, cleared when closed).
    muted_docs: BTreeSet<u64>,
    pending_url: Option<MediaKey>,
    now: u64,
}

impl<C> Playback<C> {
    pub fn new(caps: Caps) -> Self {
        Self { slots: BTreeMap::new(), caps, revision: 0, stamp: 0, focus: None, visible: BTreeMap::new(), muted_docs: BTreeSet::new(), pending_url: None, now: 0 }
    }

    /// Bumped only when what the overlay shows changes, not on every scroll report.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn keys(&self) -> impl Iterator<Item = MediaKey> + '_ {
        self.slots.keys().copied()
    }

    pub fn live_count(&self) -> usize {
        self.slots.values().filter(|s| s.live()).count()
    }

    pub fn audible_count(&self) -> usize {
        self.slots.values().filter(|s| s.audible()).count()
    }

    /// The one slot allowed to be audible, when one is.
    pub fn focus(&self) -> Option<MediaKey> {
        self.focus
    }

    /// The external URL prompt waiting for an answer.
    pub fn pending_prompt(&self) -> Option<MediaKey> {
        self.pending_url
    }

    pub fn status(&self, key: &MediaKey) -> Option<Status> {
        let slot = self.slots.get(key)?;
        Some(match &slot.phase {
            Phase::Idle => Status::Idle,
            Phase::Preparing { .. } => Status::Preparing,
            Phase::Live { run, .. } => match run {
                Run::Playing => Status::Playing,
                Run::Paused => Status::Paused,
                Run::Ended => Status::Ended,
            },
            Phase::Blocked { uri } => Status::BlockedExternal { uri: uri.clone() },
            Phase::Unsupported { reason } => Status::Unsupported { reason: reason.clone() },
            Phase::Failed { message } => Status::Failed { message: message.clone() },
        })
    }

    pub fn window(&self, key: &MediaKey) -> Option<WindowMode> {
        self.slots.get(key).map(|s| s.window)
    }

    pub fn position(&self, key: &MediaKey) -> Option<f64> {
        self.slots.get(key).map(|s| s.position)
    }

    pub fn volume(&self, key: &MediaKey) -> Option<f32> {
        self.slots.get(key).map(|s| s.volume)
    }

    pub fn is_muted(&self, key: &MediaKey) -> Option<bool> {
        self.slots.get(key).map(|s| s.muted)
    }

    /// Whether `doc` is muted (per-tab / per-document mute, preserved across edits, cleared on close).
    pub fn is_document_muted(&self, doc: u64) -> bool {
        self.muted_docs.contains(&doc)
    }

    /// Whether any clip in `doc` is currently playing.
    pub fn is_document_playing(&self, doc: u64) -> bool {
        self.slots.iter().any(|(k, s)| k.doc == doc && s.playing())
    }

    /// Tab audio indicator state for `doc`: crossed-out while muted, speaker while playing, else none.
    pub fn tab_audio_state(&self, doc: u64) -> TabAudio {
        TabAudio::from_playback(self.is_document_playing(doc), self.muted_docs.contains(&doc))
    }

    pub fn is_playing(&self, key: &MediaKey) -> bool {
        self.slots.get(key).is_some_and(Slot::playing)
    }

    pub fn is_audible(&self, key: &MediaKey) -> bool {
        self.slots.get(key).is_some_and(Slot::audible)
    }

    /// The ticket the slot's current generation answers for (an executor's `Ended` carries it).
    pub fn ticket(&self, key: &MediaKey) -> Option<Ticket> {
        self.slots.get(key).map(|s| s.ticket(*key))
    }

    /// The rendition the slot is bound to.
    pub fn rendition(&self, key: &MediaKey) -> Option<&Arc<MediaRendition>> {
        self.slots.get(key).map(|s| &s.rendition)
    }

    fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    fn next_stamp(&mut self) -> u64 {
        self.stamp = self.stamp.wrapping_add(1);
        self.stamp
    }

    /// The mode a rendition asks for.
    fn mode_of(rendition: &MediaRendition) -> WindowMode {
        match (&rendition.window, rendition.kind) {
            (MediaWindow::Fullscreen, _) => WindowMode::Fullscreen,
            (MediaWindow::Floating { .. }, _) => WindowMode::Floating,
            (MediaWindow::Hidden, MediaKind::Audio) => WindowMode::AudioBar,
            _ => WindowMode::Inline,
        }
    }

    fn insert(&mut self, key: MediaKey, rendition: Arc<MediaRendition>) {
        if self.slots.contains_key(&key) {
            return;
        }
        let volume = if rendition.play.volume.is_finite() { rendition.play.volume.clamp(0.0, 1.0) } else { 1.0 };
        let remaining = match rendition.play.repeat {
            MediaRepeat::Forever => None,
            MediaRepeat::Times(n) => Some(if n.is_finite() { n.max(0.0) as f64 } else { 1.0 }),
        };
        let window = Self::mode_of(&rendition);
        let stamp = self.next_stamp();
        let start = rendition.play.start_sec.filter(|v| v.is_finite()).unwrap_or(0.0).max(0.0);
        let end = rendition.play.end_sec.filter(|v| v.is_finite());
        let duration = rendition.play.duration_sec.filter(|v| !v.is_nan());
        self.slots.insert(
            key,
            Slot {
                kind: rendition.kind,
                rendition,
                phase: Phase::Idle,
                window,
                prev_window: None,
                volume,
                muted: self.muted_docs.contains(&key.doc),
                section_start: start,
                section_end: end,
                play_end: end,
                duration,
                position: start,
                remaining,
                stamp,
                generation: 0,
                hidden_at: None,
            },
        );
        self.touch();
    }

    /// The single point that starts a clip: any other playing slot in the same document is
    /// paused first, and an audible start also pauses any audible slot process-wide, so no caller
    /// can produce two. A muted or silent clip takes no focus.
    fn start_playing(&mut self, key: MediaKey, fx: &mut Effects<Effect<C>>) {
        let Some(slot) = self.slots.get(&key) else { return };
        if !slot.live() {
            return;
        }
        let audible = !slot.muted && slot.volume > 0.0;
        let others: Vec<MediaKey> = self
            .slots
            .iter()
            .filter(|(k, s)| **k != key && s.playing() && (k.doc == key.doc || (audible && s.audible())))
            .map(|(k, _)| *k)
            .collect();
        for other in others {
            if let Some(s) = self.slots.get_mut(&other)
                && let Phase::Live { run, .. } = &mut s.phase
                && *run == Run::Playing
            {
                *run = Run::Paused;
                fx.push(Effect::Pause { ticket: s.ticket(other) });
            }
        }
        if audible {
            self.focus = Some(key);
        } else if self.focus == Some(key) {
            self.focus = None;
        }
        let restamp = self.slots.get(&key).is_some_and(|s| !s.playing());
        let stamp = restamp.then(|| self.next_stamp());
        if let Some(slot) = self.slots.get_mut(&key)
            && let Phase::Live { run, .. } = &mut slot.phase
        {
            *run = Run::Playing;
            if let Some(stamp) = stamp {
                slot.stamp = stamp;
            }
        }
        self.touch();
    }

    /// Stop and release a slot; its player leaves in the effect.
    fn stop(&mut self, key: MediaKey, fx: &mut Effects<Effect<C>>) {
        let Some(slot) = self.slots.remove(&key) else { return };
        let ticket = slot.ticket(key);
        if let Phase::Live { clip, .. } = slot.phase {
            fx.push(Effect::StopAndRelease { ticket, clip });
        }
        if self.focus == Some(key) {
            self.focus = None;
        }
        if self.pending_url == Some(key) {
            self.pending_url = None;
        }
        self.touch();
    }

    fn pause(&mut self, key: MediaKey, fx: &mut Effects<Effect<C>>) {
        let Some(slot) = self.slots.get_mut(&key) else { return };
        if let Phase::Live { run, .. } = &mut slot.phase
            && *run == Run::Playing
        {
            *run = Run::Paused;
            fx.push(Effect::Pause { ticket: slot.ticket(key) });
            if self.focus == Some(key) {
                self.focus = None;
            }
            self.touch();
        }
    }

    fn resume(&mut self, key: MediaKey, fx: &mut Effects<Effect<C>>) {
        if self.slots.get(&key).is_some_and(Slot::paused) {
            self.start_playing(key, fx);
            let ticket = self.slots[&key].ticket(key);
            fx.push(Effect::Play { ticket });
        }
    }

    /// Replay an ended association from its start, with its repetition count fresh.
    fn restart(&mut self, key: MediaKey, fx: &mut Effects<Effect<C>>) {
        let Some(slot) = self.slots.get(&key) else { return };
        let start = slot.section_start;
        let end = slot.section_end.or(slot.duration);
        let remaining = match slot.rendition.play.repeat {
            MediaRepeat::Forever => None,
            MediaRepeat::Times(n) => Some(if n.is_finite() { n.max(0.0) as f64 } else { 1.0 }),
        };
        let first_end = match (remaining, end) {
            (Some(r), Some(e)) if r > 0.0 && r < 1.0 => Some(start + (e - start).max(0.0) * r),
            _ => end,
        };
        let ticket = slot.ticket(key);
        if let Some(slot) = self.slots.get_mut(&key) {
            slot.remaining = remaining;
            slot.position = start;
            slot.play_end = first_end;
            if let Phase::Live { run, .. } = &mut slot.phase {
                *run = Run::Paused;
            }
        }
        fx.push(Effect::Seek { ticket, seconds: start });
        self.start_playing(key, fx);
        let ticket = self.slots[&key].ticket(key);
        fx.push(Effect::Play { ticket });
    }

    /// Set a slot's failure/blocked state, with the display effect that shows it.
    fn fail(&mut self, key: MediaKey, status: Status, fx: &mut Effects<Effect<C>>) {
        let Some(slot) = self.slots.get_mut(&key) else { return };
        let rendered = match status {
            Status::Unsupported { reason } => {
                slot.phase = Phase::Unsupported { reason: reason.clone() };
                Effect::ShowUnsupported { key, reason }
            }
            Status::Failed { message } => {
                slot.phase = Phase::Failed { message: message.clone() };
                Effect::ShowError { key, message }
            }
            Status::BlockedExternal { uri } => {
                slot.phase = Phase::Blocked { uri: uri.clone() };
                self.pending_url = Some(key);
                Effect::PromptExternalUrl { key, uri }
            }
            _ => return,
        };
        fx.push(rendered);
        self.touch();
    }

    /// Bind and prepare the slot's own rendition. `user_gesture` decides whether the new clip may
    /// also start playing; the prepare itself is a user gesture's work only.
    fn prepare(&mut self, key: MediaKey, user_gesture: bool, allow_external: bool, fx: &mut Effects<Effect<C>>) {
        // Preparing is a person's work: a page open or a hover never starts it either.
        if !user_gesture {
            return;
        }
        let Some(slot) = self.slots.get(&key) else { return };
        if matches!(slot.phase, Phase::Preparing { .. } | Phase::Live { .. }) {
            return;
        }
        // Only a clip the document listed as video or audio may reach a player: 3D, Flash and
        // unrecognised containers are not made playable by looking at their source alone.
        if !matches!(slot.kind, MediaKind::Video | MediaKind::Audio) {
            let reason: Arc<str> = Arc::from("this clip isn't played");
            if let Some(slot) = self.slots.get_mut(&key) {
                slot.phase = Phase::Unsupported { reason: reason.clone() };
            }
            fx.push(Effect::ShowUnsupported { key, reason });
            self.touch();
            return;
        }
        let source = slot.rendition.source.clone();
        let will_be_audible = slot.volume > 0.0 && !slot.muted;
        let playable = matches!(source, MediaSource::Embedded { .. } | MediaSource::LegacySound { .. })
            || (allow_external && matches!(source, MediaSource::ExternalUrl { .. }));
        if playable {
                // Silence now, not when the new player is ready: the old clip must not overlap
                // the extraction. A muted or silent new clip still settles its own document, but
                // doesn't contend for focus or silence another document.
                let others: Vec<MediaKey> = self
                    .slots
                    .iter()
                    .filter(|(k, s)| **k != key && s.playing() && (k.doc == key.doc || (will_be_audible && s.audible())))
                    .map(|(k, _)| *k)
                    .collect();
                for other in others {
                    if let Some(s) = self.slots.get_mut(&other)
                        && let Phase::Live { run, .. } = &mut s.phase
                        && *run == Run::Playing
                    {
                        *run = Run::Paused;
                        fx.push(Effect::Pause { ticket: s.ticket(other) });
                    }
                }
                if will_be_audible && self.focus.is_some_and(|f| f != key) {
                    self.focus = None;
                }
                let stamp = self.next_stamp();
                let slot = self.slots.get_mut(&key).expect("the slot was just read");
                slot.generation = slot.generation.wrapping_add(1);
                slot.stamp = stamp;
                // A retry starts the association over.
                slot.position = slot.section_start;
                slot.play_end = slot.section_end.or(slot.duration);
                slot.remaining = match slot.rendition.play.repeat {
                    MediaRepeat::Forever => None,
                    MediaRepeat::Times(n) => Some(if n.is_finite() { n.max(0.0) as f64 } else { 1.0 }),
                };
                let ticket = slot.ticket(key);
                slot.phase = Phase::Preparing { ticket };
                self.touch();
                fx.push(Effect::Prepare { ticket, key, source });
        } else {
            match source {
                MediaSource::ExternalUrl { uri, .. } => {
                    let uri: Arc<str> = Arc::from(uri);
                    self.fail(key, Status::BlockedExternal { uri }, fx);
                }
                MediaSource::ExternalFile { .. } => {
                    self.fail(key, Status::Unsupported { reason: Arc::from("a clip outside the document isn't opened") }, fx);
                }
                MediaSource::Unsupported { reason } => {
                    self.fail(key, Status::Unsupported { reason: Arc::from(reason) }, fx);
                }
                _ => {}
            }
        }
    }

    /// Demote any other fullscreen slot, pausing it if it is audible. The new slot keeps the
    /// mode it came from so leaving fullscreen returns there.
    fn enter_fullscreen(&mut self, key: MediaKey, fx: &mut Effects<Effect<C>>) {
        let Some(slot) = self.slots.get_mut(&key) else { return };
        // A clip can be born fullscreen (its rendition's `/W 1`): it still takes the screen
        // from whichever clip held it.
        if slot.window != WindowMode::Fullscreen {
            slot.prev_window = Some(slot.window);
            slot.window = WindowMode::Fullscreen;
        }
        let others: Vec<MediaKey> = self.slots.iter().filter(|(k, s)| **k != key && s.window == WindowMode::Fullscreen).map(|(k, _)| *k).collect();
        for other in others {
            if let Some(s) = self.slots.get_mut(&other) {
                s.window = s.prev_window.take().unwrap_or(WindowMode::Inline);
                if let Phase::Live { run, .. } = &mut s.phase
                    && *run == Run::Playing
                    && !s.muted
                    && s.volume > 0.0
                {
                    *run = Run::Paused;
                    fx.push(Effect::Pause { ticket: s.ticket(other) });
                }
            }
            if self.focus == Some(other) {
                self.focus = None;
            }
        }
        self.touch();
    }

    fn set_window(&mut self, key: MediaKey, window: WindowMode, fx: &mut Effects<Effect<C>>) {
        if window == WindowMode::Fullscreen {
            self.enter_fullscreen(key, fx);
            return;
        }
        let Some(slot) = self.slots.get_mut(&key) else { return };
        if slot.window == window {
            return;
        }
        slot.window = window;
        slot.prev_window = None;
        self.touch();
    }

    fn seek_to(&mut self, key: MediaKey, seconds: f64, fx: &mut Effects<Effect<C>>) {
        let Some(slot) = self.slots.get(&key) else { return };
        if matches!(slot.phase, Phase::Idle | Phase::Blocked { .. } | Phase::Unsupported { .. } | Phase::Failed { .. }) {
            return;
        }
        let (start, end) = slot.bounds();
        let at = sanitize(seconds, start, end);
        let live = matches!(slot.phase, Phase::Live { .. });
        let ticket = slot.ticket(key);
        if let Some(slot) = self.slots.get_mut(&key) {
            slot.position = at;
        }
        if live {
            fx.push(Effect::Seek { ticket, seconds: at });
            self.touch();
        }
    }

    fn set_volume(&mut self, key: MediaKey, volume: f32, fx: &mut Effects<Effect<C>>) {
        if !volume.is_finite() {
            return;
        }
        let volume = volume.clamp(0.0, 1.0);
        let Some(slot) = self.slots.get_mut(&key) else { return };
        if slot.volume == volume {
            return;
        }
        slot.volume = volume;
        let ticket = slot.ticket(key);
        let playing = slot.playing();
        let muted = slot.muted;
        fx.push(Effect::SetVolume { ticket, volume });
        self.touch();
        if volume > 0.0 && !muted && playing {
            // Unmuting a playing clip reclaims focus; the choke point pauses the one that had it.
            self.start_playing(key, fx);
        } else if self.focus == Some(key) {
            self.focus = None;
        }
    }

    fn set_muted(&mut self, key: MediaKey, muted: bool, fx: &mut Effects<Effect<C>>) {
        // Tab mute overrides clip-level unmute (e.g. a document's RichMediaExecute "unmute"):
        // only unmuting the tab lifts tab mute.
        let muted = muted || self.muted_docs.contains(&key.doc);
        let Some(slot) = self.slots.get(&key) else { return };
        if slot.muted == muted {
            return;
        }
        let ticket = slot.ticket(key);
        let playing = slot.playing();
        let volume = slot.volume;
        if let Some(slot) = self.slots.get_mut(&key) {
            slot.muted = muted;
        }
        fx.push(Effect::SetMuted { ticket, muted });
        self.touch();
        if muted {
            if self.focus == Some(key) {
                self.focus = None;
            }
        } else if playing && volume > 0.0 {
            self.start_playing(key, fx);
        }
    }

    fn execute(&mut self, key: MediaKey, command: &str, args: &[f64], user_gesture: bool, fx: &mut Effects<Effect<C>>) {
        // Security invariant: a document's /RichMediaExecute may start playback only on a person's
        // gesture. Pause, stop, seek and volume act on a clip a gesture already started and never
        // take an idle clip into playback, so they need no gesture of their own.
        match command {
            "play" => {
                if !user_gesture {
                    return;
                }
                if let Some(at) = args.first().copied() {
                    self.seek_to(key, at, fx);
                }
                match self.status(&key) {
                    Some(Status::Idle) => self.prepare(key, true, false, fx),
                    Some(Status::Ended) => self.restart(key, fx),
                    Some(Status::Paused) => {
                        self.start_playing(key, fx);
                        let ticket = self.slots[&key].ticket(key);
                        fx.push(Effect::Play { ticket });
                    }
                    _ => {}
                }
            }
            "pause" => self.pause(key, fx),
            "playPause" | "togglePause" => {
                if self.slots.get(&key).is_some_and(Slot::playing) {
                    self.pause(key, fx);
                } else if !user_gesture {
                } else if self.slots.get(&key).is_some_and(Slot::ended) {
                    self.restart(key, fx);
                } else if self.slots.get(&key).is_some_and(Slot::paused) {
                    self.start_playing(key, fx);
                    let ticket = self.slots[&key].ticket(key);
                    fx.push(Effect::Play { ticket });
                }
            }
            "stop" => {
                self.pause(key, fx);
                let start = self.slots.get(&key).map(|s| s.section_start);
                if let Some(start) = start {
                    self.seek_to(key, start, fx);
                }
            }
            "rewind" => {
                let start = self.slots.get(&key).map(|s| s.section_start);
                if let Some(start) = start {
                    self.seek_to(key, start, fx);
                }
            }
            "seek" => {
                if let Some(at) = args.first().copied() {
                    self.seek_to(key, at, fx);
                }
            }
            "volume" | "setVolume" => {
                if let Some(v) = args.first().copied() {
                    // The command's volume is a fraction; 0..=100 from a writer is read as percent.
                    let v = if v > 1.0 { v / 100.0 } else { v };
                    self.set_volume(key, v as f32, fx);
                    if self.slots.get(&key).is_some_and(|s| s.muted) {
                        self.set_muted(key, false, fx);
                    }
                }
            }
            "mute" | "toggleMute" => {
                let muted = self.slots.get(&key).is_some_and(|s| s.muted);
                self.set_muted(key, !muted, fx);
            }
            "unmute" => self.set_muted(key, false, fx),
            // The command comes from the document: an unknown one is data, not an error.
            _ => {}
        }
    }

    fn autoplay_blocked(&mut self, ticket: Ticket, fx: &mut Effects<Effect<C>>) {
        let key = ticket.key;
        let Some(slot) = self.slots.get(&key) else { return };
        if slot.generation != ticket.generation || !slot.playing() {
            return;
        }
        if !slot.muted {
            if let Some(slot) = self.slots.get_mut(&key) {
                slot.muted = true;
            }
            self.touch();
            fx.push(Effect::SetMuted { ticket, muted: true });
            fx.push(Effect::Play { ticket });
        } else {
            // Even muted playback was refused: pause cleanly rather than looping.
            self.pause(key, fx);
        }
    }

    fn ended(&mut self, ticket: Ticket, fx: &mut Effects<Effect<C>>) {
        let key = ticket.key;
        let Some(slot) = self.slots.get(&key) else { return };
        if slot.generation != ticket.generation || !slot.playing() {
            return;
        }
        // A forever loop over a clip with no end would spin: freeze on the final frame instead.
        let infinite = matches!(slot.duration, Some(d) if d.is_infinite()) && slot.section_end.is_none();
        let start = slot.section_start;
        let end = slot.play_end.or(slot.section_end).or(slot.duration);
        let empty = end.is_some_and(|e| e - start <= 1e-9);
        match slot.remaining {
            None if infinite || empty => {
                if let Some(s) = self.slots.get_mut(&key) {
                    s.remaining = Some(0.0);
                    if let Phase::Live { run, .. } = &mut s.phase {
                        *run = Run::Ended;
                    }
                    s.position = end.unwrap_or(start);
                }
                self.focus = None;
                self.touch();
            }
            None => {
                if let Some(s) = self.slots.get_mut(&key) {
                    s.position = start;
                    s.play_end = end;
                }
                let at = self.slots[&key].ticket(key);
                fx.push(Effect::Seek { ticket: at, seconds: start });
                self.start_playing(key, fx);
                let at = self.slots[&key].ticket(key);
                fx.push(Effect::Play { ticket: at });
            }
            Some(r) => {
                let left = r - 1.0;
                if left > 0.0 {
                    // A fractional repetition's final pass stops partway through the section.
                    let span = end.map(|e| (e - start).max(0.0));
                    let partial = if left < 1.0 { span.map(|s| start + s * left) } else { end };
                    if let Some(s) = self.slots.get_mut(&key) {
                        s.remaining = Some(left);
                        s.play_end = partial;
                        s.position = start;
                    }
                    let at = self.slots[&key].ticket(key);
                    fx.push(Effect::Seek { ticket: at, seconds: start });
                    self.start_playing(key, fx);
                    let at = self.slots[&key].ticket(key);
                    fx.push(Effect::Play { ticket: at });
                } else {
                    if let Some(s) = self.slots.get_mut(&key) {
                        s.remaining = Some(0.0);
                        if let Phase::Live { run, .. } = &mut s.phase {
                            *run = Run::Ended;
                        }
                        s.position = end.unwrap_or(s.position);
                    }
                    if self.focus == Some(key) {
                        self.focus = None;
                    }
                    self.touch();
                }
            }
        }
    }

    fn opened(&mut self, ticket: Ticket, clip: C, duration: Option<f64>, fx: &mut Effects<Effect<C>>) {
        let key = ticket.key;
        let Some(slot) = self.slots.get(&key) else { return };
        if !matches!(slot.phase, Phase::Preparing { ticket: held } if held == ticket) {
            // A stale answer: the clip drops here, after the step, as the caller's own handle.
            return;
        }
        // The process's live-player budget: evict the least recently used paused or ended slot,
        // else the least recently used silent one. If nothing can go, refuse this one.
        if self.caps.max_players > 0 && self.live_count() >= self.caps.max_players {
            let victim = self
                .slots
                .iter()
                .filter(|(_, s)| s.live() && (s.paused() || s.ended() || !s.audible()))
                .min_by_key(|(_, s)| s.stamp)
                .map(|(k, _)| *k);
            match victim {
                Some(victim) => self.stop(victim, fx),
                None => {
                    if let Some(s) = self.slots.get_mut(&key) {
                        s.phase = Phase::Idle;
                    }
                    self.touch();
                    fx.push(Effect::StopAndRelease { ticket, clip });
                    return;
                }
            }
        }
        let declared = self.slots[&key].duration;
        let duration = duration.filter(|d| !d.is_nan()).or(declared);
        let start = self.slots[&key].section_start;
        let end = self.slots[&key].section_end.or(duration).map(|e| e.max(start));
        let remaining = self.slots[&key].remaining;
        let position = self.slots[&key].position;
        let muted = self.slots[&key].muted;
        let volume = self.slots[&key].volume;
        let hidden = self.slots[&key].hidden_at.is_some() && self.slots[&key].kind == MediaKind::Video && self.slots[&key].window == WindowMode::Inline;
        let stamp = self.next_stamp();
        // A fraction below one plays that part of the section once.
        let first_end = match (remaining, end) {
            (Some(r), Some(e)) if r > 0.0 && r < 1.0 => Some(start + (e - start).max(0.0) * r),
            _ => end,
        };
        let run = if remaining.is_some_and(|r| r <= 0.0) { Run::Ended } else { Run::Paused };
        if let Some(s) = self.slots.get_mut(&key) {
            s.duration = duration;
            s.play_end = first_end;
            s.section_end = end;
            s.position = position.max(start);
            s.stamp = stamp;
            s.phase = Phase::Live { clip, run };
        }
        if self.slots[&key].window == WindowMode::Fullscreen {
            self.enter_fullscreen(key, fx);
        }
        let ticket = self.slots[&key].ticket(key);
        fx.push(Effect::SetVolume { ticket, volume });
        if muted {
            fx.push(Effect::SetMuted { ticket, muted: true });
        }
        if position > 0.0 {
            fx.push(Effect::Seek { ticket, seconds: position });
        }
        if remaining.is_some_and(|r| r <= 0.0) || hidden {
            self.touch();
            return;
        }
        self.start_playing(key, fx);
        let ticket = self.slots[&key].ticket(key);
        fx.push(Effect::Play { ticket });
    }

    fn page_visibility(&mut self, doc: u64, on_screen: OnScreen, now_ms: u64, fx: &mut Effects<Effect<C>>) {
        if self.visible.get(&doc) == Some(&on_screen) {
            return;
        }
        self.visible.insert(doc, on_screen);
        self.now = self.now.max(now_ms);
        let mine: Vec<MediaKey> = self.slots.iter().filter(|(k, s)| k.doc == doc && s.kind == MediaKind::Video && s.window == WindowMode::Inline).map(|(k, _)| *k).collect();
        let mut changed = false;
        for key in mine {
            let on = on_screen.contains(key);
            if on {
                if let Some(slot) = self.slots.get_mut(&key)
                    && slot.hidden_at.take().is_some()
                {
                    changed = true;
                }
            } else if let Some(slot) = self.slots.get_mut(&key) {
                let active = matches!(slot.phase, Phase::Live { run: Run::Playing | Run::Paused, .. } | Phase::Preparing { .. });
                if active && slot.hidden_at.is_none() {
                    slot.hidden_at = Some(now_ms);
                    fx.push(Effect::WakeAt { ms: now_ms.saturating_add(self.caps.off_screen_ms) });
                }
            }
        }
        if changed {
            self.touch();
        }
    }

    fn tick(&mut self, now_ms: u64, fx: &mut Effects<Effect<C>>) {
        self.now = self.now.max(now_ms);
        let due: Vec<MediaKey> = self
            .slots
            .iter()
            .filter(|(_, s)| s.hidden_at.is_some_and(|at| now_ms.saturating_sub(at) >= self.caps.off_screen_ms))
            .map(|(k, _)| *k)
            .collect();
        for key in due {
            self.stop(key, fx);
        }
    }

    fn tab_hidden(&mut self, doc: u64, fx: &mut Effects<Effect<C>>) {
        let keys: Vec<MediaKey> = self.slots.iter().filter(|(k, _)| k.doc == doc).map(|(k, _)| *k).collect();
        for key in keys {
            let (mode, video) = {
                let Some(slot) = self.slots.get(&key) else { continue };
                (slot.window, slot.kind == MediaKind::Video)
            };
            if mode == WindowMode::Fullscreen && video {
                // Nothing can be fullscreen in a background tab: back to the mode it came from.
                let back = self.slots.get(&key).and_then(|s| s.prev_window).unwrap_or(WindowMode::Inline);
                self.set_window(key, back, fx);
                self.pause(key, fx);
            } else if mode == WindowMode::Inline && video {
                // A video's content is its frames; audio has none and keeps playing.
                self.pause(key, fx);
            }
        }
    }

    fn document_closed(&mut self, doc: u64, fx: &mut Effects<Effect<C>>) {
        let keys: Vec<MediaKey> = self.slots.keys().copied().filter(|k| k.doc == doc).collect();
        for key in keys {
            self.stop(key, fx);
        }
        self.visible.remove(&doc);
        self.muted_docs.remove(&doc);
        if self.pending_url.is_some_and(|k| k.doc == doc) {
            self.pending_url = None;
        }
    }

    fn set_document_muted(&mut self, doc: u64, muted: bool, fx: &mut Effects<Effect<C>>) {
        let keys: Vec<MediaKey> = self.slots.keys().copied().filter(|k| k.doc == doc).collect();
        if muted {
            let changed = self.muted_docs.insert(doc);
            for key in keys {
                self.set_muted(key, true, fx);
            }
            if changed {
                self.touch();
            }
            return;
        }
        // Unmute: lift every slot's mute first, in key order, without starting anything. Starting
        // inside this loop would let the highest key win instead of the clip started last.
        let changed = self.muted_docs.remove(&doc);
        for key in keys {
            let Some(slot) = self.slots.get_mut(&key) else { continue };
            if !slot.muted {
                continue;
            }
            slot.muted = false;
            let ticket = slot.ticket(key);
            fx.push(Effect::SetMuted { ticket, muted: false });
            self.touch();
        }
        // Resume exactly one clip: the one most recently started or resumed. Any other playing
        // slot of the document is paused first as a belt-and-braces against stale state.
        let winner = self
            .slots
            .iter()
            .filter(|(k, s)| k.doc == doc && s.playing() && s.volume > 0.0)
            .max_by_key(|(_, s)| s.stamp)
            .map(|(k, _)| *k);
        if let Some(winner) = winner {
            let others: Vec<MediaKey> = self
                .slots
                .iter()
                .filter(|(k, s)| **k != winner && k.doc == doc && s.playing())
                .map(|(k, _)| *k)
                .collect();
            for other in others {
                if let Some(s) = self.slots.get_mut(&other)
                    && let Phase::Live { run, .. } = &mut s.phase
                    && *run == Run::Playing
                {
                    *run = Run::Paused;
                    fx.push(Effect::Pause { ticket: s.ticket(other) });
                }
            }
            self.start_playing(winner, fx);
        }
        if changed {
            self.touch();
        }
    }

    /// Phone single-visible-document rule: pause every playing clip (both audio and video) of
    /// `doc` when leaving it, returning to the library, or backgrounding the app.
    fn pause_document(&mut self, doc: u64, fx: &mut Effects<Effect<C>>) {
        let keys: Vec<MediaKey> = self.slots.iter().filter(|(k, s)| k.doc == doc && s.playing()).map(|(k, _)| *k).collect();
        for key in keys {
            self.pause(key, fx);
        }
    }

    /// Rekey surviving clips from an edited document's old overlay id to its new id, stopping only
    /// clips that were removed or replaced by the edit.
    fn document_replaced(&mut self, old_doc: u64, new_doc: u64, remap: &[(MediaKey, MediaKey)], fx: &mut Effects<Effect<C>>) {
        let map: BTreeMap<MediaKey, MediaKey> = remap.iter().copied().filter(|(o, n)| o.doc == old_doc && n.doc == new_doc).collect();
        let old_keys: Vec<MediaKey> = self.slots.keys().copied().filter(|k| k.doc == old_doc).collect();
        let mut changed = false;
        for key in &old_keys {
            if !map.contains_key(key) {
                self.stop(*key, fx);
                changed = true;
            }
        }
        let mut moved = Vec::new();
        for key in old_keys {
            if let Some(&new_key) = map.get(&key)
                && let Some(mut slot) = self.slots.remove(&key)
            {
                if let Phase::Preparing { ticket } = &mut slot.phase {
                    ticket.key = new_key;
                }
                moved.push((new_key, slot));
                changed = true;
            }
        }
        for (new_key, slot) in moved {
            self.slots.insert(new_key, slot);
        }
        if let Some(f) = self.focus
            && f.doc == old_doc
        {
            self.focus = map.get(&f).copied();
            changed = true;
        }
        if let Some(p) = self.pending_url
            && p.doc == old_doc
        {
            self.pending_url = map.get(&p).copied();
            changed = true;
        }
        if self.muted_docs.remove(&old_doc) {
            self.muted_docs.insert(new_doc);
            changed = true;
        }
        if let Some(vis) = self.visible.remove(&old_doc) {
            let keys: Vec<MediaKey> = vis.keys[..vis.n as usize].iter().filter_map(|k| map.get(k).copied()).collect();
            let remapped = OnScreen::new(&keys);
            if remapped.n > 0 {
                self.visible.insert(new_doc, remapped);
            }
        }
        if changed {
            self.touch();
        }
    }
}

/// Clamp `v` into `[start, end]`, sanitising NaN and the infinities at the boundary.
fn sanitize(v: f64, start: f64, end: Option<f64>) -> f64 {
    let mut v = if v.is_nan() { start } else { v };
    if v < start {
        v = start;
    }
    if let Some(end) = end
        && v > end
    {
        v = end;
    }
    v
}

/// One event, one answer. Total: an event for a state it doesn't apply to has no effect.
pub fn step<C>(p: &mut Playback<C>, event: Event<C>) -> Effects<Effect<C>> {
    let mut fx = Effects::none();
    match event {
        Event::Media { key, rendition } => p.insert(key, rendition),
        Event::Activate { key, user_gesture } => {
            // A page open, page visibility, an OpenAction or a hover is not a person's click:
            // playback only starts on one.
            if !user_gesture {
                return fx;
            }
            match p.status(&key) {
                Some(Status::Idle) => p.prepare(key, true, false, &mut fx),
                Some(Status::BlockedExternal { .. }) => {
                    // Ask again; the person may have dismissed the first prompt.
                    if let Some(slot) = p.slots.get(&key)
                        && let Phase::Blocked { uri } = &slot.phase
                    {
                        p.pending_url = Some(key);
                        fx.push(Effect::PromptExternalUrl { key, uri: uri.clone() });
                    }
                }
                Some(Status::Paused) => p.resume(key, &mut fx),
                Some(Status::Ended) => p.restart(key, &mut fx),
                _ => {}
            }
        }
        Event::Rendition { key, op, rendition, user_gesture } => {
            // A document-driven play (page open, page visible, an OpenAction) is not a person's
            // click: it neither starts nor replaces an association.
            if !user_gesture && matches!(op, RenditionOp::Play | RenditionOp::PlayOrResume | RenditionOp::Resume) {
                return fx;
            }
            let provided = rendition.clone();
            if let Some(r) = rendition {
                p.insert(key, r);
            }
            match op {
                RenditionOp::Play => {
                    // OP 0 replaces any association on the target and starts from its beginning —
                    // except the target itself, paused on the rendition the action names: there
                    // the person's press resumes where it stopped (a link that names the rendition,
                    // pressed again, must not throw away the place they were at). A different
                    // rendition's source, or any state but paused, binds anew and starts from 0.
                    let same = provided.as_ref().is_none_or(|r| p.slots.get(&key).is_some_and(|s| s.rendition.source == r.source));
                    if same && p.status(&key) == Some(Status::Paused) {
                        p.resume(key, &mut fx);
                    } else {
                        let bound = provided.or_else(|| p.slots.get(&key).map(|s| s.rendition.clone()));
                        p.stop(key, &mut fx);
                        if let Some(rendition) = bound {
                            p.insert(key, rendition);
                        }
                        if p.slots.get(&key).is_some_and(|s| s.rendition.source.is_playable()) {
                            if user_gesture {
                                p.prepare(key, true, false, &mut fx);
                            }
                        } else if let Some(slot) = p.slots.get(&key)
                            && let MediaSource::ExternalUrl { uri, .. } = &slot.rendition.source
                        {
                            let uri: Arc<str> = Arc::from(uri.as_str());
                            p.fail(key, Status::BlockedExternal { uri }, &mut fx);
                        } else if let Some(slot) = p.slots.get(&key) {
                            let reason: Arc<str> = match &slot.rendition.source {
                                MediaSource::Unsupported { reason } => Arc::from(reason.as_str()),
                                MediaSource::ExternalFile { .. } => Arc::from("a clip outside the document isn't opened"),
                                _ => Arc::from("this clip isn't playable"),
                            };
                            p.fail(key, Status::Unsupported { reason }, &mut fx);
                        }
                        if let Some(slot) = p.slots.get(&key)
                            && matches!(slot.rendition.window, MediaWindow::Fullscreen)
                        {
                            p.enter_fullscreen(key, &mut fx);
                        }
                    }
                }
                RenditionOp::Stop => p.stop(key, &mut fx),
                RenditionOp::Pause => p.pause(key, &mut fx),
                RenditionOp::Resume => p.resume(key, &mut fx),
                RenditionOp::PlayOrResume => {
                    // Associated and playing: nothing. Associated and paused: resume it.
                    // Unassociated: bind and play. A target bound to another association is
                    // left alone, exactly as Table 218 says.
                    match p.status(&key) {
                        Some(Status::Playing) => {}
                        Some(Status::Paused) => p.resume(key, &mut fx),
                        Some(Status::Ended) => {
                            if user_gesture {
                                p.restart(key, &mut fx);
                            }
                        }
                        Some(Status::Idle) => {
                            if user_gesture {
                                p.prepare(key, true, false, &mut fx);
                            }
                        }
                        Some(Status::BlockedExternal { .. }) => {
                            if user_gesture
                                && let Some(slot) = p.slots.get(&key)
                                && let Phase::Blocked { uri } = &slot.phase
                            {
                                p.pending_url = Some(key);
                                fx.push(Effect::PromptExternalUrl { key, uri: uri.clone() });
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        Event::Execute { key, command, args, user_gesture } => p.execute(key, &command, &args, user_gesture, &mut fx),
        Event::Opened { ticket, clip, duration } => p.opened(ticket, clip, duration, &mut fx),
        Event::Ended { ticket } => p.ended(ticket, &mut fx),
        Event::AutoplayBlocked { ticket } => p.autoplay_blocked(ticket, &mut fx),
        Event::BackendError { ticket, message } => {
            let key = ticket.key;
            let current = p.slots.get(&key).is_some_and(|s| s.generation == ticket.generation);
            if !current {
                return fx;
            }
            if let Some(slot) = p.slots.get_mut(&key) {
                // The player leaves through the effect; dropping it inside the step would run
                // native teardown in the pure function. The slot stays, showing the failure.
                let old = std::mem::replace(&mut slot.phase, Phase::Failed { message: message.clone() });
                let ticket = slot.ticket(key);
                if let Phase::Live { clip, .. } = old {
                    fx.push(Effect::StopAndRelease { ticket, clip });
                }
                if p.focus == Some(key) {
                    p.focus = None;
                }
                fx.push(Effect::ShowError { key, message });
                p.touch();
            }
        }
        Event::Seek { key, seconds } => p.seek_to(key, seconds, &mut fx),
        Event::SetVolume { key, volume } => p.set_volume(key, volume, &mut fx),
        Event::SetMuted { key, muted } => p.set_muted(key, muted, &mut fx),
        Event::ToggleMute { key } => {
            let muted = p.is_document_muted(key.doc) || p.slots.get(&key).is_some_and(|s| s.muted);
            p.set_document_muted(key.doc, !muted, &mut fx);
        }
        Event::SetDocumentMuted { doc, muted } => p.set_document_muted(doc, muted, &mut fx),
        Event::ToggleDocumentMute { doc } => {
            let muted = p.is_document_muted(doc);
            p.set_document_muted(doc, !muted, &mut fx);
        }
        Event::PauseDocument { doc } => p.pause_document(doc, &mut fx),
        Event::SetLooping { key, looping } => {
            let Some(slot) = p.slots.get_mut(&key) else { return fx };
            slot.remaining = if looping { None } else { Some(1.0) };
            let ticket = slot.ticket(key);
            fx.push(Effect::SetLooping { ticket, looping });
            p.touch();
        }
        Event::PageVisibility { doc, on_screen, now_ms } => p.page_visibility(doc, on_screen, now_ms, &mut fx),
        Event::TabHidden { doc } => p.tab_hidden(doc, &mut fx),
        Event::SetWindow { key, window } => p.set_window(key, window, &mut fx),
        Event::ConfirmExternal { key } => {
            if p.slots.get(&key).is_some_and(|s| matches!(s.phase, Phase::Blocked { .. })) {
                p.pending_url = None;
                // The person accepted: the URL may now be opened by the executor.
                p.prepare(key, true, true, &mut fx);
            }
        }
        Event::DocumentClosed { doc } => p.document_closed(doc, &mut fx),
        Event::DocumentReplaced { old_doc, new_doc, remap } => p.document_replaced(old_doc, new_doc, &remap, &mut fx),
        Event::Close { key } => p.stop(key, &mut fx),
        Event::Tick { now_ms } => p.tick(now_ms, &mut fx),
    }
    // A prompt is live only while its slot is still blocked.
    if let Some(key) = p.pending_url
        && !p.slots.get(&key).is_some_and(|s| matches!(s.phase, Phase::Blocked { .. }))
    {
        p.pending_url = None;
    }
    fx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{MediaPlayParams, MediaWindow, ObjId, TempFile};

    fn clip_rendition(kind: MediaKind, auto_play: bool) -> Arc<MediaRendition> {
        Arc::new(MediaRendition {
            source: MediaSource::Embedded { obj: ObjId::new(10, 0), filename: Some("clip.mp4".into()), mime: Some("video/mp4".into()), size: Some(1024) },
            kind,
            play: MediaPlayParams { auto_play, ..Default::default() },
            window: MediaWindow::Inline,
            temp_file: TempFile::Access,
        })
    }

    #[test]
    fn autoplay_policy_requires_user_gesture_and_falls_back_to_muted_when_blocked() {
        let mut p: Playback<()> = Playback::new(Caps::default());
        let key = MediaKey { doc: 1, page: 0, annot: 1 };
        step(&mut p, Event::Media { key, rendition: clip_rendition(MediaKind::Video, true) });

        // Document-driven triggers (no user gesture) never start playback, even when auto_play is set.
        assert!(step(&mut p, Event::Activate { key, user_gesture: false }).is_empty());
        assert!(step(&mut p, Event::Rendition { key, op: RenditionOp::Play, rendition: None, user_gesture: false }).is_empty());
        assert!(step(&mut p, Event::Rendition { key, op: RenditionOp::PlayOrResume, rendition: None, user_gesture: false }).is_empty());
        assert!(step(&mut p, Event::Rendition { key, op: RenditionOp::Resume, rendition: None, user_gesture: false }).is_empty());
        assert!(step(&mut p, Event::Execute { key, command: Arc::from("play"), args: Vec::new(), user_gesture: false }).is_empty());
        // Commands that only act on a clip a gesture started never take an idle one into playback.
        for command in ["pause", "stop", "seek", "volume", "unmute", "togglePause"] {
            let fx = step(&mut p, Event::Execute { key, command: Arc::from(command), args: vec![5.0], user_gesture: false });
            assert!(!fx.iter().any(|e| matches!(e, Effect::Prepare { .. } | Effect::Play { .. })), "{command} started an idle clip");
        }
        assert_eq!(p.status(&key), Some(Status::Idle));

        // Explicit user gesture prepares, opens, and plays unmuted.
        let fx = step(&mut p, Event::Activate { key, user_gesture: true });
        let ticket = fx.iter().find_map(Effect::ticket).expect("prepare ticket");
        let fx = step(&mut p, Event::Opened { ticket, clip: (), duration: Some(10.0) });
        assert!(fx.iter().any(|e| matches!(e, Effect::Play { .. })));
        assert_eq!(p.status(&key), Some(Status::Playing));
        assert_eq!(p.is_muted(&key), Some(false));

        // Browser autoplay rejection on an unmuted clip falls back to muted playback and surfaces muted state.
        let fx = step(&mut p, Event::AutoplayBlocked { ticket });
        assert_eq!(p.is_muted(&key), Some(true), "muted fallback must visibly mark clip muted");
        assert_eq!(p.status(&key), Some(Status::Playing));
        assert!(fx.iter().any(|e| matches!(e, Effect::SetMuted { muted: true, .. })));
        assert!(fx.iter().any(|e| matches!(e, Effect::Play { .. })));

        // A second rejection while already muted pauses cleanly rather than looping.
        let fx = step(&mut p, Event::AutoplayBlocked { ticket });
        assert_eq!(p.status(&key), Some(Status::Paused));
        assert!(!fx.iter().any(|e| matches!(e, Effect::Play { .. })));

        // A user toggle unmutes cleanly.
        let fx = step(&mut p, Event::ToggleMute { key });
        assert_eq!(p.is_muted(&key), Some(false));
        assert!(fx.iter().any(|e| matches!(e, Effect::SetMuted { muted: false, .. })));
    }

    /// G61: a muted tab still plays one clip at a time, and unmuting resumes the clip started
    /// last, not the highest key that happened to be iterated last.
    #[test]
    fn a_muted_document_plays_one_clip_and_unmute_keeps_the_last_started() {
        let mut p: Playback<u8> = Playback::new(Caps::default());
        let a = MediaKey::new(1, 0, 0);
        let c = MediaKey::new(1, 0, 1);
        let d = MediaKey::new(1, 0, 2);
        for (key, clip) in [(a, 1), (c, 2), (d, 3)] {
            step(&mut p, Event::Media { key, rendition: clip_rendition(MediaKind::Video, false) });
            assert_eq!(p.status(&key), Some(Status::Idle), "clip {clip} starts idle");
        }

        let play = |p: &mut Playback<u8>, key: MediaKey, clip: u8| {
            let fx = step(p, Event::Activate { key, user_gesture: true });
            let ticket = fx.iter().find_map(|e| match e {
                Effect::Prepare { ticket, .. } => Some(*ticket),
                _ => None,
            }).expect("a prepare");
            step(p, Event::Opened { ticket, clip, duration: Some(10.0) });
        };

        play(&mut p, a, 1);
        assert_eq!(p.status(&a), Some(Status::Playing));
        step(&mut p, Event::SetDocumentMuted { doc: 1, muted: true });

        // Higher key d first, then lower key c: the last started clip is c, while a and d must
        // be paused even though the whole document is silent.
        play(&mut p, d, 3);
        play(&mut p, c, 2);
        assert_eq!(p.status(&a), Some(Status::Paused), "muting then starting another clip pauses a");
        assert_eq!(p.status(&d), Some(Status::Paused), "starting c pauses d");
        assert_eq!(p.status(&c), Some(Status::Playing), "only the last started clip plays while muted");

        step(&mut p, Event::SetDocumentMuted { doc: 1, muted: false });
        assert_eq!(p.status(&a), Some(Status::Paused), "unmute does not restart a");
        assert_eq!(p.status(&d), Some(Status::Paused), "unmute does not restart d");
        assert_eq!(p.status(&c), Some(Status::Playing), "unmute keeps c playing");
        assert_eq!(p.focus(), Some(c), "focus is the clip that survives unmute");
    }

    /// A rendition action's `/OP 0` on the clip that is paused on that same rendition resumes it
    /// where it stopped (a clip's own link, pressed again); another rendition's source, or any
    /// other state, still binds anew and starts from the beginning.
    #[test]
    fn op_play_resumes_a_paused_rendition_and_restarts_any_other() {
        let mut p: Playback<u8> = Playback::new(Caps::default());
        let key = MediaKey::new(1, 0, 0);
        let rendition = clip_rendition(MediaKind::Video, false);
        step(&mut p, Event::Media { key, rendition: rendition.clone() });
        let fx = step(&mut p, Event::Activate { key, user_gesture: true });
        let ticket = fx.iter().find_map(Effect::ticket).expect("a prepare");
        step(&mut p, Event::Opened { ticket, clip: 1, duration: Some(20.0) });
        step(&mut p, Event::Execute { key, command: Arc::from("pause"), args: Vec::new(), user_gesture: true });
        step(&mut p, Event::Seek { key, seconds: 7.0 });
        assert_eq!(p.status(&key), Some(Status::Paused));

        let fx = step(&mut p, Event::Rendition { key, op: RenditionOp::Play, rendition: Some(rendition.clone()), user_gesture: true });
        assert!(!fx.iter().any(|e| matches!(e, Effect::Prepare { .. } | Effect::StopAndRelease { .. } | Effect::Seek { .. })), "a resume keeps the player and its place");
        assert!(fx.iter().any(|e| matches!(e, Effect::Play { .. })));
        assert_eq!(p.status(&key), Some(Status::Playing));
        assert_eq!(p.position(&key), Some(7.0));

        // The same target, a different rendition: the association is replaced and starts at 0.
        let other = Arc::new(MediaRendition { source: MediaSource::Embedded { obj: ObjId::new(99, 0), filename: Some("other.mp4".into()), mime: Some("video/mp4".into()), size: Some(64) }, ..(*rendition).clone() });
        step(&mut p, Event::Execute { key, command: Arc::from("pause"), args: Vec::new(), user_gesture: true });
        let fx = step(&mut p, Event::Rendition { key, op: RenditionOp::Play, rendition: Some(other), user_gesture: true });
        assert!(fx.iter().any(|e| matches!(e, Effect::StopAndRelease { .. })));
        assert!(fx.iter().any(|e| matches!(e, Effect::Prepare { .. })));
        assert_eq!(p.position(&key), Some(0.0));
        let ticket = fx.iter().find_map(Effect::ticket).expect("a prepare");
        step(&mut p, Event::Opened { ticket, clip: 2, duration: Some(20.0) });

        // At the end, the same press starts from the beginning rather than resuming.
        let ended = p.ticket(&key).expect("a ticket");
        step(&mut p, Event::Ended { ticket: ended });
        assert_eq!(p.status(&key), Some(Status::Ended));
        let fx = step(&mut p, Event::Rendition { key, op: RenditionOp::Play, rendition: None, user_gesture: true });
        assert!(fx.iter().any(|e| matches!(e, Effect::Prepare { .. })));
        assert_eq!(p.position(&key), Some(0.0));
    }
}