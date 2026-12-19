use std::collections::{HashSet, VecDeque};

use ardia_fs::{beneath::Folder, opened_file};
use objc2::Message as _;
use objc2_foundation::{NSHTTPURLResponse, NSURLResponse};
use std::path::PathBuf;
use std::sync::{Mutex as SafetyMutex, OnceLock as SafetyOnce};

use crate::page_events::PageEvent;
use crate::page_text::{self as text, Interstitial};
use crate::{certs, downloads};

type Answered = Box<dyn FnOnce(isize, Option<String>)>;
type Cancelled = Box<dyn FnOnce()>;

struct DialogRequest {
    title: String,
    message: String,
    buttons: Vec<&'static str>,
    field: Option<String>,
    offers_suppression: bool,
    answered: Answered,
    cancelled: Cancelled,
}

struct ShownDialog {
    answered: Answered,
    cancelled: Cancelled,
    offers_suppression: bool,
    views: DialogViews,
}

struct DialogViews {
    alert: Retained<AnyObject>,
    shade: Retained<DialogShade>,
    field: Option<Retained<AnyObject>>,
}

pub const DIALOG_FIRST_BUTTON: isize = 1000;
const DIALOG_SUPPRESSION_TAG: isize = 999;
pub const DIALOG_FIELD_TAG: isize = 998;
const DIALOG_CARD_MARGIN: f64 = 12.0;

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaWebKitDialogShade"]
    struct DialogShade;

    unsafe impl NSObjectProtocol for DialogShade {}

    impl DialogShade {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> Bool {
            Bool::YES
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> Bool {
            Bool::YES
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {}

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, _event: &NSEvent) {}

        #[unsafe(method(otherMouseDown:))]
        fn other_mouse_down(&self, _event: &NSEvent) {}

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, _event: &NSEvent) {}

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            self.answer_key(event);
        }

        #[unsafe(method(keyUp:))]
        fn key_up(&self, _event: &NSEvent) {}

        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, _event: &NSEvent) {}

        #[unsafe(method(ardiaTakeFocus))]
        fn take_focus_now(&self) {
            self.take_focus();
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            self.press_cancel();
        }

        #[unsafe(method(resizeSubviewsWithOldSize:))]
        fn resize_subviews(&self, _old: NSSize) {
            self.place_card();
        }

        #[unsafe(method(viewDidHide))]
        fn view_did_hide(&self) {
            crate::telemetry::note_webkit_count("dialogHeldWhileHidden");
        }
    }
);

impl DialogShade {
    fn button(&self, tag: isize) -> Option<Retained<AnyObject>> {
        unsafe { msg_send![self, viewWithTag: tag] }
    }

    fn press(&self, tag: isize) {
        if let Some(button) = self.button(tag) {
            unsafe {
                let _: () = msg_send![&*button, performClick: None::<&AnyObject>];
            }
        }
    }

    fn press_cancel(&self) {
        let cancel = self
            .button(DIALOG_FIRST_BUTTON + 1)
            .or_else(|| self.button(DIALOG_FIRST_BUTTON));
        if let Some(button) = cancel {
            unsafe {
                let _: () = msg_send![&*button, performClick: None::<&AnyObject>];
            }
        }
    }

    fn answer_key(&self, event: &NSEvent) {
        match event.keyCode() {
            36 | 76 => self.press(DIALOG_FIRST_BUTTON),
            53 => self.press_cancel(),
            48 => self.cycle_focus(!event.modifierFlags().contains(NSEventModifierFlags::Shift)),
            _ => {}
        }
    }

    fn cycle_focus(&self, forward: bool) {
        let field = self.button(DIALOG_FIELD_TAG);
        let buttons = (0..)
            .map(|index| self.button(DIALOG_FIRST_BUTTON + index))
            .take_while(Option::is_some)
            .flatten();
        let check = self.button(DIALOG_SUPPRESSION_TAG);
        let stops: Vec<Retained<AnyObject>> = field
            .into_iter()
            .chain(buttons)
            .chain(check)
            .filter(|view| unsafe { msg_send![&**view, canBecomeKeyView] })
            .collect();
        if stops.is_empty() {
            return;
        }
        let responder = self.first_responder();
        let at = responder.as_ref().and_then(|responder| {
            stops.iter().position(|stop| unsafe {
                let view: bool = msg_send![&**responder, isKindOfClass: objc2::class!(NSView)];
                view && msg_send![&**responder, isDescendantOf: &**stop]
            })
        });
        let next = match (at, forward) {
            (Some(at), true) => (at + 1) % stops.len(),
            (Some(at), false) => (at + stops.len() - 1) % stops.len(),
            (None, true) => 0,
            (None, false) => stops.len() - 1,
        };
        if at != Some(next) {
            self.make_first_responder(&stops[next]);
        }
    }

    fn first_responder(&self) -> Option<Retained<AnyObject>> {
        unsafe {
            let window: Option<Retained<AnyObject>> = msg_send![self, window];
            window.and_then(|window| msg_send![&*window, firstResponder])
        }
    }

    fn has_focus(&self) -> bool {
        self.first_responder().is_some_and(|responder| unsafe {
            let view: bool = msg_send![&*responder, isKindOfClass: objc2::class!(NSView)];
            view && msg_send![&*responder, isDescendantOf: self]
        })
    }

    fn take_focus(&self) {
        if self.has_focus() {
            return;
        }
        match self.button(DIALOG_FIELD_TAG) {
            Some(field) => self.make_first_responder(&field),
            None => self.make_first_responder(self),
        }
    }

    fn take_focus_later(&self) {
        unsafe {
            let _: () = msg_send![
                self,
                performSelector: sel!(ardiaTakeFocus),
                withObject: None::<&AnyObject>,
                afterDelay: 0.0f64
            ];
        }
    }

    fn make_first_responder(&self, view: &AnyObject) {
        unsafe {
            let hidden: bool = msg_send![self, isHiddenOrHasHiddenAncestor];
            let window: Option<Retained<AnyObject>> = msg_send![self, window];
            if let (Some(window), false) = (window, hidden) {
                let _: bool = msg_send![&*window, makeFirstResponder: view];
            }
        }
    }

    fn holds(&self, control: &AnyObject) -> bool {
        unsafe { msg_send![control, isDescendantOf: self] }
    }

    fn card(&self) -> Option<Retained<AnyObject>> {
        unsafe {
            let subviews: Retained<AnyObject> = msg_send![self, subviews];
            let count: usize = msg_send![&*subviews, count];
            if count == 0 {
                return None;
            }
            Some(msg_send![&*subviews, objectAtIndex: 0usize])
        }
    }

    fn dialog_element(&self) -> Option<Retained<AnyObject>> {
        let holder = self.card()?;
        unsafe {
            let subviews: Retained<AnyObject> = msg_send![&*holder, subviews];
            let count: usize = msg_send![&*subviews, count];
            if count == 0 {
                return None;
            }
            Some(msg_send![&*subviews, objectAtIndex: 0usize])
        }
    }

    fn place_card(&self) {
        let Some(card) = self.card() else {
            return;
        };
        unsafe {
            let natural: NSRect = msg_send![&*card, bounds];
            let area: NSRect = msg_send![self, bounds];
            let natural = natural.size;
            if natural.width <= 0.0 || natural.height <= 0.0 {
                return;
            }
            let room_x = (area.size.width - 2.0 * DIALOG_CARD_MARGIN).max(1.0);
            let room_y = (area.size.height - 2.0 * DIALOG_CARD_MARGIN).max(1.0);
            let scale = (room_x / natural.width)
                .min(room_y / natural.height)
                .min(1.0);
            let size = NSSize::new(natural.width * scale, natural.height * scale);
            let origin = NSPoint::new(
                ((area.size.width - size.width) / 2.0).max(0.0),
                DIALOG_CARD_MARGIN
                    .min(area.size.height - size.height)
                    .max(0.0),
            );
            let target = NSRect::new(origin, size);
            let current: NSRect = msg_send![&*card, frame];
            if current != target {
                let _: () = msg_send![&*card, setFrame: target];
            }
            let current_bounds: NSRect = msg_send![&*card, bounds];
            if current_bounds.size != natural {
                let _: () = msg_send![&*card, setBoundsSize: natural];
            }
        }
    }
}

struct FilePanelSlot {
    id: u64,
    answer: crate::answer::SharedAnswer<Option<Vec<String>>>,
    panel: Option<Retained<AnyObject>>,
}

struct HeldBlocked {
    id: String,
    url: String,
    background: bool,
    item: usize,
}

#[derive(Default)]
struct Safety {
    private: bool,
    waiting: VecDeque<DialogRequest>,
    shown: Option<ShownDialog>,
    retired_dialog: Option<DialogViews>,
    closing: bool,
    retired: bool,
    file_panel: Option<FilePanelSlot>,
    script_dialogs: usize,
    suppressed: bool,
    retry_queued: bool,
    showing_error: bool,
    error_url: Option<String>,
    error_title: String,
    token: String,
    interstitial: Option<Interstitial>,
    trust_check: u64,
    popups: Vec<HeldBlocked>,
    last_popup: u64,
    pending_hsts: Option<(String, String)>,
    history_generation: u64,
    strict_url: Option<String>,
    strict_loading: bool,
}

type ExternalGrant = (String, String, String);

struct PendingExternal {
    url: String,
    rememberable: Option<ExternalGrant>,
    from: Option<TabId>,
    delegate: usize,
}

thread_local! {
    static SAFETY: RefCell<HashMap<usize, Safety>> = RefCell::new(HashMap::new());
    static PENDING_EXTERNAL: RefCell<HashMap<String, PendingExternal>> = RefCell::new(HashMap::new());
    static EXTERNAL_GRANTS: RefCell<HashSet<ExternalGrant>> = RefCell::new(HashSet::new());
    static NEXT_EXTERNAL: Cell<u64> = const { Cell::new(0) };
    static NEXT_TRUST: Cell<u64> = const { Cell::new(0) };
    static FILE_PANEL_SEQ: Cell<u64> = const { Cell::new(0) };
    static HISTORY_DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static SCHEDULED_HISTORY_SAVES: RefCell<HashMap<usize, TabId>> = RefCell::new(HashMap::new());
    static CHALLENGES: RefCell<HashMap<u64, crate::counted::Counted<ChallengeAnswer>>> = RefCell::new(HashMap::new());
    static NEXT_CHALLENGE: Cell<u64> = const { Cell::new(0) };
}

type MainJob = Box<dyn FnOnce() + Send>;

type QueuedJob = crate::counted::Counted<MainJob>;

fn main_jobs() -> &'static SafetyMutex<Vec<QueuedJob>> {
    static JOBS: SafetyOnce<SafetyMutex<Vec<QueuedJob>>> = SafetyOnce::new();
    JOBS.get_or_init(|| SafetyMutex::new(Vec::new()))
}

pub const MAIN_JOBS_DROPPED: &str = "webkit_main_jobs_dropped_after_close";

struct PumpSlot<P> {
    pump: Option<P>,
    closed: bool,
}

impl<P> PumpSlot<P> {
    const fn new() -> Self {
        Self {
            pump: None,
            closed: false,
        }
    }

    fn open_with(&mut self, make: impl FnOnce() -> P) -> bool {
        if self.closed {
            return false;
        }
        if self.pump.is_none() {
            self.pump = Some(make());
        }
        true
    }

    fn current(&self) -> Option<&P> {
        self.pump.as_ref()
    }

    fn close(&mut self) -> Option<P> {
        self.closed = true;
        self.pump.take()
    }
}

struct SentPump(Retained<MainPump>);

unsafe impl Send for SentPump {}

fn pump_slot() -> &'static SafetyMutex<PumpSlot<SentPump>> {
    static SLOT: SafetyMutex<PumpSlot<SentPump>> = SafetyMutex::new(PumpSlot::new());
    &SLOT
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiWebKitMainPump"]
    struct MainPump;

    unsafe impl NSObjectProtocol for MainPump {}

    impl MainPump {
        #[unsafe(method(ardiaRunJobs))]
        fn run_jobs(&self) {
            let jobs: Vec<QueuedJob> = main_jobs()
                .lock()
                .map(|mut jobs| std::mem::take(&mut *jobs))
                .unwrap_or_default();
            for job in jobs {
                let _counting = job.enter();
                job.into_inner()();
            }
        }
    }
);

fn ensure_pump() -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let Ok(mut slot) = pump_slot().lock() else {
        return false;
    };
    slot.open_with(|| {
        let this = MainPump::alloc(mtm).set_ivars(());
        SentPump(unsafe { msg_send![super(this), init] })
    })
}

fn pump_closed() -> bool {
    pump_slot().lock().is_ok_and(|slot| slot.closed)
}

pub fn close_main_pump() {
    if !pump_closed() {
        history_queue().begin_capture();
    }
    let closed = pump_slot().lock().ok().and_then(|mut slot| slot.close());
    let waiting: Vec<QueuedJob> = main_jobs()
        .lock()
        .map(|mut jobs| std::mem::take(&mut *jobs))
        .unwrap_or_default();
    for job in waiting {
        let _counting = job.enter();
        count_dropped_job();
        drop(job.into_inner());
    }
    answer_parked_challenges();
    crate::downloads::answer_waiting_destinations();
    drain_on_exit();
    drop(closed);
}

fn count_dropped_job() {
    ardia_telemetry::counts::count(MAIN_JOBS_DROPPED);
}

fn on_main(job: MainJob) {
    let Ok(slot) = pump_slot().lock() else {
        count_dropped_job();
        return;
    };
    let Some(pump) = slot.current() else {
        drop(slot);
        count_dropped_job();
        return;
    };
    if let Ok(mut jobs) = main_jobs().lock() {
        jobs.push(crate::counted::Counted::new(job));
    }
    unsafe {
        let _: () = msg_send![
            &*pump.0,
            performSelectorOnMainThread: sel!(ardiaRunJobs),
            withObject: None::<&AnyObject>,
            waitUntilDone: false
        ];
    }
}

type ChallengeAnswer = crate::answer::Answer<Option<HeldTrust>>;

struct HeldTrust(*const OpaqueSecTrust);

unsafe impl Send for HeldTrust {}

impl HeldTrust {
    unsafe fn retain(trust: *const OpaqueSecTrust) -> Self {
        Self(unsafe { security::CFRetain(trust.cast()) }.cast())
    }

    #[cfg(test)]
    unsafe fn adopt(retained: *const c_void) -> Self {
        Self(retained.cast())
    }

    fn trust(&self) -> *const OpaqueSecTrust {
        self.0
    }

    fn address(&self) -> usize {
        self.0 as usize
    }
}

impl Drop for HeldTrust {
    fn drop(&mut self) {
        unsafe { security::CFRelease(self.0.cast()) };
    }
}

fn park_challenge(answer: ChallengeAnswer) -> u64 {
    let id = NEXT_CHALLENGE.with(|next| {
        let id = next.get() + 1;
        next.set(id);
        id
    });
    CHALLENGES.with(|parked| {
        parked
            .borrow_mut()
            .insert(id, crate::counted::Counted::new(answer))
    });
    id
}

fn take_challenge(id: u64) -> Option<ChallengeAnswer> {
    CHALLENGES
        .with(|parked| parked.borrow_mut().remove(&id))
        .map(crate::counted::Counted::into_inner)
}

fn answer_parked_challenges() {
    let parked = CHALLENGES
        .try_with(|parked| std::mem::take(&mut *parked.borrow_mut()))
        .unwrap_or_default();
    for (_, answer) in parked {
        let _counting = answer.enter();
        drop(answer.into_inner());
    }
}

fn check_challenge_off_main(
    answer: ChallengeAnswer,
    trust: HeldTrust,
    evaluate: impl FnOnce(&HeldTrust) -> Vec<String> + Send + 'static,
    allows: impl FnOnce(&[String]) -> bool + Send + 'static,
    spawn: impl FnOnce(MainJob) -> std::io::Result<()>,
    post: impl FnOnce(MainJob) + Send + 'static,
) {
    let id = park_challenge(answer);
    let work: MainJob = Box::new(move || {
        let errors = evaluate(&trust);
        post(Box::new(move || {
            let Some(answer) = take_challenge(id) else {
                return;
            };
            if allows(&errors) {
                answer.give(Some(trust));
            } else {
                answer.give(None);
            }
        }));
    });
    if spawn(work).is_err()
        && let Some(answer) = take_challenge(id)
    {
        answer.give(None);
    }
}

fn key(delegate: &PageDelegate) -> usize {
    delegate as *const PageDelegate as usize
}

fn with_safety<R>(delegate: &PageDelegate, run: impl FnOnce(&mut Safety) -> R) -> R {
    SAFETY.with(|map| run(map.borrow_mut().entry(key(delegate)).or_default()))
}

fn known_safety<R>(delegate: &PageDelegate, read: impl FnOnce(&Safety) -> R) -> Option<R> {
    SAFETY.with(|map| map.borrow().get(&key(delegate)).map(read))
}

fn forget_safety(delegate: &PageDelegate) {
    cancel_dialogs(delegate);
    SAFETY.with(|map| map.borrow_mut().remove(&key(delegate)));
}

fn set_private(delegate: &PageDelegate, private: bool) {
    ensure_pump();
    with_safety(delegate, |s| s.private = private);
}

fn store_key(delegate: &PageDelegate) -> (String, bool) {
    let profile = delegate.ivars().profile.borrow().clone();
    let private = with_safety(delegate, |s| s.private);
    if private {
        (format!("private@{}", private_base(&profile)), true)
    } else {
        (profile, false)
    }
}

fn foremost_window(delegate: &PageDelegate) -> Option<Retained<AnyObject>> {
    let web = delegate.web()?;
    if delegate.ivars().tab.borrow().is_none() {
        return None;
    }
    let hidden: bool = unsafe { msg_send![&*web, isHiddenOrHasHiddenAncestor] };
    if hidden {
        return None;
    }
    unsafe { msg_send![&*web, window] }
}

