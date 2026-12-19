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
        let sent = unsafe {
            match step {
                Step::Back => self.web.goBack(),
                Step::Forward => self.web.goForward(),
                Step::Reload { from_origin } => match take_error_reload(&delegate) {
                    Some(url) => start_loading(&self.web, &url),
                    None if from_origin => self.web.reloadFromOrigin(),
                    None => self.web.reload(),
                },
                Step::LeaveError if self.web.canGoBack() => self.web.goBack(),
                Step::LeaveError => {
                    leave_error(&delegate);
                    start_loading(&self.web, "about:blank")
                }
                Step::ProceedThroughError => {
                    take_proceed(&delegate).and_then(|url| start_loading(&self.web, &url))
                }
            }
        };
        note_sent(&delegate, sent);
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
        delegate.ivars().first_load.disarm();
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
