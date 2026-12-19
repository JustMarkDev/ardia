use super::*;

pub(super) fn hold_popup(
    mtm: MainThreadMarker,
    configuration: &WKWebViewConfiguration,
    profile: &str,
) -> Option<(String, Retained<WKWebView>)> {
    if pump_closed() {
        return None;
    }
    unsafe {
        let preferences = WKPreferences::new(mtm);
        base_preferences(&preferences);
        configuration.setPreferences(&preferences);
    }
    let web = make_view(mtm, configuration);
    let delegate = PageDelegate::make(mtm, profile);
    *delegate.ivars().web.borrow_mut() = Some(Weak::from_retained(&web));
    prepare(&web, &delegate, true);
    let id = NEXT_HELD.with(|n| {
        let next = n.get() + 1;
        n.set(next);
        format!("webkit:{next}")
    });
    HELD.with(|h| {
        h.borrow_mut().insert(
            id.clone(),
            Page {
                web: web.clone(),
                delegate,
            },
        )
    });
    Some((id, web))
}

pub(super) fn note_person_input(web: &WKWebView) {
    if let Some((tab, sink)) = owner_of(web) {
        sink(tab, crate::WebKitEvent::PersonInput);
    }
}

pub fn owner_of(web: &WKWebView) -> Option<(TabId, crate::WebKitSink)> {
    let pointer = web as *const WKWebView;
    PAGES
        .with(|pages| {
            pages.borrow().iter().find_map(|(tab, page)| {
                std::ptr::eq(Retained::as_ptr(&page.web), pointer).then(|| {
                    let sink = page.delegate.ivars().sink.borrow().clone();
                    sink.map(|sink| (tab.clone(), sink))
                })
            })
        })
        .flatten()
}

pub fn web_of(tab: &TabId) -> Option<Retained<WKWebView>> {
    with_page(tab, |page| page.web.clone())
}

pub fn profile_of(tab: &TabId) -> Option<String> {
    with_page(tab, |page| page.delegate.ivars().profile.borrow().clone())
}

pub fn live_tab_for(profile: &str, origin: Option<&str>) -> Option<(TabId, crate::WebKitSink)> {
    PAGES.with(|pages| {
        let pages = pages.borrow();
        let mut matching: Vec<(&TabId, &Page)> = pages
            .iter()
            .filter(|(_, page)| *page.delegate.ivars().profile.borrow() == profile)
            .filter(|(_, page)| {
                origin.is_none_or(|origin| {
                    crate::site_settings::origin_of(&current_url(&page.web)).as_deref()
                        == Some(origin)
                })
            })
            .collect();
        matching.sort_by_key(|(_, page)| !web_shown_in_window(&page.web));
        matching.into_iter().find_map(|(tab, page)| {
            let sink = page.delegate.ivars().sink.borrow().clone()?;
            Some((tab.clone(), sink))
        })
    })
}

pub fn any_web() -> Option<Retained<WKWebView>> {
    PAGES.with(|pages| pages.borrow().values().next().map(|page| page.web.clone()))
}

pub(super) fn handle_of(web: &WKWebView) -> NativeViewHandle {
    NativeViewHandle((web as *const WKWebView).cast_mut().cast::<c_void>())
}

pub(super) fn still_idle(web: &WKWebView) -> bool {
    unsafe { web.URL().is_none() && !web.isLoading() }
}

pub(super) fn start_loading(web: &WKWebView, url: &str) -> Option<Retained<WKNavigation>> {
    if url.is_empty() {
        return None;
    }
    let target = NSURL::URLWithString(&NSString::from_str(url))?;
    unsafe {
        if target.isFileURL() {
            let folder: Retained<NSURL> = msg_send![&*target, URLByDeletingLastPathComponent];
            web.loadFileURL_allowingReadAccessToURL(&target, &folder)
        } else {
            web.loadRequest(&NSURLRequest::requestWithURL(&target))
        }
    }
}

fn bind(delegate: &PageDelegate, spec: &PageSpec) {
    *delegate.ivars().tab.borrow_mut() = Some(spec.tab.clone());
    *delegate.ivars().sink.borrow_mut() = Some(spec.sink.clone());
    delegate.ivars().generation.set(spec.generation);
    *delegate.ivars().profile.borrow_mut() = spec.profile.clone();
    delegate.ivars().muted.set(spec.muted);
    set_private(delegate, spec.private);
}