fn ns(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

fn frame_host(frame: &WKFrameInfo) -> String {
    unsafe { frame.securityOrigin().host() }.to_string()
}

fn present_script(delegate: &PageDelegate, request: DialogRequest) {
    let blocked = with_safety(delegate, |s| s.suppressed || s.closing || s.retired) || background();
    if blocked {
        (request.cancelled)();
        return;
    }
    let offers_suppression = with_safety(delegate, |s| {
        s.script_dialogs += 1;
        s.script_dialogs > 1
    });
    present_dialog(delegate, request, offers_suppression);
}

fn present_dialog(delegate: &PageDelegate, request: DialogRequest, offers_suppression: bool) {
    let full = with_safety(delegate, |s| s.waiting.len() >= text::MAX_WAITING_DIALOGS);
    if full {
        (request.cancelled)();
        return;
    }
    with_safety(delegate, |s| {
        s.waiting.push_back(DialogRequest {
            offers_suppression,
            ..request
        })
    });
    show_next_dialog(delegate);
}

fn retry_dialogs_later(delegate: &PageDelegate) {
    let queued = with_safety(delegate, |s| std::mem::replace(&mut s.retry_queued, true));
    if queued {
        return;
    }
    unsafe {
        let _: () = msg_send![
            delegate,
            performSelector: sel!(ardiaShowNextDialog),
            withObject: None::<&AnyObject>,
            afterDelay: 0.5f64
        ];
    }
}

fn show_next_dialog(delegate: &PageDelegate) {
    with_safety(delegate, |s| s.retry_queued = false);
    let busy = with_safety(delegate, |s| s.shown.is_some() || s.waiting.is_empty());
    if busy {
        return;
    }
    let (Some(_), Some(web)) = (foremost_window(delegate), delegate.web()) else {
        retry_dialogs_later(delegate);
        return;
    };
    let Some(request) = with_safety(delegate, |s| s.waiting.pop_front()) else {
        return;
    };
    let Some(views) = (unsafe { build_dialog(delegate, &web, &request) }) else {
        (request.cancelled)();
        retry_dialogs_later(delegate);
        return;
    };
    reveal_initial_page(&web);
    with_safety(delegate, |s| {
        s.shown = Some(ShownDialog {
            answered: request.answered,
            cancelled: request.cancelled,
            offers_suppression: request.offers_suppression,
            views,
        })
    });
    focus_dialog(delegate);
}

fn show_next_dialog_later(delegate: &PageDelegate) {
    let retired = with_safety(delegate, |s| s.retired_dialog.take());
    drop(retired);
    show_next_dialog(delegate);
}

unsafe fn build_dialog(
    delegate: &PageDelegate,
    web: &WKWebView,
    request: &DialogRequest,
) -> Option<DialogViews> {
    unsafe {
        let alert: Retained<AnyObject> = msg_send![objc2::class!(NSAlert), new];
        let _: () = msg_send![&*alert, setMessageText: &*ns(&request.title)];
        let _: () = msg_send![&*alert, setInformativeText: &*ns(&request.message)];
        for title in &request.buttons {
            let _: Retained<AnyObject> = msg_send![&*alert, addButtonWithTitle: &*ns(title)];
        }
        let field: Option<Retained<AnyObject>> = request.field.as_ref().map(|value| {
            let field: Retained<AnyObject> =
                msg_send![objc2::class!(NSTextField), textFieldWithString: &*ns(value)];
            let _: () = msg_send![
                &*field,
                setFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(340.0, 24.0))
            ];
            let _: () = msg_send![&*field, setUsesSingleLineMode: true];
            let _: () = msg_send![&*field, setTag: DIALOG_FIELD_TAG];
            let _: () = msg_send![&*field, setDelegate: delegate];
            let _: () = msg_send![&*alert, setAccessoryView: &*field];
            field
        });
        if request.offers_suppression {
            let _: () = msg_send![&*alert, setShowsSuppressionButton: true];
            let button: Option<Retained<AnyObject>> = msg_send![&*alert, suppressionButton];
            if let Some(button) = button {
                let _: () = msg_send![&*button, setTitle: &*ns(text::SUPPRESS_DIALOGS)];
                let _: () = msg_send![&*button, setTag: DIALOG_SUPPRESSION_TAG];
            }
        }
        let _: () = msg_send![&*alert, layout];
        let buttons: Retained<AnyObject> = msg_send![&*alert, buttons];
        let count: usize = msg_send![&*buttons, count];
        for index in 0..count {
            let button: Retained<AnyObject> = msg_send![&*buttons, objectAtIndex: index];
            let _: () = msg_send![&*button, setTag: DIALOG_FIRST_BUTTON + index as isize];
            let _: () = msg_send![&*button, setTarget: delegate];
            let _: () = msg_send![&*button, setAction: sel!(ardiaAnswerDialog:)];
            if index == 0 {
                let accent: Retained<AnyObject> =
                    msg_send![objc2::class!(NSColor), controlAccentColor];
                let _: () = msg_send![&*button, setBezelColor: &*accent];
            }
        }
        let alert_window: Retained<AnyObject> = msg_send![&*alert, window];
        let body: Option<Retained<AnyObject>> = msg_send![&*alert_window, contentView];
        let body = body?;
        let size = {
            let frame: NSRect = msg_send![&*body, frame];
            frame.size
        };
        let placeholder: Retained<AnyObject> = msg_send![objc2::class!(NSView), new];
        let _: () = msg_send![&*alert_window, setContentView: &*placeholder];

        let bounds: NSRect = msg_send![web, bounds];
        let shade: Retained<DialogShade> =
            msg_send![DialogShade::alloc(delegate.mtm()), initWithFrame: bounds];
        let _: () = msg_send![&*shade, setAutoresizingMask: 18usize];
        let holder: Retained<AnyObject> = msg_send![objc2::class!(NSView), new];
        let _: () = msg_send![
            &*holder,
            setFrame: NSRect::new(NSPoint::new(0.0, 0.0), size)
        ];
        let _: () = msg_send![&*holder, setWantsLayer: Bool::YES];
        let shadow: Retained<AnyObject> = msg_send![objc2::class!(NSShadow), new];
        let _: () = msg_send![&*shadow, setShadowBlurRadius: 18.0f64];
        let _: () = msg_send![&*shadow, setShadowOffset: NSSize::new(0.0, -4.0)];
        let black: Retained<AnyObject> = msg_send![objc2::class!(NSColor), blackColor];
        let tint: Retained<AnyObject> = msg_send![&*black, colorWithAlphaComponent: 0.3f64];
        let _: () = msg_send![&*shadow, setShadowColor: &*tint];
        let _: () = msg_send![&*holder, setShadow: &*shadow];

        let card: Retained<AnyObject> = msg_send![objc2::class!(NSVisualEffectView), new];
        let _: () = msg_send![
            &*card,
            setFrame: NSRect::new(NSPoint::new(0.0, 0.0), size)
        ];
        let _: () = msg_send![&*card, setMaterial: 6isize];
        let _: () = msg_send![&*card, setBlendingMode: 1isize];
        let _: () = msg_send![&*card, setState: 1isize];
        let _: () = msg_send![&*card, setWantsLayer: Bool::YES];
        let layer: Option<Retained<AnyObject>> = msg_send![&*card, layer];
        if let Some(layer) = layer {
            let _: () = msg_send![&*layer, setCornerRadius: 12.0f64];
            let _: () = msg_send![&*layer, setMasksToBounds: Bool::YES];
        }
        let _: () = msg_send![&*card, setAccessibilityElement: Bool::YES];
        let _: () = msg_send![&*card, setAccessibilityRole: &*ns("AXGroup")];
        let _: () = msg_send![&*card, setAccessibilitySubrole: &*ns("AXDialog")];
        let _: () = msg_send![&*card, setAccessibilityLabel: &*ns(&request.title)];

        let _: () = msg_send![&*body, setFrameOrigin: NSPoint::new(0.0, 0.0)];
        let _: () = msg_send![&*card, addSubview: &*body];
        let _: () = msg_send![&*holder, addSubview: &*card];
        let _: () = msg_send![&*shade, addSubview: &*holder];
        shade.place_card();
        let _: () = msg_send![web, addSubview: &*shade];
        Some(DialogViews {
            alert,
            shade,
            field,
        })
    }
}

fn visible_dialog_shade(web: &NSView) -> Option<Retained<DialogShade>> {
    let hidden: bool = unsafe { msg_send![web, isHiddenOrHasHiddenAncestor] };
    if hidden {
        return None;
    }
    let shade_class = DialogShade::class();
    let subviews: Retained<objc2_foundation::NSArray<NSView>> = unsafe { msg_send![web, subviews] };
    subviews
        .iter()
        .filter(|view| unsafe { msg_send![&**view, isKindOfClass: shade_class] })
        .last()
        .map(|view| unsafe { Retained::cast_unchecked::<DialogShade>(view) })
}

fn dialog_element_of(web: &NSView) -> Option<Retained<AnyObject>> {
    visible_dialog_shade(web)?.dialog_element()
}

fn dialog_takes_focus_from(web: &NSView) {
    if let Some(shade) = visible_dialog_shade(web) {
        shade.take_focus_later();
    }
}

fn dialog_takes_key(web: &NSView, event: &NSEvent) -> bool {
    let Some(shade) = visible_dialog_shade(web) else {
        return false;
    };
    shade.take_focus();
    let inner = shade.first_responder().filter(|responder| {
        shade.has_focus()
            && Retained::as_ptr(responder).cast::<u8>() != Retained::as_ptr(&shade).cast::<u8>()
    });
    match inner {
        Some(responder) => unsafe {
            let _: () = msg_send![&*responder, keyDown: event];
        },
        None => shade.answer_key(event),
    }
    true
}

fn dialog_holds_keys(web: &NSView) -> bool {
    let Some(shade) = visible_dialog_shade(web) else {
        return false;
    };
    shade.take_focus();
    true
}

fn dialog_accessibility_focus(web: &NSView) -> Option<Retained<AnyObject>> {
    let shade = visible_dialog_shade(web)?;
    let card = shade.dialog_element()?;
    let inner = shade.first_responder().filter(|responder| {
        shade.has_focus()
            && Retained::as_ptr(responder).cast::<u8>() != Retained::as_ptr(&shade).cast::<u8>()
    });
    let focused: Option<Retained<AnyObject>> = inner
        .and_then(|responder| unsafe { msg_send![&*responder, accessibilityFocusedUIElement] });
    Some(focused.unwrap_or(card))
}

fn dialog_accessibility_children(
    web: &NSView,
    base: Option<Retained<AnyObject>>,
) -> Option<Retained<AnyObject>> {
    let Some(card) = dialog_element_of(web) else {
        return base;
    };
    unsafe {
        let list: Retained<AnyObject> = msg_send![objc2::class!(NSMutableArray), new];
        let _: () = msg_send![&*list, addObject: &*card];
        Some(list)
    }
}

fn dialog_accessibility_hit(web: &NSView, point: NSPoint) -> Option<Retained<AnyObject>> {
    let card = dialog_element_of(web)?;
    unsafe {
        let frame: NSRect = msg_send![&*card, accessibilityFrame];
        let inside = point.x >= frame.origin.x
            && point.y >= frame.origin.y
            && point.x < frame.origin.x + frame.size.width
            && point.y < frame.origin.y + frame.size.height;
        if !inside {
            return Some(card);
        }
        msg_send![&*card, accessibilityHitTest: point]
    }
}

fn focus_dialog(delegate: &PageDelegate) -> bool {
    let Some(shade) = known_safety(delegate, |s| {
        s.shown.as_ref().map(|shown| shown.views.shade.clone())
    })
    .flatten() else {
        return false;
    };
    shade.take_focus();
    true
}

fn answer_dialog_from(delegate: &PageDelegate, control: &AnyObject, response: isize) {
    let current = known_safety(delegate, |s| {
        s.shown
            .as_ref()
            .is_some_and(|shown| shown.views.shade.holds(control))
    })
    .unwrap_or(false);
    if current {
        answer_dialog(delegate, response);
    }
}

fn answer_dialog(delegate: &PageDelegate, response: isize) {
    let Some(shown) = with_safety(delegate, |s| s.shown.take()) else {
        return;
    };
    if shown.offers_suppression {
        let button: Option<Retained<AnyObject>> =
            unsafe { msg_send![&*shown.views.alert, suppressionButton] };
        let on: isize = button
            .map(|b| unsafe { msg_send![&*b, state] })
            .unwrap_or(0);
        if on == 1 {
            let dropped = with_safety(delegate, |s| {
                s.suppressed = true;
                std::mem::take(&mut s.waiting)
            });
            for request in dropped {
                (request.cancelled)();
            }
        }
    }
    let value = shown.views.field.as_ref().map(|f| {
        let value: Retained<NSString> = unsafe { msg_send![&**f, stringValue] };
        value.to_string()
    });
    dismiss_shade(&shown.views.shade);
    with_safety(delegate, |s| s.retired_dialog = Some(shown.views));
    (shown.answered)(response, value);
    unsafe {
        let _: () = msg_send![
            delegate,
            performSelector: sel!(ardiaShowNextDialog),
            withObject: None::<&AnyObject>,
            afterDelay: 0.0f64
        ];
    }
}

fn dialog_field_command(delegate: &PageDelegate, control: &AnyObject, command: Sel) -> bool {
    let has_cancel = known_safety(delegate, |s| {
        s.shown
            .as_ref()
            .is_some_and(|shown| shown.views.shade.button(DIALOG_FIRST_BUTTON + 1).is_some())
    })
    .unwrap_or(false);
    if command == sel!(insertTab:) || command == sel!(insertBacktab:) {
        let shade = known_safety(delegate, |s| {
            s.shown
                .as_ref()
                .filter(|shown| shown.views.shade.holds(control))
                .map(|shown| shown.views.shade.clone())
        })
        .flatten();
        if let Some(shade) = shade {
            shade.cycle_focus(command == sel!(insertTab:));
        }
        true
    } else if command == sel!(insertNewline:) {
        answer_dialog_from(delegate, control, DIALOG_FIRST_BUTTON);
        true
    } else if command == sel!(cancelOperation:) {
        let response = if has_cancel {
            DIALOG_FIRST_BUTTON + 1
        } else {
            DIALOG_FIRST_BUTTON
        };
        answer_dialog_from(delegate, control, response);
        true
    } else {
        false
    }
}

fn dismiss_shade(shade: &DialogShade) {
    unsafe {
        let window: Option<Retained<AnyObject>> = msg_send![shade, window];
        let web: Option<Retained<AnyObject>> = msg_send![shade, superview];
        let _: () = msg_send![shade, removeFromSuperview];
        let (Some(window), Some(web)) = (window, web) else {
            return;
        };
        let responder: Option<Retained<AnyObject>> = msg_send![&*window, firstResponder];
        let orphaned = responder.is_none_or(|r| std::ptr::eq(&*r, &*window));
        let hidden: bool = msg_send![&*web, isHiddenOrHasHiddenAncestor];
        if orphaned && !hidden {
            let _: bool = msg_send![&*window, makeFirstResponder: &*web];
        }
    }
}

fn cancel_dialogs(delegate: &PageDelegate) {
    let was_closing = with_safety(delegate, |s| std::mem::replace(&mut s.closing, true));
    let (dropped, shown, file_panel) = with_safety(delegate, |s| {
        (
            std::mem::take(&mut s.waiting),
            s.shown.take(),
            s.file_panel.take(),
        )
    });
    if let Some(slot) = file_panel {
        slot.answer.give(None);
        if let Some(panel) = &slot.panel {
            crate::file_panel::mac::dismiss(panel);
        }
    }
    for request in dropped {
        (request.cancelled)();
    }
    if let Some(shown) = shown {
        dismiss_shade(&shown.views.shade);
        (shown.cancelled)();
    }
    if !was_closing {
        with_safety(delegate, |s| s.closing = false);
    }
}

fn retire_dialogs(delegate: &PageDelegate) {
    with_safety(delegate, |s| s.retired = true);
    cancel_dialogs(delegate);
}

fn page_changed(delegate: &PageDelegate) {
    cancel_dialogs(delegate);
    with_safety(delegate, |s| {
        s.script_dialogs = 0;
        s.suppressed = false;
    });
}

fn script_alert(
    delegate: &PageDelegate,
    message: &str,
    frame: &WKFrameInfo,
    handler: RcBlock<dyn Fn()>,
) {
    let title = text::sheet_title(&frame_host(frame));
    let message = text::elided_message(message);
    if foremost_window(delegate).is_none() {
        handler.call(());
        if with_safety(delegate, |s| s.suppressed || s.closing || s.retired) || background() {
            return;
        }
        present_script(
            delegate,
            DialogRequest {
                title,
                message,
                buttons: vec!["OK"],
                field: None,
                offers_suppression: false,
                answered: Box::new(|_, _| {}),
                cancelled: Box::new(|| {}),
            },
        );
        return;
    }
    let once = crate::answer::Answer::new((), move |()| handler.call(())).shared();
    let again = once.clone();
    present_script(
        delegate,
        DialogRequest {
            title,
            message,
            buttons: vec!["OK"],
            field: None,
            offers_suppression: false,
            answered: Box::new(move |_, _| once.give(())),
            cancelled: Box::new(move || again.give(())),
        },
    );
}

fn script_confirm(
    delegate: &PageDelegate,
    message: &str,
    frame: &WKFrameInfo,
    handler: RcBlock<dyn Fn(Bool)>,
) {
    if foremost_window(delegate).is_none() {
        handler.call((Bool::NO,));
        return;
    }
    let once = crate::answer::Answer::new(false, move |ok: bool| {
        handler.call((Bool::new(ok),));
    })
    .shared();
    let again = once.clone();
    present_script(
        delegate,
        DialogRequest {
            title: text::sheet_title(&frame_host(frame)),
            message: text::elided_message(message),
            buttons: vec!["OK", "Cancel"],
            field: None,
            offers_suppression: false,
            answered: Box::new(move |response, _| once.give(response == 1000)),
            cancelled: Box::new(move || again.give(false)),
        },
    );
}

fn script_prompt(
    delegate: &PageDelegate,
    message: &str,
    default: Option<&NSString>,
    frame: &WKFrameInfo,
    handler: RcBlock<dyn Fn(*mut NSString)>,
) {
    if foremost_window(delegate).is_none() {
        handler.call((std::ptr::null_mut(),));
        return;
    }
    let once = crate::answer::Answer::new(None, move |answer: Option<String>| {
        match answer.map(|answer| ns(&answer)) {
            Some(answer) => handler.call((Retained::as_ptr(&answer).cast_mut(),)),
            None => handler.call((std::ptr::null_mut(),)),
        }
    })
    .shared();
    let again = once.clone();
    let initial = text::elided_prompt_text(&default.map(|d| d.to_string()).unwrap_or_default());
    present_script(
        delegate,
        DialogRequest {
            title: text::sheet_title(&frame_host(frame)),
            message: text::elided_message(message),
            buttons: vec!["OK", "Cancel"],
            field: Some(initial),
            offers_suppression: false,
            answered: Box::new(move |response, value| {
                once.give((response == 1000).then(|| value.unwrap_or_default()));
            }),
            cancelled: Box::new(move || again.give(None)),
        },
    );
}

