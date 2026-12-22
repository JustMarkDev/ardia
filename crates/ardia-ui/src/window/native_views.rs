use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;

use ardia_engine::NativeViewHandle;
use ardia_state::TabId;
use gpui::{
    App, Corners, FocusHandle, Focusable, Global, Hsla, NativeView, Pixels, Window, WindowId,
};

use crate::keybindings::RunReservedCommand;

struct Owned {
    window: WindowId,
    view: NativeView,
    retired_seen: u64,
    corners: Option<Corners<Pixels>>,
    hole: Corners<Pixels>,
}

#[derive(Default)]
struct NativeOwners {
    views: HashMap<usize, Owned>,
}

impl Global for NativeOwners {}

#[derive(Default)]
pub struct NativeViews {
    slots: HashMap<(TabId, bool), usize>,
    retired_seen: u64,
    refused: std::collections::HashSet<usize>,
}

const RETIRED_KEPT: usize = 1024;

static RETIRED_LATEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static RETIRED_PAGES: std::sync::Mutex<std::collections::VecDeque<(u64, usize)>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

pub fn page_retired(handle: NativeViewHandle) {
    if handle.is_null() {
        return;
    }
    let mut retired = RETIRED_PAGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let next = RETIRED_LATEST.load(std::sync::atomic::Ordering::Acquire) + 1;
    retired.push_back((next, key_of(handle)));
    while retired.len() > RETIRED_KEPT {
        retired.pop_front();
    }
    RETIRED_LATEST.store(next, std::sync::atomic::Ordering::Release);
}

fn retired_since(seen: u64) -> (u64, Vec<(u64, usize)>) {
    let latest = RETIRED_LATEST.load(std::sync::atomic::Ordering::Acquire);
    if latest == seen {
        return (latest, Vec::new());
    }
    let retired = RETIRED_PAGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let latest = retired.back().map_or(latest, |(at, _)| *at);
    let since = retired
        .iter()
        .filter(|(at, _)| *at > seen)
        .copied()
        .collect();
    (latest, since)
}