pub fn open(spec: PageSpec) -> Option<NativeViewHandle> {
    if let Some(handle) = view(&spec.tab) {
        return Some(handle);
    }
    let mtm = MainThreadMarker::new()?;
    if pump_closed() {
        return None;
    }
    let config = configuration(mtm, &spec.profile, spec.private);
    let web = make_view(mtm, &config);
    if let Some(color) = spec.backdrop.filter(|_| !spec.url.is_empty()) {
        lay_backdrop(&web, color);
    }
    if spec.hidden_until_painted && !spec.url.is_empty() {
        web.setAlphaValue(0.0);
        ardia_telemetry::counts::count("tab_loading_backdrops_applied");
    }
    let delegate = PageDelegate::make(mtm, &spec.profile);
    *delegate.ivars().web.borrow_mut() = Some(Weak::from_retained(&web));
    bind(&delegate, &spec);
    prepare(&web, &delegate, spec.inspectable && !spec.private);
    apply_mute(&web, spec.muted);
    let host = host_of(&spec.url);
    let (zoom, carried) = opening_zoom(
        stored_override(&spec.profile, &host),
        spec.zoom,
        default_zoom(),
    );
    if carried {
        store_zoom(&spec.profile, &host, zoom);
    }
    unsafe { web.setPageZoom(zoom) };
    if (zoom - spec.zoom).abs() > 0.001 {
        delegate.emit(WebKitEvent::Zoom(zoom));
    }
    let plan = FirstLoad {
        history: history_to_restore(&web, &spec),
        url: spec.url.clone(),
    };
    let ticket = (!plan.url.is_empty()).then(|| delegate.ivars().first_load.arm());
    let handle = handle_of(&web);
    let first = Weak::from_retained(&web);
    PAGES.with(|pages| {
        pages
            .borrow_mut()
            .insert(spec.tab.clone(), Page { web, delegate })
    });
    if let Some(ticket) = ticket {
        let tab = spec.tab;
        begin_first_load(
            ticket,
            plan,
            move || first.load().map(|web| OpeningPage { tab, web }),
            |run| crate::content_rules::when_ready(1.0, run),
            note_first_load,
        );
    }
    Some(handle)
}

pub(super) fn queue_navigation(tab: TabId, web: &Retained<WKWebView>, ticket: u64, url: String) {
    let target = Weak::from_retained(web);
    begin_navigation(
        ticket,
        url,
        move || target.load().map(|web| OpeningPage { tab, web }),
        |run| crate::content_rules::when_ready(1.0, run),
        note_navigation,
    );
}

pub(super) struct OpeningPage {
    pub(super) tab: TabId,
    pub(super) web: Retained<WKWebView>,
}

impl FirstLoadTarget for OpeningPage {
    fn owned(&self) -> bool {
        owns_view(&self.tab, &self.web)
    }

    fn armed(&self, ticket: u64) -> bool {
        with_page(&self.tab, |page| {
            page.delegate.ivars().first_load.holds(ticket)
        })
        .unwrap_or(false)
    }

    fn idle(&self) -> bool {
        still_idle(&self.web)
    }

    fn disarm(&self) {
        with_page(&self.tab, |page| page.delegate.ivars().first_load.disarm());
    }

    fn history_current(&self, generation: u64) -> bool {
        profile_of(&self.tab).is_some_and(|profile| history_still_current(&profile, generation))
    }

    fn restore(&self, state: &[u8]) -> bool {
        let restored = apply_history(&self.web, state);
        if restored && let Some(delegate) = delegate_of(&self.tab) {
            note_asked(&delegate, Some(committed_url(&self.web)));
            note_restoring(&delegate);
        }
        restored
    }

    fn load(&self, url: &str) {
        let sent = start_loading(&self.web, url);
        if let Some(delegate) = delegate_of(&self.tab) {
            note_asked(&delegate, sent.is_some().then(|| url.to_owned()));
            note_sent(&delegate, sent);
        }
    }
}