fn run_open_panel(
    delegate: &PageDelegate,
    parameters: &AnyObject,
    frame: &AnyObject,
    handler: RcBlock<dyn Fn(*mut AnyObject)>,
) {
    use crate::file_panel::{self, mac as panels};
    let answer = crate::answer::Answer::new(None, move |paths: Option<Vec<String>>| match paths {
        Some(paths) => {
            let urls = panels::file_urls(&paths);
            handler.call((Retained::as_ptr(&urls).cast::<AnyObject>().cast_mut(),));
        }
        None => handler.call((std::ptr::null_mut(),)),
    })
    .shared();
    let tab = delegate.ivars().tab.borrow().clone();
    let live = tab.as_ref().is_some_and(|tab| {
        with_page(tab, |page| std::ptr::eq(&*page.delegate, delegate)).unwrap_or(false)
    });
    let (Some(tab), Some(window), true) = (tab, foremost_window(delegate), live) else {
        return answer.give(None);
    };
    if with_safety(delegate, |s| s.file_panel.is_some()) {
        return answer.give(None);
    }
    let mut ask = panels::ask_of(parameters, frame);
    ask.documents = Some(delegate.ivars().committed_document.get());
    crate::telemetry::note_webkit_count("filePanel");
    match file_panel::armed(&tab, &ask) {
        ArmedPanel::Chose(paths) => return answer.give(file_panel::picks(paths, ask.multiple)),
        ArmedPanel::Cancel => return answer.give(None),
        ArmedPanel::NotArmed => {}
    }
    if background() {
        log::info!("[webkit] file panel (background mode, not shown)");
        return answer.give(None);
    }
    let id = FILE_PANEL_SEQ.with(|seq| {
        seq.set(seq.get() + 1);
        seq.get()
    });
    with_safety(delegate, |s| {
        s.file_panel = Some(FilePanelSlot {
            id,
            answer: answer.clone(),
            panel: None,
        })
    });
    let key = key(delegate);
    let release = move || {
        SAFETY.with(|map| {
            if let Some(s) = map.borrow_mut().get_mut(&key)
                && s.file_panel.as_ref().is_some_and(|slot| slot.id == id)
            {
                s.file_panel = None;
            }
        });
    };
    let picked = answer.clone();
    let shown = panels::show(
        &window,
        &ask,
        parameters,
        Box::new(move |paths| {
            release();
            picked.give(paths);
        }),
    );
    match shown {
        Some(panel) => with_safety(delegate, |s| {
            if let Some(slot) = s.file_panel.as_mut().filter(|slot| slot.id == id) {
                slot.panel = Some(panel);
            }
        }),
        None => {
            SAFETY.with(|map| {
                if let Some(s) = map.borrow_mut().get_mut(&key)
                    && s.file_panel.as_ref().is_some_and(|slot| slot.id == id)
                {
                    s.file_panel = None;
                }
            });
            answer.give(None);
        }
    }
}

fn origin_of_frame(frame: &WKFrameInfo) -> Option<String> {
    let origin = unsafe { frame.securityOrigin() };
    let host = unsafe { origin.host() }.to_string();
    if host.is_empty() {
        return None;
    }
    let scheme = unsafe { origin.protocol() }.to_string();
    let port = unsafe { origin.port() };
    let default = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        _ => 0,
    };
    Some(if port == 0 || port as i64 == default {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{host}:{port}")
    })
}

fn app_for(url: &NSURL) -> Option<(String, String)> {
    unsafe {
        let workspace: Retained<AnyObject> = msg_send![objc2::class!(NSWorkspace), sharedWorkspace];
        let app: Option<Retained<NSURL>> = msg_send![&*workspace, URLForApplicationToOpenURL: url];
        let path = app?.path()?.to_string();
        let manager: Retained<AnyObject> = msg_send![objc2::class!(NSFileManager), defaultManager];
        let display: Retained<NSString> = msg_send![&*manager, displayNameAtPath: &*ns(&path)];
        let name = display.to_string();
        let name = name.strip_suffix(".app").unwrap_or(&name).to_owned();
        Some((name, path))
    }
}

fn icon_data_url(app_path: &str) -> Option<String> {
    unsafe {
        let workspace: Retained<AnyObject> = msg_send![objc2::class!(NSWorkspace), sharedWorkspace];
        let icon: Retained<AnyObject> = msg_send![&*workspace, iconForFile: &*ns(app_path)];
        let _: () = msg_send![&*icon, setSize: NSSize::new(64.0, 64.0)];
        let tiff: Option<Retained<AnyObject>> = msg_send![&*icon, TIFFRepresentation];
        let rep: Option<Retained<AnyObject>> =
            msg_send![objc2::class!(NSBitmapImageRep), imageRepWithData: &*tiff?];
        let empty: Retained<AnyObject> = msg_send![objc2::class!(NSDictionary), dictionary];
        let png: Option<Retained<AnyObject>> =
            msg_send![&*rep?, representationUsingType: 4usize, properties: &*empty];
        let png = png?;
        let bytes: *const c_void = msg_send![&*png, bytes];
        let bytes = bytes.cast::<u8>();
        let length: usize = msg_send![&*png, length];
        if bytes.is_null() {
            return None;
        }
        use base64::Engine as _;
        let encoded = base64::engine::general_purpose::STANDARD
            .encode(std::slice::from_raw_parts(bytes, length));
        Some(format!("data:image/png;base64,{encoded}"))
    }
}

fn open_external(url: &str, from: Option<TabId>) {
    if background() {
        log::info!("[webkit] external URL (background mode, not opened)");
        if let Some(host) = crate::host::current() {
            host.external_opened(url, from);
        }
        return;
    }
    let Some(target) = NSURL::URLWithString(&ns(url)) else {
        return;
    };
    let opened: bool = unsafe {
        let workspace: Retained<AnyObject> = msg_send![objc2::class!(NSWorkspace), sharedWorkspace];
        msg_send![&*workspace, openURL: &*target]
    };
    if opened && let Some(host) = crate::host::current() {
        host.external_opened(url, from);
    }
}

fn external_request(delegate: &PageDelegate, url: &NSURL, text_url: &str, origin: Option<String>) {
    let scheme = url
        .scheme()
        .map(|s| s.to_string().to_lowercase())
        .unwrap_or_default();
    if scheme.is_empty() || text::BLOCKED_SCHEMES.contains(&scheme.as_str()) {
        log::info!("[webkit] refused a link to the {scheme}: scheme");
        return;
    }
    let app = app_for(url);
    let from = delegate.ivars().tab.borrow().clone();
    let (store, private) = store_key(delegate);
    let trusted = origin.as_deref().is_some_and(text::is_trustworthy);
    let rememberable = match (&app, &origin) {
        (Some((name, _)), Some(origin)) if trusted && !private => {
            Some((store, origin.clone(), scheme.clone(), name.clone()))
        }
        _ => None,
    };
    if let Some((store, origin, scheme, _)) = &rememberable
        && EXTERNAL_GRANTS.with(|g| {
            g.borrow()
                .contains(&(store.clone(), origin.clone(), scheme.clone()))
        })
    {
        open_external(text_url, from);
        return;
    }
    let id = NEXT_EXTERNAL.with(|n| {
        let next = n.get() + 1;
        n.set(next);
        format!("wk-external-{next}")
    });
    if app.is_some() {
        store_pending_external(
            id.clone(),
            PendingExternal {
                url: text_url.to_owned(),
                rememberable: rememberable.clone().map(|(s, o, k, _)| (s, o, k)),
                from,
                delegate: key(delegate),
            },
        );
    }
    let icon = app.as_ref().and_then(|(_, path)| icon_data_url(path));
    let request = text::external_app_request(&text::ExternalApp {
        id: &id,
        url: text_url,
        scheme: &scheme,
        origin: origin.as_deref(),
        app: app.as_ref().map(|(n, _)| n.as_str()),
        app_path: app.as_ref().map(|(_, p)| p.as_str()),
        icon: icon.as_deref(),
        rememberable: rememberable.is_some(),
    });
    delegate.emit(WebKitEvent::Page(PageEvent::ExternalApp(request)));
}

fn store_pending_external(id: String, pending: PendingExternal) {
    PENDING_EXTERNAL.with(|p| {
        let mut p = p.borrow_mut();
        if p.len() >= 50 {
            p.clear();
        }
        p.insert(id, pending);
    });
}

fn forget_external_asks_for_delegate_key(delegate_key: usize) {
    PENDING_EXTERNAL.with(|p| {
        p.borrow_mut()
            .retain(|_, pending| pending.delegate != delegate_key);
    });
}

fn forget_external_asks_for_delegate(delegate: &PageDelegate) {
    forget_external_asks_for_delegate_key(key(delegate));
}

pub fn forget_external_asks(tab: &TabId) {
    PENDING_EXTERNAL.with(|p| {
        p.borrow_mut()
            .retain(|_, pending| pending.from.as_ref() != Some(tab));
    });
}