fn key_of(handle: NativeViewHandle) -> usize {
    handle.as_ptr() as usize
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum HeldRelease {
    #[default]
    None,
    Deferred(Option<ardia_telemetry::Consent>),
}

#[derive(Default)]
struct Held {
    deferred: HeldRelease,
    wake: Option<(WindowId, futures::channel::oneshot::Sender<()>)>,
}

static HELD_ELSEWHERE: std::sync::Mutex<Option<HashMap<usize, Held>>> = std::sync::Mutex::new(None);

fn with_held<R>(run: impl FnOnce(&mut HashMap<usize, Held>) -> R) -> R {
    let mut held = HELD_ELSEWHERE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    run(held.get_or_insert_with(HashMap::new))
}

pub fn set_held_elsewhere(handle: NativeViewHandle, held: bool) -> HeldRelease {
    let pointer = key_of(handle);
    with_held(|views| {
        if held {
            views.entry(pointer).or_default();
            HeldRelease::None
        } else {
            let Some(released) = views.remove(&pointer) else {
                return HeldRelease::None;
            };
            if let Some((_, wake)) = released.wake {
                let _ = wake.send(());
            }
            released.deferred
        }
    })
}

fn defers_attach(pointer: usize, window: &Window, cx: &App) -> bool {
    enum AttachWait {
        NotHeld,
        Watching,
        Wake(futures::channel::oneshot::Receiver<()>),
    }
    let me = window.window_handle().window_id();
    let waiting = with_held(|views| {
        let Some(held) = views.get_mut(&pointer) else {
            return AttachWait::NotHeld;
        };
        if matches!(held.deferred, HeldRelease::None) {
            held.deferred = HeldRelease::Deferred(ardia_telemetry::counts::consent_in_scope());
        }
        let watched = held
            .wake
            .as_ref()
            .is_some_and(|(owner, wake)| *owner == me && !wake.is_canceled());
        if watched {
            return AttachWait::Watching;
        }
        let (wake, woken) = futures::channel::oneshot::channel();
        held.wake = Some((me, wake));
        AttachWait::Wake(woken)
    });
    match waiting {
        AttachWait::NotHeld => return false,
        AttachWait::Watching => {}
        AttachWait::Wake(woken) => {
            window
                .spawn(cx, async move |cx| {
                    if woken.await.is_ok() {
                        let _ = cx.update(|window, _| window.refresh());
                    }
                })
                .detach();
        }
    }
    true
}

fn view_holds_focus(pointer: usize, window: &Window, cx: &App) -> bool {
    cx.try_global::<NativeOwners>()
        .and_then(|owners| owners.views.get(&pointer))
        .is_some_and(|owned| owned.view.focus_handle(cx).is_focused(window))
}

fn release(pointer: usize, owner: WindowId, cx: &mut App) -> bool {
    if let Some(owners) = cx.try_global::<NativeOwners>()
        && owners
            .views
            .get(&pointer)
            .is_some_and(|owned| owned.window == owner)
    {
        let gone = cx.global_mut::<NativeOwners>().views.remove(&pointer);
        drop(gone);
        return true;
    }
    false
}

fn let_go_of_a_reused_address(pointer: usize, cx: &mut App) {
    let latest = RETIRED_LATEST.load(std::sync::atomic::Ordering::Acquire);
    let checked = cx
        .try_global::<NativeOwners>()
        .and_then(|owners| owners.views.get(&pointer))
        .is_none_or(|owned| owned.retired_seen == latest);
    if checked {
        return;
    }
    let views = &mut cx.global_mut::<NativeOwners>().views;
    let gone = views.get_mut(&pointer).is_some_and(|owned| {
        let (latest, retired) = retired_since(owned.retired_seen);
        owned.retired_seen = latest;
        retired.iter().any(|(_, gone)| *gone == pointer)
    });
    if gone {
        let gone = views.remove(&pointer);
        drop(gone);
    }
}

impl NativeViews {
    pub fn attach(
        &mut self,
        tab: &TabId,
        devtools: bool,
        handle: Option<NativeViewHandle>,
        background: Hsla,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<NativeView> {
        let me = window.window_handle().window_id();
        let slot = (tab.clone(), devtools);
        let Some(handle) = handle.filter(|handle| !handle.is_null()) else {
            if let Some(pointer) = self.slots.remove(&slot) {
                release(pointer, me, cx);
            }
            return None;
        };
        let pointer = key_of(handle);
        if let Some(previous) = self.slots.get(&slot).copied()
            && previous != pointer
        {
            self.slots.remove(&slot);
            release(previous, me, cx);
        }
        let_go_of_a_reused_address(pointer, cx);
        let existing = cx
            .try_global::<NativeOwners>()
            .and_then(|owners| owners.views.get(&pointer))
            .map(|owned| (owned.window, owned.view.clone()));
        if !devtools {
            ardia_telemetry::journeys::view_shown(tab.as_str(), ardia_telemetry::ids::now_ms());
        }
        match existing {
            Some((owner, view)) if owner == me => {
                view.set_background(background, cx);
                self.slots.insert(slot, pointer);
                return Some(view);
            }
            _ if defers_attach(pointer, window, cx) => return None,
            Some(_) => {
                let moved = cx.global_mut::<NativeOwners>().views.remove(&pointer);
                drop(moved);
            }
            None => {}
        }
        let raw = NonNull::new(handle.as_ptr().cast::<c_void>())?;
        let attached =
            NativeView::try_adopt_staged(raw, window, cx).and_then(|adopted| match adopted {
                Some(view) => Ok(view),
                None => unsafe { NativeView::new(raw, window, cx) },
            });
        let view = match attached {
            Ok(view) => view,
            Err(error) => {
                if self.refused.insert(pointer) {
                    log::debug!("tab {tab} has no native view here: {error}");
                    ardia_telemetry::counts::count("page_views_refused_by_window");
                }
                return None;
            }
        };
        self.refused.remove(&pointer);
        view.reserve_action::<RunReservedCommand>();
        view.set_background(background, cx);
        cx.default_global::<NativeOwners>().views.insert(
            pointer,
            Owned {
                window: me,
                view: view.clone(),
                retired_seen: RETIRED_LATEST.load(std::sync::atomic::Ordering::Acquire),
                corners: None,
                hole: Corners::default(),
            },
        );
        self.slots.insert(slot, pointer);
        Some(view)
    }

    pub fn round(
        &mut self,
        tab: &TabId,
        devtools: bool,
        corners: Corners<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(pointer) = self.slots.get(&(tab.clone(), devtools)).copied() else {
            return;
        };
        let me = window.window_handle().window_id();
        let Some(owners) = cx.try_global::<NativeOwners>() else {
            return;
        };
        let needs = owners
            .views
            .get(&pointer)
            .is_some_and(|owned| owned.window == me && owned.corners != Some(corners));
        if needs {
            let owners = cx.global_mut::<NativeOwners>();
            if let Some(owned) = owners.views.get_mut(&pointer) {
                window.set_native_view_corner_radius(&owned.view, corners);
                owned.corners = Some(corners);
            }
        }
    }

    pub fn hole(
        &mut self,
        tab: &TabId,
        corners: Corners<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(pointer) = self.slots.get(&(tab.clone(), false)).copied() else {
            return;
        };
        let me = window.window_handle().window_id();
        let Some(owners) = cx.try_global::<NativeOwners>() else {
            return;
        };
        let needs = owners
            .views
            .get(&pointer)
            .is_some_and(|owned| owned.window == me && owned.hole != corners);
        if needs {
            let owners = cx.global_mut::<NativeOwners>();
            if let Some(owned) = owners.views.get_mut(&pointer) {
                window.set_native_view_hole_radius(&owned.view, corners);
                owned.hole = corners;
            }
        }
    }

    pub fn hole_of(&self, tab: &TabId, cx: &App) -> Option<Corners<Pixels>> {
        let pointer = self.slots.get(&(tab.clone(), false))?;
        cx.try_global::<NativeOwners>()?
            .views
            .get(pointer)
            .map(|owned| owned.hole)
    }

    pub fn focus_handle(&self, tab: &TabId, cx: &App) -> Option<FocusHandle> {
        let pointer = self.slots.get(&(tab.clone(), false))?;
        cx.try_global::<NativeOwners>()?
            .views
            .get(pointer)
            .map(|owned| owned.view.focus_handle(cx))
    }

    pub fn shows_page(&self, tab: &TabId, page: Option<NativeViewHandle>) -> bool {
        page.filter(|page| !page.is_null())
            .is_some_and(|page| self.slots.get(&(tab.clone(), false)) == Some(&key_of(page)))
    }

    pub fn page_holds_focus(&self, window: &Window, cx: &App) -> bool {
        self.slots
            .iter()
            .any(|((_, devtools), &pointer)| !devtools && view_holds_focus(pointer, window, cx))
    }

    pub fn focused_slot(&self, window: &Window, cx: &App) -> Option<(TabId, bool)> {
        self.slots
            .iter()
            .find(|&(_, &pointer)| view_holds_focus(pointer, window, cx))
            .map(|((tab, devtools), _)| (tab.clone(), *devtools))
    }

    pub fn holds_focus(&self, window: &Window, cx: &App) -> bool {
        self.slots
            .values()
            .any(|&pointer| view_holds_focus(pointer, window, cx))
    }

    pub fn focus(&self, tab: &TabId, window: &mut Window, cx: &mut App) -> bool {
        match self.focus_handle(tab, cx) {
            Some(handle) => {
                window.focus(&handle, cx);
                true
            }
            None => false,
        }
    }

    pub fn retain(
        &mut self,
        owner: WindowId,
        keep: impl Fn(&TabId) -> bool,
        cx: &mut App,
    ) -> Vec<usize> {
        let gone: Vec<usize> = self
            .slots
            .iter()
            .filter(|((tab, _), _)| !keep(tab))
            .map(|(_, pointer)| *pointer)
            .collect();
        self.slots.retain(|(tab, _), _| keep(tab));
        for pointer in &gone {
            release(*pointer, owner, cx);
        }
        gone
    }

    pub fn retain_handing_focus_to(
        &mut self,
        owner: WindowId,
        keep: impl Fn(&TabId) -> bool,
        fallback: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let released_held_focus = self
            .slots
            .iter()
            .filter(|((tab, _), _)| !keep(tab))
            .any(|(_, &pointer)| view_holds_focus(pointer, window, cx));
        if released_held_focus {
            window.focus(fallback, cx);
        }
        self.retain(owner, keep, cx);
        released_held_focus
    }

    pub fn release_retired(&mut self, owner: WindowId, cx: &mut App) {
        let (latest, retired) = retired_since(self.retired_seen);
        self.retired_seen = latest;
        if retired.is_empty() {
            return;
        }
        let attached_here_since = |pointer: usize| {
            cx.try_global::<NativeOwners>()
                .and_then(|owners| owners.views.get(&pointer))
                .filter(|owned| owned.window == owner)
                .map_or(0, |owned| owned.retired_seen)
        };
        let gone: std::collections::HashSet<usize> = retired
            .into_iter()
            .filter(|(at, pointer)| *at > attached_here_since(*pointer))
            .map(|(_, pointer)| pointer)
            .collect();
        self.refused.retain(|pointer| !gone.contains(pointer));
        let gone: Vec<usize> = self
            .slots
            .extract_if(|_, pointer| gone.contains(pointer))
            .map(|(_, pointer)| pointer)
            .collect();
        let released = gone
            .iter()
            .filter(|pointer| release(**pointer, owner, cx))
            .count();
        if released > 0 {
            ardia_telemetry::counts::add(
                "native_views_released_after_page_closed",
                released as u64,
            );
        }
    }

    pub fn release_all(&mut self, owner: WindowId, cx: &mut App) {
        for (_, pointer) in self.slots.drain() {
            release(pointer, owner, cx);
        }
    }

    pub fn attached(&self) -> impl Iterator<Item = &TabId> {
        self.slots
            .iter()
            .filter(|((_, devtools), _)| !devtools)
            .map(|((tab, _), _)| tab)
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn corners(&self, tab: &TabId, cx: &App) -> Option<Corners<Pixels>> {
        let pointer = self.slots.get(&(tab.clone(), false))?;
        cx.try_global::<NativeOwners>()?
            .views
            .get(pointer)
            .and_then(|owned| owned.corners)
    }

    pub fn view_of(&self, tab: &TabId, owner: WindowId, cx: &App) -> Option<NativeView> {
        let pointer = self.slots.get(&(tab.clone(), false))?;
        cx.try_global::<NativeOwners>()?
            .views
            .get(pointer)
            .filter(|owned| owned.window == owner)
            .map(|owned| owned.view.clone())
    }

    pub fn owner_of(handle: NativeViewHandle, cx: &App) -> Option<WindowId> {
        cx.try_global::<NativeOwners>()?
            .views
            .get(&key_of(handle))
            .map(|owned| owned.window)
    }
}