fn note_first_load(outcome: FirstLoadOutcome) {
    match outcome {
        FirstLoadOutcome::Closed => {
            ardia_telemetry::counts::count("webkit_first_loads_dropped_after_close");
        }
        FirstLoadOutcome::Superseded => {
            ardia_telemetry::counts::count("webkit_first_loads_superseded");
        }
        FirstLoadOutcome::HistoryCleared => {
            ardia_telemetry::counts::count("webkit_history_restores_cleared_while_waiting");
        }
        FirstLoadOutcome::Restored
        | FirstLoadOutcome::RestoreFellBack
        | FirstLoadOutcome::Loaded => {}
    }
}

fn note_navigation(outcome: FirstLoadOutcome) {
    match outcome {
        FirstLoadOutcome::Closed => {
            ardia_telemetry::counts::count("webkit_navigations_dropped_after_close");
        }
        FirstLoadOutcome::Superseded => {
            ardia_telemetry::counts::count("webkit_navigations_superseded_while_waiting");
        }
        FirstLoadOutcome::Restored
        | FirstLoadOutcome::RestoreFellBack
        | FirstLoadOutcome::HistoryCleared
        | FirstLoadOutcome::Loaded => {}
    }
}

fn owns_view(tab: &TabId, web: &WKWebView) -> bool {
    PAGES.with(|pages| {
        pages
            .borrow()
            .get(tab)
            .is_some_and(|page| std::ptr::eq(&*page.web, web))
    })
}

pub fn adopt_held(held: &str, spec: PageSpec) -> Option<NativeViewHandle> {
    let page = HELD.with(|h| h.borrow_mut().remove(held))?;
    if let Some(old) = PAGES.with(|pages| pages.borrow_mut().remove(&spec.tab)) {
        retire(old);
    }
    bind(&page.delegate, &spec);
    unsafe { page.web.setInspectable(spec.inspectable && !spec.private) };
    apply_mute(&page.web, spec.muted);
    let handle = handle_of(&page.web);
    let delegate = page.delegate.clone();
    let web = page.web.clone();
    PAGES.with(|pages| pages.borrow_mut().insert(spec.tab.clone(), page));
    let waiting = delegate.ivars().held_decisions.take();
    for mut decision in waiting {
        if let Some(handler) = decision.handler.take() {
            decide_navigation(
                &delegate,
                &web,
                &decision.action,
                &decision.preferences,
                &handler,
            );
        }
    }
    delegate.queue_navigation();
    Some(handle)
}

pub fn holds(held: &str) -> bool {
    HELD.with(|h| h.borrow().contains_key(held))
}

pub fn held_in_store(held: &str, profile: &str, private: bool) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let Some(web) = HELD.with(|h| h.borrow().get(held).map(|page| page.web.clone())) else {
        return false;
    };
    let actual = unsafe { web.configuration().websiteDataStore() };
    let wanted = data_store(mtm, profile, private);
    Retained::as_ptr(&actual) == Retained::as_ptr(&wanted)
}

pub fn generation(tab: &TabId) -> Option<u64> {
    with_page(tab, |page| page.delegate.ivars().generation.get())
}

pub fn closed_before_adoption(held: &str) -> bool {
    CLOSED_HELD.with(|c| c.borrow().iter().any(|id| id == held))
}

pub(super) fn close_held_view(web: &WKWebView) {
    let found = HELD.with(|h| {
        let mut h = h.borrow_mut();
        let id = h
            .iter()
            .find(|(_, page)| std::ptr::eq(Retained::as_ptr(&page.web), web))
            .map(|(id, _)| id.clone())?;
        h.remove(&id).map(|page| (id, page))
    });
    let Some((id, page)) = found else {
        return;
    };
    CLOSED_HELD.with(|c| {
        let mut c = c.borrow_mut();
        c.push_back(id);
        while c.len() > 64 {
            c.pop_front();
        }
    });
    retire(page);
}

pub fn drop_held(held: &str) {
    if let Some(page) = HELD.with(|h| h.borrow_mut().remove(held)) {
        retire(page);
    }
}