pub fn resolve_external(id: &str, open: bool, remember: bool) {
    let Some(pending) = PENDING_EXTERNAL.with(|p| p.borrow_mut().remove(id)) else {
        return;
    };
    if !open {
        return;
    }
    if remember && let Some(grant) = pending.rememberable {
        EXTERNAL_GRANTS.with(|g| g.borrow_mut().insert(grant));
    }
    open_external(&pending.url, pending.from);
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn seed_external_ask_for_test(
    id: &str,
    url: &str,
    grant: ExternalGrant,
    from: Option<TabId>,
    delegate: usize,
) {
    store_pending_external(
        id.to_owned(),
        PendingExternal {
            url: url.to_owned(),
            rememberable: Some(grant),
            from,
            delegate,
        },
    );
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn has_external_grant_for_test(grant: &ExternalGrant) -> bool {
    EXTERNAL_GRANTS.with(|g| g.borrow().contains(grant))
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn has_pending_external_for_test(id: &str) -> bool {
    PENDING_EXTERNAL.with(|p| p.borrow().contains_key(id))
}

fn current_item(web: &WKWebView) -> usize {
    unsafe { web.backForwardList().currentItem() }
        .map(|item| Retained::as_ptr(&item) as usize)
        .unwrap_or(0)
}

fn popup_origin(web: &WKWebView) -> Option<String> {
    text::origin_of(&current_url(web))
}

fn popups_allowed(delegate: &PageDelegate, web: &WKWebView) -> bool {
    let profile = delegate.ivars().profile.borrow().clone();
    popup_origin(web).is_some_and(|origin| {
        crate::site_answers::answer(&profile, &origin, crate::site_answers::POPUPS) == Some(true)
    })
}

fn block_popup(delegate: &PageDelegate, web: &WKWebView, url: String, background: bool) {
    let item = current_item(web);
    let id = with_safety(delegate, |s| {
        s.last_popup += 1;
        let id = s.last_popup.to_string();
        s.popups.retain(|p| p.item == item);
        s.popups.push(HeldBlocked {
            id: id.clone(),
            url: url.clone(),
            background,
            item,
        });
        if s.popups.len() > text::BLOCKED_POPUPS_KEPT {
            s.popups.remove(0);
        }
        id
    });
    let origin = popup_origin(web).unwrap_or_default();
    delegate.emit(WebKitEvent::Page(PageEvent::PopupBlocked {
        id,
        url,
        origin,
    }));
}

pub fn open_blocked(tab: &TabId, popup_id: &str, always: bool) -> bool {
    let Some((web, delegate)) = with_page(tab, |p| (p.web.clone(), p.delegate.clone())) else {
        return false;
    };
    let item = current_item(&web);
    let popup = with_safety(&delegate, |s| {
        let at = s
            .popups
            .iter()
            .position(|p| p.id == popup_id && p.item == item)?;
        Some(s.popups.remove(at))
    });
    let Some(popup) = popup else {
        return false;
    };
    if always && let Some(origin) = popup_origin(&web) {
        let profile = delegate.ivars().profile.borrow().clone();
        crate::site_answers::note(&profile, &origin, crate::site_answers::POPUPS, Some(true));
    }
    delegate.emit(WebKitEvent::OpenUrl {
        url: popup.url,
        background: popup.background,
    });
    true
}

fn new_token(delegate: &PageDelegate) -> String {
    let token = objc2_foundation::NSUUID::new().UUIDString().to_string();
    with_safety(delegate, |s| s.token = token.clone());
    token
}

fn page_color() -> Option<String> {
    None
}

fn show_error_page(
    delegate: &PageDelegate,
    web: &WKWebView,
    domain: &str,
    code: i64,
    failing: &str,
) {
    let host = url::Url::parse(failing)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| failing.to_owned());
    let token = new_token(delegate);
    let page = text::error_page(
        failing,
        &host,
        domain,
        code,
        page_color().as_deref(),
        &token,
    );
    with_safety(delegate, |s| {
        s.showing_error = true;
        s.error_url = Some(failing.to_owned());
        s.interstitial = None;
        s.error_title = page.title.clone();
    });
    let base = NSURL::URLWithString(&ns(failing));
    unsafe {
        let _: Option<Retained<AnyObject>> =
            msg_send![web, loadHTMLString: &*ns(&page.html), baseURL: base.as_deref()];
    }
}

fn error_parts(error: &NSError) -> (String, i64, Option<String>) {
    let domain = error.domain().to_string();
    let code = error.code() as i64;
    let failing = unsafe {
        let info: Retained<AnyObject> = msg_send![error, userInfo];
        let url: Option<Retained<AnyObject>> =
            msg_send![&*info, objectForKey: &*ns("NSErrorFailingURLKey")];
        url.and_then(|u| {
            let text: Option<Retained<NSString>> = msg_send![&*u, absoluteString];
            text.map(|t| t.to_string())
        })
    };
    (domain, code, failing)
}

fn peer_trust(error: &NSError) -> Option<HeldTrust> {
    unsafe {
        let info: Retained<AnyObject> = msg_send![error, userInfo];
        let trust: *mut AnyObject =
            msg_send![&*info, objectForKey: &*ns("NSURLErrorFailingURLPeerTrustErrorKey")];
        if trust.is_null()
            || security::CFGetTypeID(trust as *const c_void) != security::SecTrustGetTypeID()
        {
            return None;
        }
        Some(HeldTrust::retain(trust as *const OpaqueSecTrust))
    }
}

fn load_failed(delegate: &PageDelegate, web: &WKWebView, error: &NSError, committed: bool) {
    let (domain, code, failing) = error_parts(error);
    let failing = failing.unwrap_or_else(|| current_url(web));
    if text::is_cancelled(&domain, code) || committed || failing.is_empty() {
        if !unsafe { web.isLoading() } {
            reveal_initial_page(web);
        }
        delegate.queue_navigation();
        return;
    }
    with_safety(delegate, |s| s.pending_hsts = None);
    if show_certificate_interstitial(delegate, web, error, &domain, code, &failing) {
        return;
    }
    show_error_page(delegate, web, &domain, code, &failing);
    delegate.queue_navigation();
}

fn show_certificate_interstitial(
    delegate: &PageDelegate,
    web: &WKWebView,
    error: &NSError,
    domain: &str,
    code: i64,
    failing: &str,
) -> bool {
    let host = url::Url::parse(failing)
        .ok()
        .filter(|u| u.scheme() == "https")
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default();
    if !text::is_certificate_failure(domain, code) || host.is_empty() {
        return false;
    }
    let fallback = text::certificate_fallback(code);
    let Some(trust) = peer_trust(error) else {
        if fallback.is_empty() {
            return false;
        }
        present_interstitial(delegate, web, failing, &host, fallback, None, None);
        return true;
    };
    let check = NEXT_TRUST.with(|n| {
        let next = n.get() + 1;
        n.set(next);
        next
    });
    with_safety(delegate, |s| {
        s.trust_check = check;
        s.interstitial = None;
        s.error_url = Some(failing.to_owned());
        s.showing_error = true;
    });
    let Some(tab) = delegate.ivars().tab.borrow().clone() else {
        return false;
    };
    let failing = failing.to_owned();
    let domain = domain.to_owned();
    let carried = crate::counted::carried();
    let spawned = std::thread::Builder::new()
        .name("ardia-webkit-trust".into())
        .spawn(move || {
            let _counting = carried.enter();
            let evaluated = security::evaluate(trust.address());
            let certificate = security::certificate_info(trust.address());
            let fingerprint = security::fingerprint(trust.address());
            drop(trust);
            on_main(Box::new(move || {
                let page = with_page(&tab, |p| (p.web.clone(), p.delegate.clone()));
                let Some((web, delegate)) = page else {
                    return;
                };
                let current = with_safety(&delegate, |s| {
                    s.trust_check == check
                        && s.showing_error
                        && s.error_url.as_deref() == Some(failing.as_str())
                });
                if !current {
                    return;
                }
                with_safety(&delegate, |s| s.trust_check = 0);
                let errors = if evaluated.is_empty() {
                    fallback
                } else {
                    evaluated
                };
                if errors.is_empty() {
                    show_error_page(&delegate, &web, &domain, code, &failing);
                    delegate.queue_navigation();
                    return;
                }
                present_interstitial(
                    &delegate,
                    &web,
                    &failing,
                    &host,
                    errors,
                    fingerprint,
                    certificate,
                );
            }));
        });
    spawned.is_ok()
}

fn now_ms() -> f64 {
    certs::now_seconds() * 1000.0
}

fn clock_text() -> String {
    unsafe {
        let formatter: Retained<AnyObject> = msg_send![objc2::class!(NSDateFormatter), new];
        let _: () = msg_send![&*formatter, setDateStyle: 4usize];
        let _: () = msg_send![&*formatter, setTimeStyle: 0usize];
        let now: Retained<AnyObject> = msg_send![objc2::class!(NSDate), date];
        let text: Retained<NSString> = msg_send![&*formatter, stringFromDate: &*now];
        text.to_string()
    }
}

fn present_interstitial(
    delegate: &PageDelegate,
    web: &WKWebView,
    url: &str,
    host: &str,
    errors: Vec<String>,
    fingerprint: Option<String>,
    certificate: Option<serde_json::Value>,
) {
    let (store, private) = store_key(delegate);
    let strict = certs::requires_secure_transport(host, &store, private);
    let overridable = fingerprint.is_some() && certs::overridable(&errors) && !strict;
    let blocked = Interstitial {
        url: url.to_owned(),
        host: host.to_owned(),
        errors,
        fingerprint,
        overridable,
        strict_transport: strict,
        certificate,
    };
    let token = new_token(delegate);
    let html = text::interstitial_page(&blocked, &token, now_ms(), &clock_text());
    with_safety(delegate, |s| {
        s.interstitial = Some(blocked);
        s.error_title = "Privacy error".into();
        s.error_url = Some(url.to_owned());
        s.showing_error = true;
    });
    let base = NSURL::URLWithString(&ns(url));
    unsafe {
        let _: Option<Retained<AnyObject>> =
            msg_send![web, loadHTMLString: &*ns(&html), baseURL: base.as_deref()];
    }
    emit_security(delegate);
    delegate.queue_navigation();
}

fn strict_decision(
    delegate: &PageDelegate,
    web: &WKWebView,
    action: &WKNavigationAction,
    url: &str,
    exempt: bool,
) -> bool {
    let passing = with_safety(delegate, |s| {
        let passing = s.strict_loading && s.strict_url.as_deref() == Some(url);
        if passing {
            s.strict_loading = false;
        }
        passing
    });
    if passing || exempt {
        return true;
    }
    let source = unsafe { action.sourceFrame() };
    let from_main = source.as_ref().is_some_and(|f| unsafe { f.isMainFrame() });
    let linked = unsafe { action.navigationType() } == WKNavigationType::LinkActivated;
    let (store, _) = store_key(delegate);
    let proceeds = with_safety(delegate, |s| {
        let proceeds = text::strict_proceed(
            s.strict_url.as_deref(),
            s.showing_error,
            url,
            from_main,
            linked,
        );
        if proceeds {
            s.strict_url = None;
        }
        proceeds
    });
    if proceeds {
        crate::content_rules::pass_strict(url, &store);
        crate::telemetry::note_webkit_count("blockerStrictProceed");
        unsafe {
            let _: () = msg_send![
                delegate,
                performSelector: sel!(ardiaLoadUrl:),
                withObject: &*ns(url),
                afterDelay: 0.0f64
            ];
        }
        return false;
    }
    let initiator = source
        .as_deref()
        .map(|frame| {
            unsafe { frame.securityOrigin().host() }
                .to_string()
                .to_lowercase()
        })
        .filter(|host| !host.is_empty());
    if !crate::content_rules::strict_blocks(url, initiator.as_deref(), &store) {
        return true;
    }
    show_strict_block(delegate, web, url);
    false
}

fn show_strict_block(delegate: &PageDelegate, web: &WKWebView, url: &str) {
    let token = new_token(delegate);
    with_safety(delegate, |s| {
        s.strict_url = Some(url.to_owned());
        s.strict_loading = true;
        s.interstitial = None;
        s.error_title = "Page blocked".into();
        s.error_url = Some(url.to_owned());
        s.showing_error = true;
    });
    let html = text::strict_block_page(url, &token);
    let base = NSURL::URLWithString(&ns(url));
    unsafe {
        let _: Option<Retained<AnyObject>> =
            msg_send![web, loadHTMLString: &*ns(&html), baseURL: base.as_deref()];
    }
    crate::telemetry::note_webkit_count("blockerStrictBlocked");
    delegate.queue_navigation();
}

fn page_action(
    delegate: &PageDelegate,
    web: &WKWebView,
    action: &WKNavigationAction,
    url: &str,
) -> bool {
    if !url.starts_with(&format!("{}:", text::PAGE_ACTION_SCHEME)) {
        return false;
    }
    let source_main = unsafe { action.sourceFrame() }
        .as_ref()
        .is_some_and(|f| unsafe { f.isMainFrame() });
    let (showing, token) = with_safety(delegate, |s| (s.showing_error, s.token.clone()));
    let Some((name, given)) = text::page_action_parts(url) else {
        return true;
    };
    if !source_main || !showing || given != token || !user_initiated(action) {
        return true;
    }
    match name.as_str() {
        "reload" => {
            reload_error(delegate, web);
        }
        "back" => leave_interstitial(delegate, web),
        "proceed" => proceed_through_interstitial(delegate, web),
        _ => {}
    }
    true
}

fn reload_error(delegate: &PageDelegate, web: &WKWebView) -> bool {
    let target = with_safety(delegate, |s| {
        s.showing_error.then(|| s.error_url.clone()).flatten()
    });
    let Some(target) = target else {
        return false;
    };
    with_safety(delegate, |s| s.showing_error = false);
    start_loading(web, &target);
    true
}

fn leave_interstitial(delegate: &PageDelegate, web: &WKWebView) {
    if unsafe { web.canGoBack() } {
        unsafe { web.goBack() };
        return;
    }
    with_safety(delegate, |s| {
        s.interstitial = None;
        s.showing_error = false;
    });
    start_loading(web, "about:blank");
}

fn proceed_through_interstitial(delegate: &PageDelegate, web: &WKWebView) {
    let Some(blocked) = with_safety(delegate, |s| s.interstitial.clone()) else {
        return;
    };
    let Some(print) = blocked.fingerprint.clone().filter(|_| blocked.overridable) else {
        return;
    };
    let (store, private) = store_key(delegate);
    certs::allow(&store, private, &blocked.host, &print, &blocked.errors);
    with_safety(delegate, |s| {
        s.interstitial = None;
        s.showing_error = false;
    });
    start_loading(web, &blocked.url);
}

fn adjust_snapshot(delegate: &PageDelegate, nav: &mut WebKitNavigation) {
    let (showing, title) = with_safety(delegate, |s| (s.showing_error, s.error_title.clone()));
    if showing {
        nav.title = title;
        nav.committed_url = String::new();
        nav.theme_color = None;
    }
}

fn provisional_started(delegate: &PageDelegate, web: &WKWebView) {
    let url = current_url(web);
    with_safety(delegate, |s| {
        s.pending_hsts = None;
        if s.showing_error && s.error_url.as_deref() != Some(url.as_str()) {
            s.showing_error = false;
        }
    });
}

fn committed(delegate: &PageDelegate, web: &WKWebView) {
    page_changed(delegate);
    let item = current_item(web);
    with_safety(delegate, |s| {
        if !s.showing_error {
            s.error_url = None;
            s.interstitial = None;
        }
        s.popups.retain(|p| p.item == item);
    });
    record_transport_security(delegate, web);
    emit_security(delegate);
    schedule_history_save(delegate);
}

fn response_hsts(response: &NSHTTPURLResponse) -> Option<(String, String)> {
    let url = response.URL()?;
    if !url.scheme()?.to_string().eq_ignore_ascii_case("https") {
        return None;
    }
    let host = url.host()?;
    let header = response.valueForHTTPHeaderField(&ns("Strict-Transport-Security"))?;
    Some((host.to_string(), header.to_string()))
}

#[repr(C)]
pub struct OpaqueSecTrust {
    _private: [u8; 0],
}

unsafe impl objc2::encode::RefEncode for OpaqueSecTrust {
    const ENCODING_REF: objc2::encode::Encoding =
        objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Struct("__SecTrust", &[]));
}

fn server_trust(web: &WKWebView) -> Option<usize> {
    let trust: *const OpaqueSecTrust = unsafe { msg_send![web, serverTrust] };
    (!trust.is_null()).then_some(trust as usize)
}

fn record_transport_security(delegate: &PageDelegate, web: &WKWebView) {
    let Some((host, header)) = with_safety(delegate, |s| s.pending_hsts.take()) else {
        return;
    };
    let url = current_url(web);
    let Some(current) = url::Url::parse(&url)
        .ok()
        .filter(|u| u.scheme() == "https")
        .and_then(|u| u.host_str().map(str::to_owned))
    else {
        return;
    };
    if certs::normalized_host(&current) != certs::normalized_host(&host) {
        return;
    }
    let fingerprint = server_trust(web).and_then(security::fingerprint);
    let (store, private) = store_key(delegate);
    certs::note_transport_security(&store, private, &header, &current, fingerprint.as_deref());
}

fn security_info(delegate: &PageDelegate, web: &WKWebView) -> serde_json::Value {
    use serde_json::json;
    let url = current_url(web);
    let parsed = url::Url::parse(&url).ok();
    let scheme = parsed
        .as_ref()
        .map(|u| u.scheme().to_owned())
        .unwrap_or_default();
    let origin = if matches!(scheme.as_str(), "http" | "https") {
        text::origin_of(&url)
    } else {
        None
    };
    let mut info = json!({ "url": url, "origin": origin });
    let (showing, interstitial) =
        with_safety(delegate, |s| (s.showing_error, s.interstitial.clone()));
    if showing {
        match interstitial.filter(|_| scheme == "https") {
            Some(blocked) => {
                info["level"] = json!("certificateError");
                info["certificateErrors"] = json!(blocked.errors);
                info["mixedContent"] = serde_json::Value::Null;
                info["isEV"] = json!(false);
                if let Some(certificate) = blocked.certificate {
                    info["certificate"] = certificate;
                }
            }
            None => {
                info["level"] = json!(if scheme == "http" { "insecure" } else { "none" });
            }
        }
        return info;
    }
    match scheme.as_str() {
        "https" => {
            let trust = server_trust(web);
            let host = parsed
                .as_ref()
                .and_then(|u| u.host_str())
                .unwrap_or("")
                .to_lowercase();
            let print = trust.and_then(security::fingerprint);
            let (store, private) = store_key(delegate);
            let bypassed = if host.is_empty() {
                Vec::new()
            } else {
                certs::bypassed_errors(&store, private, &host, print.as_deref())
                    .or_else(|| {
                        print
                            .is_none()
                            .then(|| certs::bypassed_errors(&store, private, &host, None))
                            .flatten()
                    })
                    .map(|errors| {
                        if errors.is_empty() {
                            vec!["invalid".to_owned()]
                        } else {
                            errors
                        }
                    })
                    .unwrap_or_default()
            };
            let secure_only = unsafe { web.hasOnlySecureContent() };
            info["level"] = json!(if !bypassed.is_empty() {
                "certificateError"
            } else if secure_only {
                "secure"
            } else {
                "mixed"
            });
            info["mixedContent"] = if secure_only {
                serde_json::Value::Null
            } else {
                json!("displayed")
            };
            info["isEV"] =
                json!(bypassed.is_empty() && trust.is_some_and(security::extended_validation));
            info["certificateErrors"] = json!(bypassed);
            if let Some(certificate) = trust.and_then(security::certificate_info) {
                info["certificate"] = certificate;
            }
        }
        "http" => info["level"] = json!("insecure"),
        "file" => info["level"] = json!("local"),
        _ => info["level"] = json!("none"),
    }
    info
}

fn emit_security(delegate: &PageDelegate) {
    if let Some(web) = delegate.web() {
        let info = security_info(delegate, &web);
        delegate.emit(WebKitEvent::Page(PageEvent::Security(info)));
    }
}

fn apply_https_policy(action: &WKNavigationAction, preferences: &WKWebpagePreferences, main: bool) {
    if !main {
        return;
    }
    let Some(url) = (unsafe { action.request() }).URL() else {
        return;
    };
    if url
        .scheme()
        .map(|s| s.to_string().to_lowercase())
        .as_deref()
        != Some("http")
    {
        return;
    }
    let Some(host) = url.host().map(|h| h.to_string().to_lowercase()) else {
        return;
    };
    let port: Option<Retained<AnyObject>> = unsafe { msg_send![&*url, port] };
    let port = port.map(|p| unsafe { msg_send![&*p, unsignedShortValue] });
    let responds: bool = unsafe {
        msg_send![preferences, respondsToSelector: sel!(setPreferredHTTPSNavigationPolicy:)]
    };
    if !responds {
        return;
    }
    let policy: isize = if text::upgrades_to_https(&host, port) {
        1
    } else {
        0
    };
    unsafe {
        let _: () = msg_send![preferences, setPreferredHTTPSNavigationPolicy: policy];
    }
}

fn answer_challenge(
    delegate: &PageDelegate,
    challenge: &AnyObject,
    handler: RcBlock<dyn Fn(isize, *mut AnyObject)>,
) {
    let answer = ChallengeAnswer::new(None, move |reply: Option<HeldTrust>| match reply {
        Some(trust) => unsafe {
            let credential: Retained<AnyObject> = msg_send![
                objc2::class!(NSURLCredential),
                credentialForTrust: trust.trust()
            ];
            handler.call((0, Retained::as_ptr(&credential).cast_mut()));
        },
        None => handler.call((1, std::ptr::null_mut())),
    });
    let Some(check) = (unsafe { exception_check(delegate, challenge) }) else {
        return answer.give(None);
    };
    if !ensure_pump() {
        return answer.give(None);
    }
    let ExceptionCheck {
        trust,
        store,
        private,
        host,
        print,
    } = check;
    let carried = crate::counted::carried();
    check_challenge_off_main(
        answer,
        trust,
        |trust| security::evaluate(trust.address()),
        move |errors| !errors.is_empty() && certs::allows(&store, private, &host, &print, errors),
        |work| {
            std::thread::Builder::new()
                .name("ardia-webkit-trust".into())
                .spawn(move || {
                    let _counting = carried.enter();
                    work()
                })
                .map(drop)
        },
        on_main,
    );
}

struct ExceptionCheck {
    trust: HeldTrust,
    store: String,
    private: bool,
    host: String,
    print: String,
}

unsafe fn exception_check(
    delegate: &PageDelegate,
    challenge: &AnyObject,
) -> Option<ExceptionCheck> {
    unsafe {
        let space: Option<Retained<AnyObject>> =
            msg_send![challenge, performSelector: sel!(protectionSpace)];
        let space = space?;
        let method: Retained<NSString> = msg_send![&*space, authenticationMethod];
        if method.to_string() != "NSURLAuthenticationMethodServerTrust" {
            return None;
        }
        let trust: *const OpaqueSecTrust = msg_send![&*space, serverTrust];
        if trust.is_null() {
            return None;
        }
        let host: Retained<NSString> = msg_send![&*space, host];
        let host = host.to_string();
        let (store, private) = store_key(delegate);
        let print = security::fingerprint(trust as usize)?;
        if !certs::has_exception(&store, private, &host) {
            return None;
        }
        Some(ExceptionCheck {
            trust: HeldTrust::retain(trust),
            store,
            private,
            host,
            print,
        })
    }
}

fn adopt_download(delegate: &PageDelegate, web: &WKWebView, download: &AnyObject) {
    reveal_initial_page(web);
    let (_, private) = store_key(delegate);
    let profile = delegate.ivars().profile.borrow().clone();
    downloads::adopt(download, &profile, private, web);
}

fn response_policy(
    navigation: &AnyObject,
    set_pending_hsts: impl FnOnce(Option<(String, String)>),
) -> WKNavigationResponsePolicy {
    let main: bool = unsafe { msg_send![navigation, isForMainFrame] };
    let inner: Option<Retained<NSURLResponse>> = unsafe { msg_send![navigation, response] };
    let http = inner
        .as_deref()
        .and_then(|response| response.downcast_ref::<NSHTTPURLResponse>());
    if main {
        set_pending_hsts(http.and_then(response_hsts));
    }
    if inner.is_none() {
        return WKNavigationResponsePolicy::Cancel;
    }
    let can_show: bool = unsafe { msg_send![navigation, canShowMIMEType] };
    let disposition = http
        .and_then(|response| response.valueForHTTPHeaderField(&ns("Content-Disposition")))
        .map(|value| value.to_string());
    if !can_show || (main && text::content_disposition_attachment(disposition.as_deref())) {
        WKNavigationResponsePolicy::Download
    } else {
        WKNavigationResponsePolicy::Allow
    }
}

pub fn capture_history() {
    if pump_closed() {
        return;
    }
    history_queue().begin_capture();
    let delegates: Vec<Retained<PageDelegate>> = PAGES
        .try_with(|pages| {
            pages
                .borrow()
                .values()
                .map(|page| page.delegate.clone())
                .collect()
        })
        .unwrap_or_default();
    for delegate in delegates {
        save_history_sync(&delegate);
    }
}

pub fn history_saved_by(deadline: std::time::Instant) -> ardia_state::settled::Settled {
    history_queue().saved_by(deadline)
}

pub fn flush_history() {
    capture_history();
    if !history_saved_by(std::time::Instant::now() + std::time::Duration::from_secs(2)).succeeded {
        log::warn!("[webkit] tab history was still saving when Ardia moved on");
    }
}

enum HistoryJob {
    Write(HistorySave),
    Remove(PathBuf),
    RemoveSince(PathBuf, std::time::SystemTime),
    EmptyTrash(PathBuf),
    Answer(PathBuf, ClearAnswer),
    Flush(std::sync::mpsc::Sender<()>),
}

struct ClearReply(Option<Box<dyn FnOnce(bool) + Send>>);

impl Drop for ClearReply {
    fn drop(&mut self) {
        if let Some(reply) = self.0.take() {
            reply(false);
        }
    }
}

#[derive(Clone)]
struct ClearAnswer(std::sync::Arc<SafetyMutex<ClearReply>>);

impl ClearAnswer {
    fn new(reply: Box<dyn FnOnce(bool) + Send>) -> Self {
        Self(std::sync::Arc::new(SafetyMutex::new(ClearReply(Some(
            reply,
        )))))
    }

    fn give(&self, ok: bool) {
        let reply = self.0.lock().ok().and_then(|mut held| held.0.take());
        if let Some(reply) = reply {
            reply(ok);
        }
    }
}

enum HistoryOutcome {
    Done,
    SnapshotFailed,
    Cleared(PathBuf),
    StillOnDisk(PathBuf),
    StillInTrash(PathBuf),
    TrashEmptied(PathBuf),
    RangeCleared(PathBuf),
    RangeInTrash(PathBuf),
    Answer(PathBuf, ClearAnswer),
}

fn run_history_job(job: HistoryJob) -> HistoryOutcome {
    match job {
        HistoryJob::Write(save) => match write_history(save) {
            Ok(()) => HistoryOutcome::Done,
            Err(problem) => {
                log::warn!("[webkit] a tab history snapshot couldn't be written: {problem}");
                HistoryOutcome::SnapshotFailed
            }
        },
        HistoryJob::Remove(folder) => match remove_history(&folder, None) {
            Ok(()) => HistoryOutcome::Cleared(folder),
            Err(not_removed) => {
                log::warn!(
                    "[webkit] tab history for a cleared profile is still on disk: {not_removed}"
                );
                if not_removed.moved {
                    HistoryOutcome::StillInTrash(folder)
                } else {
                    HistoryOutcome::StillOnDisk(folder)
                }
            }
        },
        HistoryJob::RemoveSince(folder, cutoff) => match remove_history(&folder, Some(cutoff)) {
            Ok(()) => HistoryOutcome::RangeCleared(folder),
            Err(not_removed) => {
                log::warn!(
                    "[webkit] tab history inside a cleared range is still on disk: {not_removed}"
                );
                if not_removed.moved {
                    HistoryOutcome::RangeInTrash(folder)
                } else {
                    HistoryOutcome::StillOnDisk(folder)
                }
            }
        },
        HistoryJob::EmptyTrash(tabs) => match empty_history_trash(&tabs) {
            Ok(()) => HistoryOutcome::TrashEmptied(tabs),
            Err(problem) => {
                log::warn!("[webkit] cleared tab history is still on disk: {problem}");
                HistoryOutcome::StillOnDisk(tabs)
            }
        },
        HistoryJob::Answer(folder, answer) => HistoryOutcome::Answer(folder, answer),
        HistoryJob::Flush(done) => {
            let _ = done.send(());
            HistoryOutcome::Done
        }
    }
}

pub const HISTORY_CLEAR_MARKERS_FAILED: &str = "webkit_history_clear_markers_failed";
pub const HISTORY_TRASH_EMPTIED_LATE: &str = "webkit_history_trash_emptied_late";
const TRASH_MARK: &str = ".trash-";

fn remove_entries(folder: &Folder) -> std::io::Result<()> {
    for file in folder.all_names()? {
        let Some(info) = folder.entry(&file)? else {
            continue;
        };
        if info.st_mode & libc::S_IFMT == libc::S_IFDIR {
            return Err(std::io::Error::other("a folder inside tab history"));
        }
        folder.remove(&file);
        if folder.entry(&file)?.is_some() {
            return Err(std::io::Error::other("a tab history file stayed"));
        }
    }
    Ok(())
}

fn remove_trash(parent: &Folder, trash: &str) -> std::io::Result<()> {
    let Some(entry) = parent.entry(trash)? else {
        return Ok(());
    };
    if entry.st_mode & libc::S_IFMT != libc::S_IFDIR {
        parent.remove(trash);
    } else {
        remove_entries(&parent.folder_at(trash)?)?;
        parent.remove_folder(trash)?;
    }
    match parent.entry(trash)? {
        Some(_) => Err(std::io::Error::other("cleared tab history stayed")),
        None => Ok(()),
    }
}

fn empty_history_trash(tabs: &std::path::Path) -> std::io::Result<()> {
    let root = match Folder::open_read_only(tabs) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        root => root?,
    };
    let mut left = None;
    for name in root.all_names()? {
        if !is_trash_name(&name) {
            continue;
        }
        match remove_trash(&root, &name) {
            Ok(()) => ardia_telemetry::counts::count(HISTORY_TRASH_EMPTIED_LATE),
            Err(problem) => left = Some(problem),
        }
    }
    left.map_or(Ok(()), Err)
}

