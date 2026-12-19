use super::*;

pub(super) fn queue_step(tab: TabId, web: &Retained<WKWebView>, ticket: u64, step: Step) {
    let target = Weak::from_retained(web);
    begin_step(
        ticket,
        step,
        move || target.load().map(|web| OpeningPage { tab, web }),
        |run| crate::content_rules::when_ready(1.0, run),
        note_step,
    );
}

fn delegate_ticket(delegate: &PageDelegate) -> Option<(TabId, Retained<WKWebView>, u64)> {
    let tab = delegate.ivars().tab.borrow().clone();
    let armed = tab
        .zip(delegate.web())
        .map(|(tab, web)| (tab, web, delegate.ivars().first_load.arm()));
    if armed.is_none() {
        ardia_telemetry::counts::count("webkit_navigations_dropped_after_close");
    }
    armed
}

pub(super) fn queue_delegate_load(delegate: &PageDelegate, url: String) {
    if let Some((tab, web, ticket)) = delegate_ticket(delegate) {
        queue_navigation(tab, &web, ticket, url);
    }
}

pub(super) fn queue_delegate_step(delegate: &PageDelegate, step: Step) {
    if let Some((tab, web, ticket)) = delegate_ticket(delegate) {
        queue_step(tab, &web, ticket, step);
    }
}

impl StepTarget for OpeningPage {
    fn step(&self, step: Step) {
        let Some(delegate) = delegate_of(&self.tab) else {
            return;
        };
        let list = unsafe { self.web.backForwardList() };
        let back = unsafe { list.backItem() }.map(|item| item_url(&item));
        let forward = unsafe { list.forwardItem() }.map(|item| item_url(&item));
        let shown = Some(current_url(&self.web));
        let (sent, asked) = unsafe {
            match step {
                Step::Back => (self.web.goBack(), back),
                Step::Forward => (self.web.goForward(), forward),
                Step::Reload { from_origin } => match take_error_reload(&delegate) {
                    Some(url) => (start_loading(&self.web, &url), Some(url)),
                    None if from_origin => (self.web.reloadFromOrigin(), shown),
                    None => (self.web.reload(), shown),
                },
                Step::LeaveError if self.web.canGoBack() => (self.web.goBack(), back),
                Step::LeaveError => {
                    leave_error(&delegate);
                    (start_loading(&self.web, "about:blank"), None)
                }
                Step::ProceedThroughError => match take_proceed(&delegate) {
                    Some(url) => (start_loading(&self.web, &url), Some(url)),
                    None => (None, None),
                },
            }
        };
        note_asked(&delegate, asked.filter(|_| sent.is_some()));
        note_sent(&delegate, sent);
    }
}

fn item_url(item: &objc2_web_kit::WKBackForwardListItem) -> String {
    unsafe { item.URL() }
        .absoluteString()
        .map(|url| url.to_string())
        .unwrap_or_default()
}

pub(super) fn note_asked(delegate: &PageDelegate, url: Option<String>) {
    if let Some(url) = url.filter(|url| !url.is_empty()) {
        delegate.ivars().own_requests.borrow_mut().sent(url);
    }
}

pub(super) fn sent_by_browser(delegate: &PageDelegate, url: &str) -> bool {
    !delegate
        .ivars()
        .own_requests
        .borrow_mut()
        .started_by_page(|sent| same_request(sent, url))
}

pub(super) fn queue_page_decision(delegate: &PageDelegate, settle: PageHold) {
    if delegate.ivars().first_load.waiting() {
        ardia_telemetry::counts::count("webkit_queued_requests_dropped_for_page_navigation");
    }
    let ticket = delegate.ivars().first_load.hold_page(settle);
    let target = Weak::from_retained(&delegate.retain());
    begin_page_navigation(
        ticket,
        move || target.load().map(|delegate| DecidingPage { delegate }),
        |run| crate::content_rules::when_ready(1.0, run),
    );
    if delegate.ivars().first_load.holding_page() {
        ardia_telemetry::counts::count("webkit_page_navigations_held_for_rules");
    }
}

struct DecidingPage {
    delegate: Retained<PageDelegate>,
}

impl PageNavigationTarget for DecidingPage {
    fn owned(&self) -> bool {
        let tab = self.delegate.ivars().tab.borrow().clone();
        tab.and_then(|tab| {
            with_page(&tab, |page| {
                Retained::as_ptr(&page.delegate) == Retained::as_ptr(&self.delegate)
            })
        })
        .unwrap_or(false)
    }

    fn take_held(&self, ticket: u64) -> Option<PageHold> {
        self.delegate.ivars().first_load.take_page(ticket)
    }
}

pub(super) fn delegate_of(tab: &TabId) -> Option<Retained<PageDelegate>> {
    with_page(tab, |page| page.delegate.clone())
}

pub(super) fn note_sent(delegate: &PageDelegate, sent: Option<Retained<WKNavigation>>) {
    if let Some(navigation) = sent {
        delegate
            .ivars()
            .own_navigations
            .borrow_mut()
            .sent(navigation);
    }
}

pub(super) fn note_restoring(delegate: &PageDelegate) {
    delegate.ivars().own_navigations.borrow_mut().restoring();
}

pub(super) fn drop_waiting_for_page_navigation(
    delegate: &PageDelegate,
    navigation: Option<&WKNavigation>,
) {
    let Some(navigation) = navigation else {
        return;
    };
    let by_page = delegate
        .ivars()
        .own_navigations
        .borrow_mut()
        .started_by_page(|sent| std::ptr::eq(&**sent, navigation));
    if by_page && delegate.ivars().first_load.waiting() {
        delegate.ivars().first_load.drop_own();
        ardia_telemetry::counts::count("webkit_queued_requests_dropped_for_page_navigation");
    }
}

fn note_step(outcome: FirstLoadOutcome) {
    match outcome {
        FirstLoadOutcome::Closed => {
            ardia_telemetry::counts::count("webkit_history_steps_dropped_after_close");
        }
        FirstLoadOutcome::Superseded => {
            ardia_telemetry::counts::count("webkit_history_steps_superseded_while_waiting");
        }
        FirstLoadOutcome::Restored
        | FirstLoadOutcome::RestoreFellBack
        | FirstLoadOutcome::HistoryCleared
        | FirstLoadOutcome::Loaded => {}
    }
}