fn retire(page: Page) {
    for decision in page.delegate.ivars().held_decisions.take() {
        decision.cancel();
    }
    page.delegate.ivars().first_load.close_page();
    answer_popup_decisions_of(&page.delegate);
    cancel_history_save(&page.delegate);
    save_history_now(&page.delegate);
    forget_safety(&page.delegate);
    forget_external_asks_for_delegate(&page.delegate);
    if let Some(host) = crate::host::current() {
        host.retired(handle_of(&page.web));
    }
    if let Some(tab) = page.delegate.ivars().tab.borrow().as_ref() {
        crate::page_events::forget_security(tab);
        drop_capture_requests(tab);
    }
    page.delegate.unwatch(&page.web);
    unsafe {
        if WKWebView::class_responds_to_find() {
            let _: () = msg_send![&*page.web, _setFindDelegate: None::<&AnyObject>];
        }
        page.web.setNavigationDelegate(None);
        page.web.setUIDelegate(None);
        page.web.stopLoading();
        page.web.pauseAllMediaPlaybackWithCompletionHandler(None);
    }
    exit_fullscreen_view(&page.web);
    end_page(&page.web);
    page.web.removeFromSuperview();
    *page.delegate.ivars().sink.borrow_mut() = None;
    for waiter in page.delegate.ivars().fullscreen_exit_waiters.take() {
        waiter();
    }
}

fn capturing(web: &WKWebView) -> bool {
    unsafe {
        let camera: isize = if responds(web, sel!(cameraCaptureState)) {
            msg_send![web, cameraCaptureState]
        } else {
            0
        };
        let microphone: isize = if responds(web, sel!(microphoneCaptureState)) {
            msg_send![web, microphoneCaptureState]
        } else {
            0
        };
        let display: isize = if responds(web, sel!(_displayCaptureState)) {
            msg_send![web, _displayCaptureState]
        } else {
            0
        };
        camera != 0 || microphone != 0 || display != 0
    }
}

fn end_page(web: &WKWebView) {
    let key = web as *const WKWebView as usize;
    PLAIN_ESCAPE_PENDING.with(|pending| {
        pending.borrow_mut().remove(&key);
    });
    if capturing(web) {
        ardia_telemetry::counts::count("webkit_captures_stopped_on_close");
    }
    unsafe {
        let none = std::ptr::null::<AnyObject>();
        if responds(web, sel!(_stopMediaCapture)) {
            let _: () = msg_send![web, _stopMediaCapture];
        } else {
            if responds(web, sel!(setCameraCaptureState:completionHandler:)) {
                let _: () = msg_send![web, setCameraCaptureState: 0isize, completionHandler: none];
            }
            if responds(web, sel!(setMicrophoneCaptureState:completionHandler:)) {
                let _: () =
                    msg_send![web, setMicrophoneCaptureState: 0isize, completionHandler: none];
            }
        }
        if responds(web, sel!(_close)) {
            let _: () = msg_send![web, _close];
        }
    }
}

pub fn view(tab: &TabId) -> Option<NativeViewHandle> {
    with_page(tab, |page| handle_of(&page.web))
}

pub fn page_under_press(window: Option<&AnyObject>, at: NSPoint) -> Option<TabId> {
    let window = window?;
    unsafe {
        let content: *mut AnyObject = msg_send![window, contentView];
        if content.is_null() {
            return None;
        }
        let frame: *mut AnyObject = msg_send![content, superview];
        let frame = if frame.is_null() { content } else { frame };
        let hit: *mut AnyObject = msg_send![frame, hitTest: at];
        if hit.is_null() {
            return None;
        }
        PAGES.with(|pages| {
            pages.borrow().iter().find_map(|(tab, page)| {
                let web = Retained::as_ptr(&page.web).cast::<AnyObject>().cast_mut();
                let inside: bool = std::ptr::eq(hit, web) || msg_send![hit, isDescendantOf: web];
                inside.then(|| tab.clone())
            })
        })
    }
}

pub fn shown_in_window(tab: &TabId) -> bool {
    with_page(tab, |page| web_shown_in_window(&page.web)).unwrap_or(false)
}

pub fn has(tab: &TabId) -> bool {
    with_page(tab, |_| ()).is_some()
}