fn is_trash_name(name: &str) -> bool {
    let Some((folder, id)) = name.split_once(TRASH_MARK) else {
        return false;
    };
    let folder_ok = folder
        .strip_prefix('p')
        .is_some_and(|hex| !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()));
    let id_ok = id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        });
    folder_ok && id_ok
}

fn empty_trash_at_launch() {
    let Some(dir) = HISTORY_DIR.with(|h| h.borrow().clone()) else {
        return;
    };
    queue_history(HistoryJob::EmptyTrash(dir.join("WebKit Tab History")));
}

#[derive(Default)]
struct HistoryBacklog {
    jobs: VecDeque<crate::counted::Counted<HistoryJob>>,
    serviced: bool,
    snapshot_failed: bool,
    uncleared: HashSet<PathBuf>,
    in_trash: HashSet<PathBuf>,
    last_removal: HashMap<PathBuf, bool>,
}

#[derive(Default)]
struct HistoryQueue {
    backlog: SafetyMutex<HistoryBacklog>,
    arrived: std::sync::Condvar,
    #[cfg(test)]
    refuse_start: std::sync::atomic::AtomicBool,
}

struct HistoryWorkerRetires<'a>(&'a HistoryQueue);

impl Drop for HistoryWorkerRetires<'_> {
    fn drop(&mut self) {
        self.0.backlog().serviced = false;
    }
}

impl HistoryQueue {
    fn backlog(&self) -> std::sync::MutexGuard<'_, HistoryBacklog> {
        self.backlog
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn begin_capture(&self) {
        self.backlog().snapshot_failed = false;
    }

    fn push(self: &std::sync::Arc<Self>, job: HistoryJob) -> bool {
        let mut backlog = self.backlog();
        backlog.jobs.push_back(crate::counted::Counted::new(job));
        let serviced = self.keep_serviced(&mut backlog);
        drop(backlog);
        self.arrived.notify_one();
        serviced
    }

    fn keep_serviced(self: &std::sync::Arc<Self>, backlog: &mut HistoryBacklog) -> bool {
        if backlog.serviced {
            return true;
        }
        #[cfg(test)]
        if self.refuse_start.load(std::sync::atomic::Ordering::Acquire) {
            return false;
        }
        let queue = std::sync::Arc::clone(self);
        let carried = crate::counted::carried();
        match std::thread::Builder::new()
            .name("ardia-webkit-history".into())
            .spawn(move || {
                let _counting = carried.enter();
                queue.serve()
            }) {
            Ok(_) => {
                backlog.serviced = true;
                true
            }
            Err(problem) => {
                log::warn!(
                    "[webkit] the tab history worker didn't start, so history waits in order: {problem}"
                );
                false
            }
        }
    }

    fn serve(self: std::sync::Arc<Self>) {
        let _retires = HistoryWorkerRetires(&self);
        loop {
            let job = {
                let mut backlog = self.backlog();
                loop {
                    #[cfg(test)]
                    if self.refuse_start.load(std::sync::atomic::Ordering::Acquire) {
                        return;
                    }
                    if let Some(job) = backlog.jobs.pop_front() {
                        break job;
                    }
                    backlog = self
                        .arrived
                        .wait(backlog)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            };
            let clearing = match job.get() {
                HistoryJob::Remove(folder)
                | HistoryJob::RemoveSince(folder, _)
                | HistoryJob::EmptyTrash(folder) => Some(folder.clone()),
                _ => None,
            };
            let outcome =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.run(run_history_job)))
                    .unwrap_or_else(|_| {
                        clearing.map_or(HistoryOutcome::SnapshotFailed, HistoryOutcome::StillOnDisk)
                    });
            self.record(outcome);
        }
    }

    fn record(&self, outcome: HistoryOutcome) {
        let mut backlog = self.backlog();
        match outcome {
            HistoryOutcome::Answer(folder, answer) => {
                let ok = backlog.last_removal.remove(&folder).unwrap_or(false);
                drop(backlog);
                answer.give(ok);
            }
            HistoryOutcome::Done => {}
            HistoryOutcome::SnapshotFailed => backlog.snapshot_failed = true,
            HistoryOutcome::Cleared(folder) => {
                backlog.uncleared.remove(&folder);
                backlog.in_trash.remove(&folder);
                backlog.last_removal.insert(folder, true);
            }
            HistoryOutcome::StillOnDisk(folder) => {
                backlog.uncleared.insert(folder.clone());
                backlog.last_removal.insert(folder, false);
            }
            HistoryOutcome::StillInTrash(folder) => {
                backlog.uncleared.remove(&folder);
                backlog.in_trash.insert(folder.clone());
                backlog.last_removal.insert(folder, true);
            }
            HistoryOutcome::RangeCleared(folder) => {
                backlog.in_trash.remove(&folder);
                backlog.last_removal.insert(folder, true);
            }
            HistoryOutcome::RangeInTrash(folder) => {
                backlog.in_trash.insert(folder.clone());
                backlog.last_removal.insert(folder, true);
            }
            HistoryOutcome::TrashEmptied(tabs) => {
                backlog.uncleared.remove(&tabs);
                backlog.in_trash.retain(|folder| !folder.starts_with(&tabs));
            }
        }
    }

    fn saved_by(
        self: &std::sync::Arc<Self>,
        deadline: std::time::Instant,
    ) -> ardia_state::settled::Settled {
        use ardia_state::settled::Settled;
        let (done, finished) = std::sync::mpsc::channel();
        loop {
            let mut backlog = self.backlog();
            if self.keep_serviced(&mut backlog) {
                backlog
                    .jobs
                    .push_back(crate::counted::Counted::new(HistoryJob::Flush(done)));
                break;
            }
            drop(backlog);
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Settled::RUNNING;
            }
            std::thread::sleep(left.min(std::time::Duration::from_millis(50)));
        }
        self.arrived.notify_one();
        if finished
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            .is_err()
        {
            return Settled::RUNNING;
        }
        let backlog = self.backlog();
        Settled::of(
            true,
            !backlog.snapshot_failed && backlog.uncleared.is_empty() && backlog.in_trash.is_empty(),
        )
    }
}

#[cfg(test)]
thread_local! {
    static OWN_HISTORY_QUEUE: std::cell::Cell<Option<&'static std::sync::Arc<HistoryQueue>>> =
        const { std::cell::Cell::new(None) };
}

fn history_queue() -> &'static std::sync::Arc<HistoryQueue> {
    #[cfg(test)]
    if let Some(own) = OWN_HISTORY_QUEUE.with(std::cell::Cell::get) {
        return own;
    }
    static QUEUE: SafetyOnce<std::sync::Arc<HistoryQueue>> = SafetyOnce::new();
    QUEUE.get_or_init(Default::default)
}

fn queue_history(job: HistoryJob) -> bool {
    history_queue().push(job)
}

#[cfg(test)]
fn refuse_history_worker(refuse: bool) {
    let queue = history_queue();
    queue
        .refuse_start
        .store(refuse, std::sync::atomic::Ordering::Release);
    let give_up = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut backlog = queue.backlog();
    while refuse && backlog.serviced && std::time::Instant::now() < give_up {
        queue.arrived.notify_all();
        backlog = queue
            .arrived
            .wait_timeout(backlog, std::time::Duration::from_millis(10))
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .0;
    }
}

#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum HistoryHookPoint {
    MarkerRead,
    Checked,
    Trashed,
}

#[cfg(test)]
type HistoryHook = Box<dyn FnOnce() + Send>;

#[cfg(test)]
static HISTORY_HOOKS: SafetyMutex<Vec<(PathBuf, HistoryHookPoint, HistoryHook)>> =
    SafetyMutex::new(Vec::new());

#[cfg(test)]
fn hook_history(
    folder: &std::path::Path,
    point: HistoryHookPoint,
    hook: impl FnOnce() + Send + 'static,
) {
    if let Ok(mut hooks) = HISTORY_HOOKS.lock() {
        hooks.push((folder.to_path_buf(), point, Box::new(hook)));
    }
}

#[cfg(test)]
fn unhook_history(folder: &std::path::Path) {
    if let Ok(mut hooks) = HISTORY_HOOKS.lock() {
        hooks.retain(|(hooked, _, _)| hooked != folder);
    }
}

#[cfg(test)]
fn run_history_hook(folder: &std::path::Path, point: HistoryHookPoint) {
    let hook = HISTORY_HOOKS.lock().ok().and_then(|mut hooks| {
        hooks
            .iter()
            .position(|(hooked, at, _)| hooked == folder && *at == point)
            .map(|found| hooks.swap_remove(found).2)
    });
    if let Some(hook) = hook {
        hook();
    }
}

pub fn set_history_dir(dir: Option<PathBuf>) {
    HISTORY_DIR.with(|h| *h.borrow_mut() = dir);
    empty_trash_at_launch();
}

fn history_folder(profile: &str) -> Option<PathBuf> {
    HISTORY_DIR.with(|h| h.borrow().clone()).map(|dir| {
        dir.join("WebKit Tab History")
            .join(format!("p{}", text::hex_upper(profile)))
    })
}

fn history_parent(
    folder: &std::path::Path,
    create: bool,
) -> std::io::Result<Option<(Folder, String)>> {
    let unnamed =
        || std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a tab history folder");
    let name = folder
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(unnamed)?
        .to_owned();
    let tabs = folder.parent().ok_or_else(unnamed)?;
    let tabs_name = tabs
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(unnamed)?;
    let root = match Folder::open_chosen(tabs.parent().ok_or_else(unnamed)?) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && !create => {
            return Ok(None);
        }
        root => root?,
    };
    let parent = match root.folder_at(tabs_name) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && create => {
            root.create_folder(tabs_name)?;
            root.folder_at(tabs_name)?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        parent => parent?,
    };
    Ok(Some((parent, name)))
}

struct NotRemoved {
    problem: std::io::Error,
    moved: bool,
}

impl From<std::io::Error> for NotRemoved {
    fn from(problem: std::io::Error) -> Self {
        NotRemoved {
            problem,
            moved: false,
        }
    }
}

impl std::fmt::Display for NotRemoved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.problem.fmt(f)
    }
}

fn trash_name(name: &str) -> String {
    format!(
        "{name}{TRASH_MARK}{}",
        objc2_foundation::NSUUID::new().UUIDString()
    )
}

fn trash_live_history(parent: &Folder, name: &str) -> bool {
    parent
        .entry(name)
        .ok()
        .flatten()
        .is_some_and(|entry| entry.st_mode & libc::S_IFMT == libc::S_IFDIR)
        && parent.rename(name, &trash_name(name)).is_ok()
}

fn clear_files(
    own: &Folder,
    since: Option<std::time::SystemTime>,
    trash: Option<&Folder>,
) -> std::io::Result<()> {
    for file in own.all_names()? {
        let Some(info) = own.entry(&file)? else {
            continue;
        };
        if info.st_mode & libc::S_IFMT == libc::S_IFDIR {
            return Err(std::io::Error::other("a folder inside tab history"));
        }
        let saved_before = own
            .regular_modified(&file)?
            .zip(since)
            .is_some_and(|(at, cutoff)| at < cutoff);
        if saved_before {
            continue;
        }
        if !trash.is_some_and(|trash| own.move_into(&file, trash).is_ok()) {
            own.remove(&file);
        }
        if own.entry(&file)?.is_some() {
            return Err(std::io::Error::other("a tab history file stayed"));
        }
    }
    Ok(())
}

fn empty_own_trash(parent: &Folder, name: &str) -> Result<(), NotRemoved> {
    let own = format!("{name}{TRASH_MARK}");
    let mut left = Ok(());
    for trash in parent.all_names()? {
        if !trash.starts_with(&own) || !is_trash_name(&trash) {
            continue;
        }
        if let Err(problem) = remove_trash(parent, &trash) {
            left = Err(NotRemoved {
                problem,
                moved: true,
            });
        }
    }
    left
}

fn remove_history(
    folder: &std::path::Path,
    since: Option<std::time::SystemTime>,
) -> Result<(), NotRemoved> {
    let Some((parent, name)) = history_parent(folder, false)? else {
        return Ok(());
    };
    match parent.entry(&name)? {
        Some(entry) if entry.st_mode & libc::S_IFMT != libc::S_IFDIR => {
            parent.remove(&name);
            if parent.entry(&name)?.is_some() {
                return Err(std::io::Error::other("a link in place of tab history stayed").into());
            }
        }
        Some(_) if since.is_none() && trash_live_history(&parent, &name) => {}
        Some(_) if since.is_none() => {
            clear_files(&parent.folder_at(&name)?, None, None)?;
            parent.remove_folder(&name)?;
        }
        Some(_) => {
            let trash = trash_name(&name);
            let into = parent
                .create_folder(&trash)
                .and_then(|()| parent.folder_at(&trash))
                .ok();
            clear_files(&parent.folder_at(&name)?, since, into.as_ref())?;
        }
        None => {}
    }
    #[cfg(test)]
    run_history_hook(folder, HistoryHookPoint::Trashed);
    empty_own_trash(&parent, &name)
}

fn history_marker(folder: &std::path::Path, kind: &str) -> PathBuf {
    let name = folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    folder.with_file_name(format!("{name}.{kind}"))
}

fn restorable_snapshot(folder: &std::path::Path, saved: &serde_json::Value) -> bool {
    let epoch = std::fs::read_to_string(history_marker(folder, "cleared")).ok();
    saved.get("version").and_then(serde_json::Value::as_i64) == Some(1)
        && epoch.is_none_or(|e| {
            saved.get("epoch").and_then(serde_json::Value::as_str) == Some(e.as_str())
        })
}

const MAX_COPIED_HISTORY_BYTES: usize = 32 * 1024 * 1024;
const COPIED_HISTORY_WAITS: std::time::Duration = std::time::Duration::from_secs(60);

struct CopiedHistory {
    taken: std::time::Instant,
    profile: String,
    generation: u64,
    url: String,
    state: Vec<u8>,
}

thread_local! {
    static COPIED_HISTORY: RefCell<HashMap<TabId, CopiedHistory>> = RefCell::new(HashMap::new());
}

pub fn copy_history(copy: &TabId, source: &TabId, profile: &str) {
    let Some(folder) = history_folder(profile) else {
        return;
    };
    let generation = history_generation(&folder);
    let live = with_page(source, |page| {
        let current = *page.delegate.ivars().profile.borrow() == profile
            && known_safety(&page.delegate, |s| {
                !s.private && s.history_generation == generation
            })
            .unwrap_or(false);
        current
            .then(|| page.delegate.web())
            .flatten()
            .and_then(|web| live_history(&web))
    })
    .flatten();
    let Some((url, state)) = live.or_else(|| saved_history(&folder, source)) else {
        return;
    };
    if state.len() > MAX_COPIED_HISTORY_BYTES {
        return;
    }
    let copied = CopiedHistory {
        taken: std::time::Instant::now(),
        profile: profile.to_owned(),
        generation,
        url,
        state,
    };
    COPIED_HISTORY.with(|copies| copies.borrow_mut().insert(copy.clone(), copied));
}

pub fn keep_copied_history(waiting: impl Fn(&TabId) -> bool) {
    COPIED_HISTORY.with(|copies| {
        copies
            .borrow_mut()
            .retain(|tab, copied| copied.taken.elapsed() < COPIED_HISTORY_WAITS && waiting(tab))
    });
}

fn take_copied_history(spec: &PageSpec) -> Option<(String, Vec<u8>)> {
    let copied = COPIED_HISTORY.with(|copies| copies.borrow_mut().remove(&spec.tab))?;
    let folder = history_folder(&spec.profile)?;
    let current = copied.profile == spec.profile
        && copied.generation == history_generation(&folder)
        && !history_marker(&folder, "forgotten").exists();
    current.then_some((copied.url, copied.state))
}

fn saved_in_a_cleared_range(folder: &std::path::Path, saved: std::time::SystemTime) -> bool {
    history_writes().lock().map_or(true, |writes| {
        writes.cleared_ranges.get(folder).is_some_and(|ranges| {
            ranges
                .iter()
                .any(|(from, cleared_at)| saved >= *from && saved < *cleared_at)
        })
    })
}

fn saved_history(folder: &std::path::Path, tab: &TabId) -> Option<(String, Vec<u8>)> {
    if history_marker(folder, "forgotten").exists() {
        return None;
    }
    let file = folder.join(text::hex_upper(tab.as_str()));
    let opened_file::Opened::File(handle, info) =
        opened_file::open(&file, opened_file::Links::Follow)
    else {
        return None;
    };
    if !info.is_file()
        || info
            .modified()
            .is_ok_and(|saved| saved_in_a_cleared_range(folder, saved))
    {
        return None;
    }
    let data = opened_file::read_limited(handle, 32 * 1024 * 1024)?;
    let saved = serde_json::from_slice::<serde_json::Value>(&data).ok()?;
    if !restorable_snapshot(folder, &saved) {
        return None;
    }
    let url = saved.get("url").and_then(serde_json::Value::as_str)?;
    let state = saved.get("state").and_then(serde_json::Value::as_str)?;
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(state)
        .ok()?;
    Some((url.to_owned(), bytes))
}

fn history_to_restore(web: &WKWebView, spec: &PageSpec) -> Option<SavedHistory> {
    let copied = take_copied_history(spec);
    if spec.private || spec.url.is_empty() {
        return None;
    }
    let folder = history_folder(&spec.profile)?;
    let generation = history_generation(&folder);
    let (url, state) = copied.or_else(|| saved_history(&folder, &spec.tab))?;
    if !text::same_page(&url, &spec.url) {
        return None;
    }
    let responds: bool = unsafe { msg_send![web, respondsToSelector: sel!(setInteractionState:)] };
    responds.then_some(SavedHistory { state, generation })
}

fn history_still_current(profile: &str, generation: u64) -> bool {
    history_folder(profile).is_some_and(|folder| {
        history_generation(&folder) == generation && !history_marker(&folder, "forgotten").exists()
    })
}

fn apply_history(web: &WKWebView, state: &[u8]) -> bool {
    unsafe {
        let data: Retained<AnyObject> = msg_send![
            objc2::class!(NSData),
            dataWithBytes: state.as_ptr().cast::<c_void>(),
            length: state.len()
        ];
        let _: () = msg_send![web, setInteractionState: &*data];
    }
    let restored = unsafe { web.backForwardList().currentItem() }.is_some();
    if restored {
        crate::telemetry::note_webkit_count("historyRestored");
    }
    restored
}

