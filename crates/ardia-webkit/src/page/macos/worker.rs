use super::*;

pub fn hold_worker_window(profile: &str) -> Option<(String, Retained<WKWebView>)> {
    let mtm = MainThreadMarker::new()?;
    let configuration = configuration(mtm, profile, false);
    hold_popup(mtm, &configuration, profile)
}

pub fn load_worker_window(
    web: &Retained<WKWebView>,
    url: String,
    started: impl FnOnce(Option<Retained<WKWebView>>) + 'static,
) {
    let Some(ticket) = with_worker_page(web, |delegate| delegate.ivars().first_load.arm()) else {
        note_worker_load(FirstLoadOutcome::Closed);
        started(None);
        return;
    };
    let target = Weak::from_retained(web);
    begin_worker_load(
        ticket,
        url,
        move || target.load().map(|web| WorkerPage { web }),
        |run| crate::content_rules::when_ready(1.0, run),
        move |outcome, page| {
            note_worker_load(outcome);
            started(page.map(|page| page.web));
        },
    );
}

fn with_worker_page<R>(web: &WKWebView, run: impl FnOnce(&PageDelegate) -> R) -> Option<R> {
    let delegate = HELD
        .with(|held| delegate_showing(&held.borrow(), web))
        .or_else(|| PAGES.with(|pages| delegate_showing(&pages.borrow(), web)))?;
    Some(run(&delegate))
}

fn delegate_showing<K>(
    pages: &HashMap<K, Page>,
    web: &WKWebView,
) -> Option<Retained<PageDelegate>> {
    pages
        .values()
        .find(|page| std::ptr::eq(&*page.web, web))
        .map(|page| page.delegate.clone())
}

struct WorkerPage {
    web: Retained<WKWebView>,
}

impl FirstLoadTarget for WorkerPage {
    fn owned(&self) -> bool {
        with_worker_page(&self.web, |_| ()).is_some()
    }

    fn armed(&self, ticket: u64) -> bool {
        with_worker_page(&self.web, |delegate| {
            delegate.ivars().first_load.holds(ticket)
        })
        .unwrap_or(false)
    }

    fn idle(&self) -> bool {
        still_idle(&self.web)
    }

    fn disarm(&self) {
        with_worker_page(&self.web, |delegate| delegate.ivars().first_load.disarm());
    }

    fn history_current(&self, _generation: u64) -> bool {
        false
    }

    fn restore(&self, _state: &[u8]) -> bool {
        false
    }

    fn load(&self, url: &str) {
        let sent = start_loading(&self.web, url);
        with_worker_page(&self.web, |delegate| note_sent(delegate, sent));
    }
}

fn note_worker_load(outcome: FirstLoadOutcome) {
    match outcome {
        FirstLoadOutcome::Closed => {
            ardia_telemetry::counts::count("webkit_worker_loads_dropped_after_close");
        }
        FirstLoadOutcome::Superseded => {
            ardia_telemetry::counts::count("webkit_worker_loads_superseded_while_waiting");
        }
        FirstLoadOutcome::Restored
        | FirstLoadOutcome::RestoreFellBack
        | FirstLoadOutcome::HistoryCleared
        | FirstLoadOutcome::Loaded => {}
    }
}