pub fn document_count(tab: &TabId) -> i32 {
    with_page(tab, |page| page.delegate.ivars().committed_document.get()).unwrap_or(0)
}

pub fn committed_document(tab: &TabId) -> Option<(i32, String)> {
    with_page(tab, |page| {
        let count = page.delegate.ivars().committed_document.get();
        if count == 0 {
            return None;
        }
        let origin = page.delegate.ivars().committed_origin.borrow().clone()?;
        Some((count, origin))
    })
    .flatten()
}

pub fn close(tab: &TabId) {
    super::commands::forget_pictures(tab);
    if let Some(page) = PAGES.with(|pages| pages.borrow_mut().remove(tab)) {
        retire(page);
    }
}

pub fn drain_on_exit() {
    if MainThreadMarker::new().is_none() {
        return;
    }
    let pending_popups: Vec<PopupDecision> = DECIDING
        .try_with(|deciding| {
            std::mem::take(&mut *deciding.borrow_mut())
                .into_values()
                .collect()
        })
        .unwrap_or_default();
    for decision in pending_popups {
        decision.answer.give(None);
    }
    let pages: Vec<Page> = PAGES
        .try_with(|pages| {
            std::mem::take(&mut *pages.borrow_mut())
                .into_values()
                .collect()
        })
        .unwrap_or_default();
    let held: Vec<Page> = HELD
        .try_with(|held| {
            std::mem::take(&mut *held.borrow_mut())
                .into_values()
                .collect()
        })
        .unwrap_or_default();
    let retiring: Vec<Page> = RETIRING
        .try_with(|retiring| {
            std::mem::take(&mut *retiring.borrow_mut())
                .into_values()
                .collect()
        })
        .unwrap_or_default();
    for page in pages.into_iter().chain(held).chain(retiring) {
        retire(page);
    }
    let leftover_safety: Vec<Safety> = SAFETY
        .try_with(|safety| {
            std::mem::take(&mut *safety.borrow_mut())
                .into_values()
                .collect()
        })
        .unwrap_or_default();
    for mut entry in leftover_safety {
        if let Some(panel) = entry.file_panel.take() {
            panel.answer.give(None);
            if let Some(dialog) = &panel.panel {
                crate::file_panel::mac::dismiss(dialog);
            }
        }
        for request in entry.waiting.drain(..) {
            (request.cancelled)();
        }
        if let Some(shown) = entry.shown.take() {
            dismiss_shade(&shown.views.shade);
            (shown.cancelled)();
        }
        drop(entry.retired_dialog.take());
    }
    let _ = PENDING_EXTERNAL.try_with(|pending| pending.borrow_mut().clear());
    let _ = SCHEDULED_HISTORY_SAVES.try_with(|saves| saves.borrow_mut().clear());
    let _ = PLAIN_ESCAPE_PENDING.try_with(|pending| pending.borrow_mut().clear());
    let _ = COUNTED_OVERLAYS.try_with(|counted| counted.borrow_mut().clear());
    crate::site_gate::drain_on_exit();
    crate::site_settings::drain_on_exit();
    crate::permissions::drain_on_exit();
    crate::retiring::drain_on_exit();
}

pub fn hold_retiring(tab: &TabId) -> Option<NativeViewHandle> {
    let page = PAGES.with(|pages| pages.borrow_mut().remove(tab))?;
    retire_dialogs(&page.delegate);
    forget_external_asks_for_delegate(&page.delegate);
    *page.delegate.ivars().sink.borrow_mut() = None;
    let handle = handle_of(&page.web);
    if let Some(old) = RETIRING.with(|r| r.borrow_mut().insert(tab.clone(), page)) {
        retire(old);
    }
    Some(handle)
}

pub fn retiring_view(tab: &TabId) -> Option<NativeViewHandle> {
    RETIRING.with(|r| r.borrow().get(tab).map(|page| handle_of(&page.web)))
}

pub fn retiring_tabs() -> Vec<TabId> {
    RETIRING.with(|r| r.borrow().keys().cloned().collect())
}

pub fn release_retiring(tab: &TabId) {
    if let Some(page) = RETIRING.with(|r| r.borrow_mut().remove(tab)) {
        retire(page);
    }
}