fn live_history(web: &WKWebView) -> Option<(String, Vec<u8>)> {
    let item = (unsafe { web.backForwardList().currentItem() })?;
    let url = unsafe { item.URL() }
        .absoluteString()
        .map(|s| s.to_string())
        .unwrap_or_default();
    let responds: bool = unsafe { msg_send![web, respondsToSelector: sel!(interactionState)] };
    if !responds {
        return None;
    }
    let state: Option<Retained<AnyObject>> = unsafe { msg_send![web, interactionState] };
    let state = state?;
    let is_data: bool = unsafe { msg_send![&*state, isKindOfClass: objc2::class!(NSData)] };
    if !is_data {
        return None;
    }
    let bytes = unsafe {
        let pointer: *const c_void = msg_send![&*state, bytes];
        let pointer = pointer.cast::<u8>();
        let length: usize = msg_send![&*state, length];
        if pointer.is_null() {
            return None;
        }
        std::slice::from_raw_parts(pointer, length).to_vec()
    };
    Some((url, bytes))
}

fn schedule_history_save(delegate: &PageDelegate) {
    if known_safety(delegate, |s| s.private).unwrap_or(true) {
        return;
    }
    unsafe {
        let _: () = msg_send![
            objc2::class!(NSObject),
            cancelPreviousPerformRequestsWithTarget: delegate,
            selector: sel!(ardiaSaveHistory),
            object: None::<&AnyObject>
        ];
        let _: () = msg_send![
            delegate,
            performSelector: sel!(ardiaSaveHistory),
            withObject: None::<&AnyObject>,
            afterDelay: 2.5f64
        ];
    }
    if let Some(tab) = delegate.ivars().tab.borrow().clone() {
        SCHEDULED_HISTORY_SAVES.with(|saves| saves.borrow_mut().insert(key(delegate), tab));
    }
}

pub fn history_save_scheduled(tab: &TabId) -> bool {
    SCHEDULED_HISTORY_SAVES.with(|saves| saves.borrow().values().any(|scheduled| scheduled == tab))
}

fn run_scheduled_history_save(delegate: &PageDelegate) {
    SCHEDULED_HISTORY_SAVES.with(|saves| saves.borrow_mut().remove(&key(delegate)));
    save_history_now(delegate);
}

#[derive(Default)]
struct HistoryWrites {
    cleared_ranges: HashMap<PathBuf, Vec<(std::time::SystemTime, std::time::SystemTime)>>,
    generations: HashMap<PathBuf, u64>,
    written: HashMap<PathBuf, u64>,
    epochs: HashMap<PathBuf, Option<String>>,
    unmarked: HashSet<PathBuf>,
    next_ticket: u64,
}

fn history_writes() -> &'static SafetyMutex<HistoryWrites> {
    static WRITES: SafetyOnce<SafetyMutex<HistoryWrites>> = SafetyOnce::new();
    WRITES.get_or_init(|| SafetyMutex::new(HistoryWrites::default()))
}

struct HistorySave {
    file: PathBuf,
    folder: PathBuf,
    body: serde_json::Value,
    state: Vec<u8>,
    ticket: u64,
    generation: u64,
    epoch: Option<Option<String>>,
}

fn history_generation(folder: &std::path::Path) -> u64 {
    history_writes()
        .lock()
        .map(|w| w.generations.get(folder).copied().unwrap_or(0))
        .unwrap_or(0)
}

fn stamp_history(delegate: &PageDelegate) {
    let profile = delegate.ivars().profile.borrow().clone();
    let generation = history_folder(&profile)
        .map(|folder| history_generation(&folder))
        .unwrap_or(0);
    with_safety(delegate, |s| s.history_generation = generation);
}

fn cancel_history_save(delegate: &PageDelegate) {
    unsafe {
        let _: () = msg_send![
            objc2::class!(NSObject),
            cancelPreviousPerformRequestsWithTarget: delegate,
            selector: sel!(ardiaSaveHistory),
            object: None::<&AnyObject>
        ];
    }
    SCHEDULED_HISTORY_SAVES.with(|saves| saves.borrow_mut().remove(&key(delegate)));
}

fn clear_history(profile: &str, since_ms: Option<f64>, done: Box<dyn FnOnce(bool) + Send>) {
    let answer = ClearAnswer::new(done);
    let Some(folder) = history_folder(profile) else {
        answer.give(true);
        return;
    };
    let cutoff = match since_ms.filter(|ms| ms.is_finite() && *ms > 0.0) {
        None => None,
        Some(ms) => match std::time::Duration::try_from_secs_f64(ms / 1000.0)
            .ok()
            .and_then(|since| std::time::UNIX_EPOCH.checked_add(since))
        {
            Some(cutoff) => Some(cutoff),
            None => {
                answer.give(true);
                return;
            }
        },
    };
    let delegates: Vec<Retained<PageDelegate>> = PAGES.with(|pages| {
        pages
            .borrow()
            .values()
            .filter(|page| *page.delegate.ivars().profile.borrow() == profile)
            .map(|page| page.delegate.clone())
            .collect()
    });
    for delegate in &delegates {
        cancel_history_save(delegate);
    }
    {
        let _publishing = history_publishing();
        let Ok(mut writes) = history_writes().lock() else {
            return;
        };
        *writes.generations.entry(folder.clone()).or_insert(0) += 1;
        writes.written.retain(|file, _| !file.starts_with(&folder));
    }
    if let Some(cutoff) = cutoff {
        if let Ok(mut writes) = history_writes().lock() {
            writes
                .cleared_ranges
                .entry(folder.clone())
                .or_default()
                .push((cutoff, std::time::SystemTime::now()));
        }
        queue_history(HistoryJob::RemoveSince(folder.clone(), cutoff));
    } else {
        mark_history_cleared(&folder);
        queue_history(HistoryJob::Remove(folder.clone()));
    }
    if !queue_history(HistoryJob::Answer(folder, answer.clone())) {
        answer.give(false);
        return;
    }
    let late = answer.clone();
    if !crate::counted::schedule_under(
        "webkit-history-clear-deadline",
        HISTORY_CLEAR_ANSWER_DEADLINE,
        move || late.give(false),
    ) {
        answer.give(false);
    }
}

fn history_publishing() -> std::sync::MutexGuard<'static, ()> {
    static PUBLISHING: SafetyMutex<()> = SafetyMutex::new(());
    PUBLISHING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

const HISTORY_CLEAR_ANSWER_DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);

fn mark_history_cleared(folder: &std::path::Path) {
    let epoch = objc2_foundation::NSUUID::new().UUIDString().to_string();
    let marked = history_parent(folder, true).and_then(|place| {
        let (parent, name) =
            place.ok_or_else(|| std::io::Error::other("no tab history folder to mark"))?;
        trash_live_history(&parent, &name);
        parent.replace(&format!("{name}.cleared"), epoch.as_bytes())
    });
    if let Ok(mut writes) = history_writes().lock() {
        if marked.is_err() {
            writes.unmarked.insert(folder.to_path_buf());
        }
        writes.epochs.insert(folder.to_path_buf(), Some(epoch));
    }
    if marked.is_err() {
        ardia_telemetry::counts::count(HISTORY_CLEAR_MARKERS_FAILED);
        log::warn!(
            "[webkit] the tab history marker for a cleared profile couldn't be written, so its tab history isn't saved again this session"
        );
    }
}

fn save_history_now(delegate: &PageDelegate) {
    if let Some(save) = history_snapshot(delegate) {
        queue_history(HistoryJob::Write(save));
    }
}

fn save_history_sync(delegate: &PageDelegate) {
    cancel_history_save(delegate);
    save_history_now(delegate);
}

fn write_history(save: HistorySave) -> std::io::Result<()> {
    let HistorySave {
        file,
        folder,
        mut body,
        state,
        ticket,
        generation,
        epoch,
    } = save;
    let uncached = epoch.is_none()
        && history_writes()
            .lock()
            .is_ok_and(|w| !w.epochs.contains_key(&folder));
    let read = uncached.then(|| std::fs::read_to_string(history_marker(&folder, "cleared")).ok());
    #[cfg(test)]
    run_history_hook(&folder, HistoryHookPoint::MarkerRead);
    let epoch = {
        let Ok(mut writes) = history_writes().lock() else {
            return Ok(());
        };
        if writes.generations.get(&folder).copied().unwrap_or(0) != generation
            || writes.written.get(&file).is_some_and(|last| *last > ticket)
            || writes.unmarked.contains(&folder)
        {
            return Ok(());
        }
        writes.written.insert(file.clone(), ticket);
        match (epoch, read) {
            (Some(epoch), _) => epoch,
            (None, Some(read)) => writes.epochs.entry(folder.clone()).or_insert(read).clone(),
            (None, None) => writes.epochs.get(&folder).cloned().flatten(),
        }
    };
    #[cfg(test)]
    run_history_hook(&folder, HistoryHookPoint::Checked);
    if !state.is_empty() {
        use base64::Engine as _;
        body["state"] =
            serde_json::Value::String(base64::engine::general_purpose::STANDARD.encode(&state));
    }
    let folder = folder.as_path();
    let file = file.as_path();
    if history_marker(folder, "forgotten").exists() {
        return Ok(());
    }
    if let Some(epoch) = epoch {
        body["epoch"] = serde_json::Value::String(epoch);
    }
    let data = serde_json::to_vec(&body)?;
    if data.len() > 32 * 1024 * 1024 {
        return Ok(());
    }
    let _ = std::fs::create_dir_all(folder);
    let partial = file.with_extension("partial");
    let written = std::fs::write(&partial, data);
    let publishing = history_publishing();
    let current = history_writes()
        .lock()
        .is_ok_and(|w| w.generations.get(folder).copied().unwrap_or(0) == generation);
    if !current {
        drop(publishing);
        let _ = std::fs::remove_file(&partial);
        return Ok(());
    }
    written?;
    let published = std::fs::rename(&partial, file);
    drop(publishing);
    published
}

fn history_snapshot(delegate: &PageDelegate) -> Option<HistorySave> {
    let web = delegate.web()?;
    let tab = delegate.ivars().tab.borrow().clone()?;
    let (private, generation) = known_safety(delegate, |s| (s.private, s.history_generation))?;
    if private {
        return None;
    }
    let profile = delegate.ivars().profile.borrow().clone();
    let folder = history_folder(&profile)?;
    if generation != history_generation(&folder) {
        return None;
    }
    let (url, bytes) = live_history(&web)?;
    let file = folder.join(text::hex_upper(tab.as_str()));
    let body = serde_json::json!({
        "version": 1,
        "url": url,
    });
    let (ticket, epoch) = history_writes()
        .lock()
        .map(|mut w| {
            w.next_ticket += 1;
            (w.next_ticket, w.epochs.get(&folder).cloned())
        })
        .ok()?;
    Some(HistorySave {
        file,
        folder,
        body,
        state: bytes,
        ticket,
        generation,
        epoch,
    })
}

mod security {
    use std::ffi::c_void;

    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_foundation::NSString;
    use sha2::{Digest, Sha256};

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecTrustEvaluateWithError(trust: *const c_void, error: *mut *const c_void) -> bool;
        fn SecTrustCopyResult(trust: *const c_void) -> *const c_void;
        fn SecTrustGetCertificateCount(trust: *const c_void) -> isize;
        fn SecTrustGetCertificateAtIndex(trust: *const c_void, index: isize) -> *const c_void;
        fn SecCertificateCopyData(certificate: *const c_void) -> *const c_void;
        fn SecCertificateCopyValues(
            certificate: *const c_void,
            keys: *const c_void,
            error: *mut *const c_void,
        ) -> *const c_void;
        fn SecCertificateCopySerialNumberData(
            certificate: *const c_void,
            error: *mut *const c_void,
        ) -> *const c_void;
        pub fn SecTrustGetTypeID() -> usize;
        static kSecOIDX509V1SubjectName: *const c_void;
        static kSecOIDX509V1IssuerName: *const c_void;
        static kSecOIDX509V1ValidityNotBefore: *const c_void;
        static kSecOIDX509V1ValidityNotAfter: *const c_void;
        static kSecOIDCommonName: *const c_void;
        static kSecOIDOrganizationName: *const c_void;
        static kSecOIDOrganizationalUnitName: *const c_void;
        static kSecOIDCountryName: *const c_void;
        static kSecPropertyKeyValue: *const c_void;
        static kSecPropertyKeyLabel: *const c_void;
        static kSecTrustExtendedValidation: *const c_void;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        pub fn CFRetain(value: *const c_void) -> *const c_void;
        pub fn CFRelease(value: *const c_void);
        pub fn CFGetTypeID(value: *const c_void) -> usize;
        fn CFArrayCreate(
            allocator: *const c_void,
            values: *const *const c_void,
            count: isize,
            callbacks: *const c_void,
        ) -> *const c_void;
        static kCFTypeArrayCallBacks: c_void;
    }

    fn object<'a>(pointer: *const c_void) -> Option<&'a AnyObject> {
        unsafe { (pointer as *const AnyObject).as_ref() }
    }

    fn get(dict: &AnyObject, key: *const c_void) -> Option<&AnyObject> {
        let key = object(key)?;
        let value: *mut AnyObject = unsafe { msg_send![dict, objectForKey: key] };
        unsafe { value.as_ref() }
    }

    fn string_of(value: &AnyObject) -> Option<String> {
        let is_string: bool = unsafe { msg_send![value, isKindOfClass: objc2::class!(NSString)] };
        is_string.then(|| unsafe { &*(value as *const AnyObject as *const NSString) }.to_string())
    }

    fn array_items(value: &AnyObject) -> Vec<&AnyObject> {
        let is_array: bool = unsafe { msg_send![value, isKindOfClass: objc2::class!(NSArray)] };
        if !is_array {
            return Vec::new();
        }
        let count: usize = unsafe { msg_send![value, count] };
        (0..count)
            .filter_map(|i| {
                let item: *mut AnyObject = unsafe { msg_send![value, objectAtIndex: i] };
                unsafe { item.as_ref() }
            })
            .collect()
    }

    fn leaf(trust: usize) -> Option<*const c_void> {
        let trust = trust as *const c_void;
        if unsafe { SecTrustGetCertificateCount(trust) } < 1 {
            return None;
        }
        let leaf = unsafe { SecTrustGetCertificateAtIndex(trust, 0) };
        (!leaf.is_null()).then_some(leaf)
    }

    fn data_bytes(data: *const c_void) -> Option<Vec<u8>> {
        let value = object(data)?;
        let pointer: *const c_void = unsafe { msg_send![value, bytes] };
        let pointer = pointer.cast::<u8>();
        let length: usize = unsafe { msg_send![value, length] };
        (!pointer.is_null())
            .then(|| unsafe { std::slice::from_raw_parts(pointer, length) }.to_vec())
    }

    pub fn fingerprint(trust: usize) -> Option<String> {
        let leaf = leaf(trust)?;
        let data = unsafe { SecCertificateCopyData(leaf) };
        if data.is_null() {
            return None;
        }
        let bytes = data_bytes(data);
        unsafe { CFRelease(data) };
        let digest = Sha256::digest(bytes?);
        Some(
            digest
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(":"),
        )
    }

    pub fn evaluate(trust: usize) -> Vec<String> {
        let pointer = trust as *const c_void;
        let trusted = unsafe { SecTrustEvaluateWithError(pointer, std::ptr::null_mut()) };
        if trusted {
            return Vec::new();
        }
        let result = unsafe { SecTrustCopyResult(pointer) };
        let mut failing = Vec::new();
        if let Some(dict) = object(result) {
            let details: *mut AnyObject = unsafe {
                msg_send![dict, objectForKey: &*NSString::from_str("TrustResultDetails")]
            };
            if let Some(details) = unsafe { details.as_ref() } {
                for entry in array_items(details) {
                    let keys: Retained<AnyObject> = unsafe { msg_send![entry, allKeys] };
                    for key in array_items(&keys) {
                        let value: *mut AnyObject = unsafe { msg_send![entry, objectForKey: key] };
                        let Some(value) = (unsafe { value.as_ref() }) else {
                            continue;
                        };
                        let number: bool =
                            unsafe { msg_send![value, isKindOfClass: objc2::class!(NSNumber)] };
                        let truthy: bool = number && unsafe { msg_send![value, boolValue] };
                        if number
                            && !truthy
                            && let Some(name) = string_of(key)
                        {
                            failing.push(name);
                        }
                    }
                }
            }
        }
        if !result.is_null() {
            unsafe { CFRelease(result) };
        }
        crate::page_text::error_names(&failing, true)
    }

    pub fn extended_validation(trust: usize) -> bool {
        let result = unsafe { SecTrustCopyResult(trust as *const c_void) };
        let ev = object(result)
            .and_then(|dict| get(dict, unsafe { kSecTrustExtendedValidation }))
            .is_some_and(|v| unsafe { msg_send![v, boolValue] });
        if !result.is_null() {
            unsafe { CFRelease(result) };
        }
        ev
    }

    pub fn certificate_info(trust: usize) -> Option<serde_json::Value> {
        use serde_json::json;
        let leaf = leaf(trust)?;
        let count = unsafe { SecTrustGetCertificateCount(trust as *const c_void) };
        let keys_list = unsafe {
            [
                kSecOIDX509V1SubjectName,
                kSecOIDX509V1IssuerName,
                kSecOIDX509V1ValidityNotBefore,
                kSecOIDX509V1ValidityNotAfter,
            ]
        };
        let keys = unsafe {
            CFArrayCreate(
                std::ptr::null(),
                keys_list.as_ptr(),
                keys_list.len() as isize,
                &kCFTypeArrayCallBacks as *const c_void,
            )
        };
        let values = unsafe { SecCertificateCopyValues(leaf, keys, std::ptr::null_mut()) };
        if !keys.is_null() {
            unsafe { CFRelease(keys) };
        }
        let dict = object(values);
        let principal = |oid: *const c_void| {
            let entries: Vec<&AnyObject> = dict
                .and_then(|d| get(d, oid))
                .and_then(|section| get(section, unsafe { kSecPropertyKeyValue }))
                .map(array_items)
                .unwrap_or_default();
            let field = |name: *const c_void| -> Vec<String> {
                let wanted = object(name).and_then(string_of).unwrap_or_default();
                entries
                    .iter()
                    .filter(|entry| {
                        get(entry, unsafe { kSecPropertyKeyLabel })
                            .and_then(string_of)
                            .is_some_and(|label| label == wanted)
                    })
                    .filter_map(|entry| {
                        get(entry, unsafe { kSecPropertyKeyValue }).and_then(string_of)
                    })
                    .collect()
            };
            let common = field(unsafe { kSecOIDCommonName })
                .into_iter()
                .next()
                .unwrap_or_default();
            let organizations = field(unsafe { kSecOIDOrganizationName });
            let display = if common.is_empty() {
                organizations
                    .first()
                    .cloned()
                    .or_else(|| {
                        field(unsafe { kSecOIDOrganizationalUnitName })
                            .into_iter()
                            .next()
                    })
                    .unwrap_or_default()
            } else {
                common.clone()
            };
            json!({
                "commonName": common,
                "displayName": display,
                "organizations": organizations,
                "country": field(unsafe { kSecOIDCountryName }).into_iter().next().unwrap_or_default(),
            })
        };
        let date = |oid: *const c_void| -> f64 {
            dict.and_then(|d| get(d, oid))
                .and_then(|section| get(section, unsafe { kSecPropertyKeyValue }))
                .map(|v| {
                    let seconds: f64 = unsafe { msg_send![v, doubleValue] };
                    (seconds + 978_307_200.0) * 1000.0
                })
                .unwrap_or(0.0)
        };
        let mut info = json!({
            "subject": principal(unsafe { kSecOIDX509V1SubjectName }),
            "issuer": principal(unsafe { kSecOIDX509V1IssuerName }),
            "validFrom": date(unsafe { kSecOIDX509V1ValidityNotBefore }),
            "validUntil": date(unsafe { kSecOIDX509V1ValidityNotAfter }),
            "chainLength": count,
        });
        if !values.is_null() {
            unsafe { CFRelease(values) };
        }
        if let Some(print) = fingerprint(trust) {
            info["sha256"] = json!(print);
        }
        let serial = unsafe { SecCertificateCopySerialNumberData(leaf, std::ptr::null_mut()) };
        if !serial.is_null() {
            if let Some(bytes) = data_bytes(serial) {
                info["serialNumber"] = json!(
                    bytes
                        .iter()
                        .map(|b| format!("{b:02X}"))
                        .collect::<Vec<_>>()
                        .join(":")
                );
            }
            unsafe { CFRelease(serial) };
        }
        Some(info)
    }
}

#[cfg(test)]
mod history_tests {
    use super::*;

    #[test]
    fn a_history_write_leaves_the_bookkeeping_lock_free_while_it_writes() {
        use std::os::fd::AsRawFd as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("pSLOW");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("TAB");
        let partial = file.with_extension("partial");
        let fifo = std::ffi::CString::new(partial.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let mut reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&partial)
            .unwrap();
        let save = HistorySave {
            file,
            folder: folder.clone(),
            body: serde_json::json!({ "version": 1, "url": "https://slow.example" }),
            state: vec![7; 4 * 1024 * 1024],
            ticket: 1,
            generation: history_generation(&folder),
            epoch: None,
        };
        let writer = std::thread::spawn(move || write_history(save).is_ok());
        let waiting = || {
            let mut waiting: libc::c_int = 0;
            unsafe { libc::ioctl(reader.as_raw_fd(), libc::FIONREAD, &mut waiting) };
            waiting
        };
        let mid_write = (0..2000).any(|_| {
            let arrived = waiting() > 0;
            if !arrived {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            arrived
        });
        let free = mid_write
            && (0..100).any(|_| {
                let free = history_writes().try_lock().is_ok();
                if !free {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                free
            });
        let flags = unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_GETFL) };
        assert!(flags >= 0);
        assert_eq!(
            unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK) },
            0
        );
        let mut written = Vec::new();
        std::io::Read::read_to_end(&mut reader, &mut written).unwrap();
        assert!(mid_write, "the history write never reached the file");
        assert!(writer.join().unwrap());
        assert!(
            free,
            "navigation and tab close don't wait on a history write"
        );
        assert!(written.len() > 4 * 1024 * 1024);
    }

    #[test]
    fn a_clear_landing_while_an_uncached_write_reads_its_marker_drops_that_write() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("pRACE");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("TAB");
        let marker = history_marker(&folder, "cleared");
        std::fs::write(&marker, "before").unwrap();
        let save = HistorySave {
            file: file.clone(),
            folder: folder.clone(),
            body: serde_json::json!({ "version": 1, "url": "https://before-the-clear.example" }),
            state: b"private history".to_vec(),
            ticket: 1,
            generation: history_generation(&folder),
            epoch: None,
        };
        let clearing = folder.clone();
        hook_history(&folder, HistoryHookPoint::MarkerRead, move || {
            {
                let mut writes = history_writes().lock().unwrap();
                *writes.generations.entry(clearing.clone()).or_insert(0) += 1;
                writes.epochs.insert(clearing.clone(), Some("after".into()));
            }
            std::fs::write(history_marker(&clearing, "cleared"), "after").unwrap();
        });
        write_history(save).unwrap();
        unhook_history(&folder);
        assert!(
            !file.exists(),
            "a snapshot from before the clear was written after it"
        );
        assert_eq!(
            history_writes()
                .lock()
                .unwrap()
                .epochs
                .get(&folder)
                .cloned()
                .flatten(),
            Some("after".to_owned()),
            "the clear's epoch was replaced by the marker the stale write read"
        );
    }

    #[test]
    fn a_snapshot_taken_before_a_clear_never_carries_the_new_clear_marker() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("pSTALE");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("TAB");
        let marker = history_marker(&folder, "cleared");
        std::fs::write(&marker, "before").unwrap();
        let save = HistorySave {
            file: file.clone(),
            folder: folder.clone(),
            body: serde_json::json!({ "version": 1, "url": "https://stale.example" }),
            state: Vec::new(),
            ticket: 1,
            generation: history_generation(&folder),
            epoch: Some(Some("before".into())),
        };
        std::fs::write(&marker, "after the clear").unwrap();
        write_history(save).unwrap();
        let written: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(written["epoch"], "before");
        assert_ne!(
            written["epoch"].as_str(),
            std::fs::read_to_string(&marker).ok().as_deref()
        );
    }

    #[test]
    fn a_clear_removes_history_written_before_it_once_the_queue_drains() {
        own_history_queue();
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("pQUEUED");
        let file = folder.join("TAB");
        let generation = history_generation(&folder);
        let save = |ticket: u64, generation: u64| HistorySave {
            file: file.clone(),
            folder: folder.clone(),
            body: serde_json::json!({ "version": 1, "url": "https://queued.example" }),
            state: Vec::new(),
            ticket,
            generation,
            epoch: None,
        };
        queue_history(HistoryJob::Write(save(1, generation)));
        if let Ok(mut writes) = history_writes().lock() {
            *writes.generations.entry(folder.clone()).or_insert(0) += 1;
        }
        queue_history(HistoryJob::Remove(folder.clone()));
        queue_history(HistoryJob::Write(save(2, generation)));
        let (done, finished) = std::sync::mpsc::channel();
        queue_history(HistoryJob::Flush(done));
        assert!(
            finished
                .recv_timeout(std::time::Duration::from_secs(5))
                .is_ok()
        );
        assert!(!file.exists());
    }

    #[test]
    fn the_newest_history_save_wins_and_a_clear_stops_older_ones() {
        let dir = std::env::temp_dir().join(format!("ardia-history-{}", std::process::id()));
        let folder = dir.join("pHISTORY");
        let file = folder.join("TAB");
        let save = |ticket: u64, generation: u64, url: &str| HistorySave {
            file: file.clone(),
            folder: folder.clone(),
            body: serde_json::json!({ "version": 1, "url": url }),
            state: Vec::new(),
            ticket,
            generation,
            epoch: None,
        };
        let read = || {
            std::fs::read(&file)
                .ok()
                .and_then(|d| serde_json::from_slice::<serde_json::Value>(&d).ok())
                .and_then(|v| v["url"].as_str().map(str::to_owned))
        };
        let generation = history_generation(&folder);
        write_history(save(2, generation, "newer")).unwrap();
        write_history(save(1, generation, "older")).unwrap();
        assert_eq!(read().as_deref(), Some("newer"));
        if let Ok(mut writes) = history_writes().lock() {
            *writes.generations.entry(folder.clone()).or_insert(0) += 1;
        }
        write_history(save(3, generation, "before the clear")).unwrap();
        assert_eq!(read().as_deref(), Some("newer"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn own_history_queue() {
        OWN_HISTORY_QUEUE.with(|own| own.set(Some(Box::leak(Box::default()))));
    }

    fn snapshot(folder: &std::path::Path, url: &str) -> HistorySave {
        HistorySave {
            file: folder.join("TAB"),
            folder: folder.to_path_buf(),
            body: serde_json::json!({ "version": 1, "url": url }),
            state: b"private history".to_vec(),
            ticket: 1,
            generation: history_generation(folder),
            epoch: None,
        }
    }

    fn clear_default(since_ms: Option<f64>) -> std::sync::mpsc::Receiver<bool> {
        let (answered, answer) = std::sync::mpsc::channel();
        clear_history(
            "Default",
            since_ms,
            Box::new(move |ok| {
                let _ = answered.send(ok);
            }),
        );
        answer
    }

    struct Writable(PathBuf);

    impl Drop for Writable {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
        }
    }

    fn lock_down(dir: &std::path::Path) -> Writable {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        Writable(dir.to_path_buf())
    }

    #[test]
    fn a_pending_write_never_outlives_a_clear_while_the_history_worker_is_down() {
        own_history_queue();
        let dir = tempfile::tempdir().unwrap();
        set_history_dir(Some(dir.path().to_path_buf()));
        let folder = history_folder("Default").unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("OLD"), "history from before the clear").unwrap();
        let file = folder.join("TAB");
        let (reached, at_write) = std::sync::mpsc::channel();
        let removed = folder.clone();
        hook_history(&folder, HistoryHookPoint::Checked, move || {
            let _ = reached.send(());
            let give_up = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while removed.exists() && std::time::Instant::now() < give_up {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        });
        refuse_history_worker(true);
        queue_history(HistoryJob::Write(snapshot(
            &folder,
            "https://private.example",
        )));
        let wrote_early = at_write
            .recv_timeout(std::time::Duration::from_millis(500))
            .is_ok();
        clear_default(None);
        let saved_while_down =
            history_saved_by(std::time::Instant::now() + std::time::Duration::from_millis(100));
        refuse_history_worker(false);
        let saved_after_recovery =
            history_saved_by(std::time::Instant::now() + std::time::Duration::from_secs(5));
        if wrote_early {
            let give_up = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while !file.exists() && std::time::Instant::now() < give_up {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        unhook_history(&folder);
        set_history_dir(None);
        assert!(
            !file.exists(),
            "a write queued before the clear brought cleared history back"
        );
        assert!(!folder.join("OLD").exists());
        assert!(
            !saved_while_down.finished,
            "the drain passed while nothing could write history"
        );
        assert!(
            saved_after_recovery.succeeded,
            "the queue didn't recover once the worker could start"
        );
    }

    #[test]
    fn a_failed_clear_is_reported_by_every_drain_until_that_folder_is_removed() {
        own_history_queue();
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("WebKit Tab History");
        let folder = parent.join("pSTUCK");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("TAB"), "cleared history").unwrap();
        let soon = || std::time::Instant::now() + std::time::Duration::from_secs(5);
        let locked = lock_down(&parent);
        queue_history(HistoryJob::Remove(folder.clone()));
        let after_failed_clear = history_saved_by(soon());
        capture_history();
        let after_next_capture = history_saved_by(soon());
        drop(locked);
        queue_history(HistoryJob::Remove(folder.clone()));
        let after_cleanup = history_saved_by(soon());
        assert!(after_failed_clear.finished && !after_failed_clear.succeeded);
        assert!(
            after_next_capture.finished && !after_next_capture.succeeded,
            "the next capture forgot the clear that left history on disk"
        );
        assert!(
            after_cleanup.succeeded,
            "a cleanup that removed the folder still failed the drain"
        );
        assert!(!folder.exists());
    }

    #[test]
    fn a_failed_snapshot_write_fails_only_the_drain_it_belongs_to() {
        own_history_queue();
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("pBLOCKED");
        std::fs::create_dir_all(folder.join("TAB.partial")).unwrap();
        let soon = || std::time::Instant::now() + std::time::Duration::from_secs(5);
        queue_history(HistoryJob::Write(snapshot(
            &folder,
            "https://blocked.example",
        )));
        let after_failed_write = history_saved_by(soon());
        capture_history();
        let after_next_capture = history_saved_by(soon());
        assert!(
            after_failed_write.finished && !after_failed_write.succeeded,
            "a snapshot that couldn't be written passed the drain"
        );
        assert!(
            after_next_capture.succeeded,
            "an earlier drain's failed snapshot failed this one"
        );
    }

    #[test]
    fn a_clear_whose_removal_fails_still_keeps_pre_clear_history_from_coming_back() {
        own_history_queue();
        let dir = tempfile::tempdir().unwrap();
        set_history_dir(Some(dir.path().to_path_buf()));
        let folder = history_folder("Default").unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        let tab = folder.join("TAB");
        std::fs::write(
            &tab,
            r#"{"version":1,"url":"https://before-the-clear.example","state":""}"#,
        )
        .unwrap();
        let soon = || std::time::Instant::now() + std::time::Duration::from_secs(5);
        let settled = {
            let _locked = lock_down(&folder);
            clear_default(None);
            history_saved_by(soon())
        };
        set_history_dir(None);
        assert!(
            settled.finished,
            "a clear whose removal failed kept the quit's drain from finishing"
        );
        assert!(!settled.succeeded, "the failed removal wasn't reported");
        if let Ok(bytes) = std::fs::read(&tab) {
            let left: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert!(
                !restorable_snapshot(&folder, &left),
                "history from before the clear could be restored"
            );
        }
        let tabs = folder.parent().unwrap().to_path_buf();
        unlock_trash(&tabs);
        queue_history(HistoryJob::EmptyTrash(tabs));
        queue_history(HistoryJob::Remove(folder));
        assert!(history_saved_by(soon()).succeeded);
    }

    #[test]
    fn launch_cleanup_never_follows_a_linked_history_folder() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let outside = elsewhere
            .path()
            .join("p41.trash-0F6A3C2E-9B1D-4E7A-8C55-1D2E3F4A5B6C");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("keep"), "not this profile's history").unwrap();
        let tabs = dir.path().join("WebKit Tab History");
        std::os::unix::fs::symlink(elsewhere.path(), &tabs).unwrap();
        assert!(
            empty_history_trash(&tabs).is_err(),
            "a linked history folder is refused"
        );
        assert!(
            outside.join("keep").exists(),
            "launch cleanup followed a link out of the history folder"
        );
    }

    #[test]
    fn only_names_a_clear_made_count_as_trash() {
        assert!(is_trash_name(
            "p44656661756C74.trash-0F6A3C2E-9B1D-4E7A-8C55-1D2E3F4A5B6C"
        ));
        for other in [
            "backup.trash-notes",
            "p44656661756C74.trash-",
            "pXYZ.trash-0F6A3C2E-9B1D-4E7A-8C55-1D2E3F4A5B6C",
            "p44656661756C74.cleared",
            "p44656661756C74",
        ] {
            assert!(!is_trash_name(other), "{other}");
        }
    }

    fn trash_in(tabs: &std::path::Path) -> Vec<PathBuf> {
        std::fs::read_dir(tabs)
            .map(|names| {
                names
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| path.to_string_lossy().contains(TRASH_MARK))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn unlock_trash(tabs: &std::path::Path) {
        use std::os::unix::fs::PermissionsExt as _;
        for trash in trash_in(tabs) {
            let _ = std::fs::set_permissions(&trash, std::fs::Permissions::from_mode(0o755));
        }
    }

    fn saved(folder: &std::path::Path, name: &str, epoch: Option<&str>) -> PathBuf {
        let mut body = serde_json::json!({"version": 1, "url": format!("https://{name}.example"), "state": ""});
        if let Some(epoch) = epoch {
            body["epoch"] = serde_json::json!(epoch);
        }
        let file = folder.join(name);
        std::fs::write(&file, body.to_string()).unwrap();
        file
    }

    #[test]
    fn a_clear_that_cant_empty_its_history_moves_it_out_of_reach_and_launch_empties_it() {
        own_history_queue();
        let dir = tempfile::tempdir().unwrap();
        set_history_dir(Some(dir.path().to_path_buf()));
        let folder = history_folder("Default").unwrap();
        let tabs = folder.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&folder).unwrap();
        saved(&folder, "BEFORE", None);
        let soon = || std::time::Instant::now() + std::time::Duration::from_secs(5);
        let settled = {
            let _locked = lock_down(&folder);
            clear_default(None);
            history_saved_by(soon())
        };
        assert!(!settled.succeeded, "history still on disk is reported");
        assert!(
            !folder.join("BEFORE").exists(),
            "history from before the clear stayed where restore reads"
        );
        let trash = trash_in(&tabs);
        assert_eq!(
            trash.len(),
            1,
            "the cleared history waits in one trash folder"
        );
        assert!(trash[0].join("BEFORE").exists());
        queue_history(HistoryJob::Write(snapshot(
            &folder,
            "https://after-the-clear.example",
        )));
        assert!(
            !history_saved_by(soon()).succeeded,
            "the drain keeps reporting the history still on disk"
        );
        assert!(
            folder.join("TAB").exists(),
            "history after the clear is saved"
        );
        unlock_trash(&tabs);
        let lookalike = tabs.join("backup.trash-notes");
        std::fs::create_dir_all(&lookalike).unwrap();
        std::fs::write(lookalike.join("keep"), "not tab history").unwrap();
        set_history_dir(Some(dir.path().to_path_buf()));
        assert!(
            history_saved_by(soon()).succeeded,
            "emptying the trash at launch clears the report"
        );
        assert!(
            lookalike.join("keep").exists(),
            "launch removed something that isn't trash"
        );
        std::fs::remove_dir_all(&lookalike).unwrap();
        set_history_dir(None);
        assert!(
            trash_in(&tabs).is_empty(),
            "the cleared history was left on disk"
        );
        assert!(
            folder.join("TAB").exists(),
            "history saved after the clear was removed"
        );
        queue_history(HistoryJob::Remove(folder));
        assert!(history_saved_by(soon()).succeeded);
    }

    #[test]
    fn a_clear_whose_marker_cant_be_written_saves_no_more_history_this_session() {
        own_history_queue();
        let dir = tempfile::tempdir().unwrap();
        set_history_dir(Some(dir.path().to_path_buf()));
        let folder = history_folder("Default").unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        saved(&folder, "BEFORE", None);
        let soon = || std::time::Instant::now() + std::time::Duration::from_secs(5);
        let (drained, answered) = {
            let _tabs = lock_down(folder.parent().unwrap());
            let _own = lock_down(&folder);
            let answer = clear_default(None);
            let drained = history_saved_by(soon());
            (
                drained,
                answer.recv_timeout(std::time::Duration::from_secs(5)),
            )
        };
        assert!(
            drained.finished && !drained.succeeded,
            "the history left on disk wasn't reported"
        );
        assert_eq!(
            answered,
            Ok(false),
            "a clear that couldn't move, remove or mark its history reported success"
        );
        assert!(!history_marker(&folder, "cleared").exists());
        std::fs::create_dir_all(&folder).unwrap();
        queue_history(HistoryJob::Write(snapshot(
            &folder,
            "https://after-a-failed-marker.example",
        )));
        let _ = history_saved_by(soon());
        set_history_dir(None);
        assert!(
            !folder.join("TAB").exists(),
            "history was saved without a clear marker to tell it from history before the clear"
        );
        queue_history(HistoryJob::Remove(folder));
        assert!(history_saved_by(soon()).succeeded);
    }

    #[test]
    fn a_history_test_hook_fires_only_for_its_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        let hooked = dir.path().join("pHOOKED");
        let other = dir.path().join("pOTHER");
        std::fs::create_dir_all(&hooked).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let fired = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = std::sync::Arc::clone(&fired);
        hook_history(&hooked, HistoryHookPoint::MarkerRead, move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        write_history(snapshot(&other, "https://other.example")).unwrap();
        let after_other = fired.load(std::sync::atomic::Ordering::SeqCst);
        write_history(snapshot(&hooked, "https://hooked.example")).unwrap();
        let after_own = fired.load(std::sync::atomic::Ordering::SeqCst);
        unhook_history(&hooked);
        assert_eq!(after_other, 0, "another folder's write tripped the hook");
        assert_eq!(after_own, 1);
    }

    fn snapshot_file(path: &std::path::Path, url: &str, epoch: Option<&str>) {
        let mut body = serde_json::json!({ "version": 1, "url": url, "state": "AAAA" });
        if let Some(epoch) = epoch {
            body["epoch"] = serde_json::Value::String(epoch.to_owned());
        }
        std::fs::write(path, serde_json::to_vec(&body).unwrap()).unwrap();
    }

    fn written_at(path: &std::path::Path, at: std::time::SystemTime) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(at)
            .unwrap();
    }

    #[test]
    fn a_time_limited_clear_keeps_tab_history_saved_before_its_cutoff() {
        own_history_queue();
        let dir = tempfile::tempdir().unwrap();
        set_history_dir(Some(dir.path().to_path_buf()));
        let folder = history_folder("Default").unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        let now = std::time::SystemTime::now();
        let older = folder.join("OLDER");
        snapshot_file(&older, "https://older.example", None);
        written_at(&older, now - std::time::Duration::from_secs(2 * 3600));
        let newer = folder.join("NEWER");
        snapshot_file(&newer, "https://newer.example", None);
        let cutoff = now - std::time::Duration::from_secs(3600);
        let cutoff_ms = cutoff
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
            * 1000.0;
        clear_default(Some(cutoff_ms));
        let drained =
            history_saved_by(std::time::Instant::now() + std::time::Duration::from_secs(5));
        set_history_dir(None);
        assert!(drained.succeeded);
        assert!(
            !newer.exists(),
            "a snapshot saved inside the cleared range is removed"
        );
        assert!(older.exists(), "a snapshot saved before the cutoff is kept");
        let kept: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&older).unwrap()).unwrap();
        assert!(
            restorable_snapshot(&folder, &kept),
            "a kept snapshot still restores after the clear"
        );
    }

    #[test]
    fn a_time_limited_clear_that_cant_empty_its_trash_is_finished_at_launch() {
        own_history_queue();
        let dir = tempfile::tempdir().unwrap();
        set_history_dir(Some(dir.path().to_path_buf()));
        let folder = history_folder("Default").unwrap();
        let tabs = folder.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&folder).unwrap();
        let now = std::time::SystemTime::now();
        let older = folder.join("OLDER");
        snapshot_file(&older, "https://older.example", None);
        written_at(&older, now - std::time::Duration::from_secs(2 * 3600));
        let newer = folder.join("NEWER");
        snapshot_file(&newer, "https://newer.example", None);
        let cutoff_ms = (now - std::time::Duration::from_secs(3600))
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
            * 1000.0;
        let locking = tabs.clone();
        hook_history(&folder, HistoryHookPoint::Trashed, move || {
            use std::os::unix::fs::PermissionsExt as _;
            for trash in trash_in(&locking) {
                let _ = std::fs::set_permissions(&trash, std::fs::Permissions::from_mode(0o555));
            }
        });
        let soon = || std::time::Instant::now() + std::time::Duration::from_secs(5);
        let answer = clear_default(Some(cutoff_ms));
        let drained = history_saved_by(soon());
        unhook_history(&folder);
        let answered = answer.recv_timeout(std::time::Duration::from_secs(5));
        let trash = trash_in(&tabs);
        let waiting = trash.len() == 1 && trash[0].join("NEWER").exists();
        let newer_live = newer.exists();
        unlock_trash(&tabs);
        set_history_dir(Some(dir.path().to_path_buf()));
        let relaunched = history_saved_by(soon());
        let trash_left = trash_in(&tabs);
        set_history_dir(None);
        assert!(!drained.succeeded, "history still in trash is reported");
        assert_eq!(
            answered,
            Ok(true),
            "history moved out of reach counts as cleared"
        );
        assert!(
            !newer_live,
            "a snapshot inside the cleared range stayed where restore reads"
        );
        assert!(waiting, "the cleared snapshot waits in one trash folder");
        assert!(relaunched.succeeded, "launch didn't finish the clear");
        assert!(trash_left.is_empty(), "the cleared range was left on disk");
        assert!(older.exists(), "a snapshot saved before the cutoff is kept");
    }

    #[test]
    fn a_clear_cut_off_before_its_removal_runs_leaves_nothing_where_restore_reads() {
        own_history_queue();
        let dir = tempfile::tempdir().unwrap();
        let soon = || std::time::Instant::now() + std::time::Duration::from_secs(5);
        set_history_dir(Some(dir.path().to_path_buf()));
        assert!(history_saved_by(soon()).succeeded);
        let folder = history_folder("Default").unwrap();
        let tabs = folder.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&folder).unwrap();
        saved(&folder, "BEFORE", None);
        refuse_history_worker(true);
        let answer = clear_default(None);
        let answered_while_down = answer.recv_timeout(std::time::Duration::from_millis(500));
        let live_left = folder.join("BEFORE").exists();
        let trashed = trash_in(&tabs).len();
        refuse_history_worker(false);
        set_history_dir(Some(dir.path().to_path_buf()));
        let relaunched = history_saved_by(soon());
        let trash_left = trash_in(&tabs);
        set_history_dir(None);
        assert_eq!(
            answered_while_down,
            Ok(false),
            "a clear the history worker couldn't take never answered, or answered success"
        );
        assert!(
            !live_left,
            "history from before the clear stayed where restore reads until its removal ran"
        );
        assert_eq!(trashed, 1, "the cleared history waits in one trash folder");
        assert!(relaunched.succeeded);
        assert!(
            trash_left.is_empty(),
            "launch left the cleared history on disk"
        );
    }

    #[test]
    fn a_write_checked_before_a_clear_never_lands_in_the_live_folder_after_it() {
        own_history_queue();
        let dir = tempfile::tempdir().unwrap();
        let soon = || std::time::Instant::now() + std::time::Duration::from_secs(5);
        set_history_dir(Some(dir.path().to_path_buf()));
        assert!(history_saved_by(soon()).succeeded);
        let folder = history_folder("Default").unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        refuse_history_worker(true);
        hook_history(&folder, HistoryHookPoint::Checked, || {
            clear_default(None);
        });
        let wrote = write_history(snapshot(&folder, "https://before-the-clear.example"));
        unhook_history(&folder);
        let landed = folder.join("TAB").exists() || folder.join("TAB.partial").exists();
        refuse_history_worker(false);
        set_history_dir(Some(dir.path().to_path_buf()));
        let relaunched = history_saved_by(soon());
        set_history_dir(None);
        assert!(wrote.is_ok());
        assert!(
            !landed,
            "a write that passed its check before the clear recreated the live history after it"
        );
        assert!(relaunched.succeeded);
    }

    #[test]
    fn tab_history_a_waiting_clear_will_remove_is_never_read() {
        own_history_queue();
        let dir = tempfile::tempdir().unwrap();
        set_history_dir(Some(dir.path().to_path_buf()));
        let folder = history_folder("Default").unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        let now = std::time::SystemTime::now();
        let (older, newer) = (TabId::new("older"), TabId::new("newer"));
        let file = |tab: &TabId| folder.join(text::hex_upper(tab.as_str()));
        snapshot_file(&file(&older), "https://older.example", None);
        written_at(
            &file(&older),
            now - std::time::Duration::from_secs(2 * 3600),
        );
        snapshot_file(&file(&newer), "https://newer.example", None);
        let cutoff_ms = (now - std::time::Duration::from_secs(3600))
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
            * 1000.0;
        refuse_history_worker(true);
        clear_default(Some(cutoff_ms));
        let inside_while_waiting = saved_history(&folder, &newer);
        let before_while_waiting = saved_history(&folder, &older);
        refuse_history_worker(false);
        let drained =
            history_saved_by(std::time::Instant::now() + std::time::Duration::from_secs(5));
        snapshot_file(&file(&newer), "https://after-the-clear.example", None);
        let saved_after = saved_history(&folder, &newer);
        set_history_dir(None);
        assert!(drained.succeeded);
        assert!(
            inside_while_waiting.is_none(),
            "history the waiting clear will remove isn't read"
        );
        assert!(
            before_while_waiting.is_some(),
            "history saved before the cutoff still is"
        );
        assert!(
            saved_after.is_some(),
            "history saved after the clear is read again"
        );
    }

    #[test]
    fn a_clear_never_follows_a_linked_history_folder() {
        own_history_queue();
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let soon = || std::time::Instant::now() + std::time::Duration::from_secs(5);
        set_history_dir(Some(dir.path().to_path_buf()));
        assert!(history_saved_by(soon()).succeeded);
        let folder = history_folder("Default").unwrap();
        let name = folder.file_name().unwrap().to_owned();
        let target = elsewhere.path().join(&name);
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("VICTIM"), "not Ardia's").unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), folder.parent().unwrap()).unwrap();
        clear_default(None);
        history_saved_by(soon());
        let linked_root_kept = target.join("VICTIM").exists();
        let marker_outside = std::fs::read_dir(elsewhere.path())
            .unwrap()
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().ends_with(".cleared"));
        std::fs::remove_file(folder.parent().unwrap()).unwrap();
        std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, &folder).unwrap();
        clear_default(None);
        assert!(history_saved_by(soon()).succeeded);
        let linked_folder_kept = target.join("VICTIM").exists();
        set_history_dir(None);
        assert!(
            linked_root_kept,
            "a clear followed a linked history root and removed another folder's files"
        );
        assert!(!marker_outside, "a clear wrote its marker through a link");
        assert!(
            linked_folder_kept,
            "a clear followed a linked profile history folder"
        );
    }
}

#[cfg(test)]
mod response_tests {
    use super::*;
    use objc2_web_kit::WKNavigationResponsePolicy as Policy;

    struct Response {
        main: bool,
        can_show: bool,
        inner: Option<Retained<NSURLResponse>>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "ArdiaTestNavigationResponse"]
        #[ivars = Response]
        struct Navigation;

        impl Navigation {
            #[unsafe(method(isForMainFrame))]
            fn main(&self) -> Bool {
                Bool::new(self.ivars().main)
            }

            #[unsafe(method(canShowMIMEType))]
            fn can_show(&self) -> Bool {
                Bool::new(self.ivars().can_show)
            }

            #[unsafe(method_id(response))]
            fn response(&self) -> Option<Retained<NSURLResponse>> {
                self.ivars().inner.clone()
            }
        }
    );

    fn decide(main: bool, can_show: bool, inner: Option<Retained<NSURLResponse>>) -> Policy {
        let is_http = inner
            .as_deref()
            .is_some_and(|r| r.downcast_ref::<NSHTTPURLResponse>().is_some());
        let allocated = Navigation::alloc().set_ivars(Response {
            main,
            can_show,
            inner,
        });
        let navigation: Retained<Navigation> = unsafe { msg_send![super(allocated), init] };
        let mut noted = None;
        let policy = response_policy(&navigation, |hsts| noted = Some(hsts));
        let expected = is_http.then(|| ("example.com".to_string(), "max-age=60".to_string()));
        assert_eq!(noted, main.then_some(expected));
        policy
    }

    #[test]
    fn a_missing_url_response_cancels_navigation_even_for_unsupported_content() {
        assert_eq!(decide(true, true, None), Policy::Cancel);
        assert_eq!(decide(false, false, None), Policy::Cancel);
    }

    #[test]
    fn a_present_response_keeps_the_download_and_display_policies() {
        let url = NSURL::URLWithString(&ns("https://example.com/")).unwrap();
        let response = |disposition| {
            let headers = NSDictionary::from_retained_objects(
                &[
                    &*ns("Content-Disposition"),
                    &*ns("Strict-Transport-Security"),
                ],
                &[ns(disposition), ns("max-age=60")],
            );
            NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
                NSHTTPURLResponse::alloc(),
                &url,
                200,
                None,
                Some(&headers),
            )
            .map(Retained::into_super)
        };
        assert_eq!(decide(true, true, response("inline")), Policy::Allow);
        assert_eq!(decide(true, false, response("inline")), Policy::Download);
        assert_eq!(decide(true, true, response("attachment")), Policy::Download);
        assert_eq!(decide(false, true, response("attachment")), Policy::Allow);
        let plain = NSURLResponse::initWithURL_MIMEType_expectedContentLength_textEncodingName(
            NSURLResponse::alloc(),
            &url,
            Some(&ns("text/html")),
            0,
            None,
        );
        assert_eq!(decide(true, true, Some(plain)), Policy::Allow);
    }
}

#[cfg(test)]
mod challenge_tests {
    use super::*;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize)
        -> *const c_void;
        fn CFGetRetainCount(value: *const c_void) -> isize;
    }

    struct Watched(*const c_void);

    impl Watched {
        fn new() -> Self {
            Self(unsafe { CFDataCreate(std::ptr::null(), [7u8].as_ptr(), 1) })
        }

        fn held(&self) -> HeldTrust {
            unsafe { HeldTrust::adopt(security::CFRetain(self.0)) }
        }

        fn extra_holds(&self) -> isize {
            unsafe { CFGetRetainCount(self.0) - 1 }
        }
    }

    impl Drop for Watched {
        fn drop(&mut self) {
            unsafe { security::CFRelease(self.0) };
        }
    }

    type Replies = Rc<RefCell<Vec<Option<usize>>>>;

    fn recorded() -> (Replies, ChallengeAnswer) {
        let replies: Replies = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&replies);
        let answer = ChallengeAnswer::new(None, move |reply: Option<HeldTrust>| {
            seen.borrow_mut()
                .push(reply.as_ref().map(HeldTrust::address));
        });
        (replies, answer)
    }

    fn inline(work: MainJob) -> std::io::Result<()> {
        work();
        Ok(())
    }

    #[test]
    fn a_trust_check_that_cannot_start_answers_with_default_handling_and_releases_the_trust() {
        let watched = Watched::new();
        let (replies, answer) = recorded();
        check_challenge_off_main(
            answer,
            watched.held(),
            |_| vec!["expired".into()],
            |_| true,
            |work| {
                drop(work);
                Err(std::io::Error::other("no threads left"))
            },
            |job: MainJob| job(),
        );
        assert_eq!(*replies.borrow(), vec![None]);
        assert_eq!(watched.extra_holds(), 0, "the trust is released");
    }

    #[test]
    fn a_trust_result_that_never_reaches_the_main_thread_is_answered_when_the_pump_closes() {
        let watched = Watched::new();
        let (replies, answer) = recorded();
        check_challenge_off_main(
            answer,
            watched.held(),
            |_| vec!["expired".into()],
            |_| true,
            inline,
            drop,
        );
        assert_eq!(
            watched.extra_holds(),
            0,
            "the dropped job released the trust"
        );
        assert!(
            replies.borrow().is_empty(),
            "the handler stays on the main thread, parked, instead of going with the job"
        );
        answer_parked_challenges();
        assert_eq!(*replies.borrow(), vec![None]);
        answer_parked_challenges();
        assert_eq!(replies.borrow().len(), 1, "it is answered once");
    }

    #[test]
    fn an_allowed_trust_replies_with_that_trust_and_releases_it_after() {
        let watched = Watched::new();
        let (replies, answer) = recorded();
        let checked = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&checked);
        check_challenge_off_main(
            answer,
            watched.held(),
            |_| vec!["self-signed".into()],
            move |errors| {
                seen.fetch_add(errors.len(), Ordering::SeqCst);
                true
            },
            inline,
            |job: MainJob| job(),
        );
        assert_eq!(checked.load(Ordering::SeqCst), 1);
        assert_eq!(*replies.borrow(), vec![Some(watched.0 as usize)]);
        assert_eq!(watched.extra_holds(), 0);
        answer_parked_challenges();
        assert_eq!(replies.borrow().len(), 1);
    }

    #[test]
    fn a_refused_trust_replies_with_default_handling() {
        let watched = Watched::new();
        let (replies, answer) = recorded();
        check_challenge_off_main(
            answer,
            watched.held(),
            |_| Vec::new(),
            |errors| !errors.is_empty(),
            inline,
            |job: MainJob| job(),
        );
        assert_eq!(*replies.borrow(), vec![None]);
        assert_eq!(watched.extra_holds(), 0);
    }

    #[test]
    fn a_closed_pump_slot_hands_back_its_pump_and_never_opens_again() {
        let pump = Arc::new(());
        let mut slot = PumpSlot::new();
        assert!(slot.open_with(|| Arc::clone(&pump)));
        assert!(slot.open_with(|| unreachable!("an open slot keeps its pump")));
        assert_eq!(Arc::strong_count(&pump), 2);
        drop(slot.close());
        assert_eq!(Arc::strong_count(&pump), 1, "closing lets the pump go");
        assert!(!slot.open_with(|| Arc::clone(&pump)));
        assert!(slot.current().is_none());
        assert_eq!(Arc::strong_count(&pump), 1);
    }

    #[test]
    fn a_job_sent_with_no_pump_is_dropped_and_lets_its_trust_go() {
        let watched = Watched::new();
        let trust = watched.held();
        let ran = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&ran);
        on_main(Box::new(move || {
            let _ = trust.address();
            counted.fetch_add(1, Ordering::SeqCst);
        }));
        assert_eq!(ran.load(Ordering::SeqCst), 0);
        assert_eq!(watched.extra_holds(), 0);
    }

    #[test]
    fn a_page_forgets_only_its_own_app_link_asks() {
        let tab = TabId::new("wk-replacement-delegate-tab");
        let ask = |id: &str, from: Option<TabId>, delegate: usize| {
            store_pending_external(
                id.to_owned(),
                PendingExternal {
                    url: "zoommtg://zoom.us/join".to_owned(),
                    rememberable: None,
                    from,
                    delegate,
                },
            );
        };
        ask("wk-external-test-left", Some(tab.clone()), 0x7001);
        ask("wk-external-test-unbound", None, 0x7001);
        ask("wk-external-test-replacement", Some(tab), 0x7002);
        forget_external_asks_for_delegate_key(0x7001);
        let pending = |id: &str| PENDING_EXTERNAL.with(|p| p.borrow().contains_key(id));
        assert!(!pending("wk-external-test-left"));
        assert!(!pending("wk-external-test-unbound"));
        assert!(pending("wk-external-test-replacement"));
        PENDING_EXTERNAL.with(|p| p.borrow_mut().remove("wk-external-test-replacement"));
    }

    #[test]
    fn draining_webkit_state_off_the_main_thread_leaves_it_untouched() {
        std::thread::spawn(|| {
            let tab = TabId::new("drain-off-main");
            let shown = Rc::new(std::cell::Cell::new(-1));
            let answer = shown.clone();
            assert!(
                crate::permissions::hold_display(&tab, Box::new(move |d| answer.set(d))).is_ok()
            );
            drain_on_exit();
            assert_eq!(shown.get(), -1);
            assert!(crate::permissions::answer_display(&tab, None));
            assert_eq!(shown.get(), crate::permissions::DISPLAY_DENY);
        })
        .join()
        .unwrap();
    }
}
