use std::collections::HashSet;
use std::time::{Duration, Instant};

use ardia_state::TabId;
use ardia_state::tabs::Tab;
use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, Task, div};

use crate::sidebar::motion_clock;

pub const HOLD_TIMEOUT: Duration = Duration::from_millis(650);
const READY_PROGRESS: f32 = 0.5;

pub fn page_attach_background(loading: bool, look: &crate::look::Look) -> gpui::Hsla {
    if loading {
        look.p.card
    } else {
        look.page_background()
    }
}

#[derive(Clone, Debug)]
struct Hold {
    tab: TabId,
    started: Instant,
    saw_loading: bool,
}

#[derive(Default)]
pub struct NtpReveal {
    was_ntp: HashSet<TabId>,
    holding: Option<Hold>,
    task: Option<Task<()>>,
}

impl NtpReveal {
    pub fn prime(&mut self, tab: Option<&Tab>) {
        if let Some(tab) = tab
            && tab.url.is_empty()
        {
            self.was_ntp.insert(tab.id.clone());
        }
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&TabId) -> bool) {
        self.was_ntp.retain(&mut keep);
        if self.holding.as_ref().is_some_and(|hold| !keep(&hold.tab)) {
            self.clear();
        }
    }

    pub fn sync<V: 'static>(
        &mut self,
        active: Option<&Tab>,
        field: fn(&mut V) -> &mut Self,
        cx: &mut Context<V>,
    ) -> bool {
        let now = motion_clock::now();
        let Some(tab) = active else {
            return self.clear();
        };
        if tab.url.is_empty() {
            self.was_ntp.insert(tab.id.clone());
            return self.clear();
        }
        if self.was_ntp.remove(&tab.id) && crate::pages::InternalPage::of(&tab.url).is_none() {
            if !tab.live.loading && !tab.title.is_empty() {
                return self.clear();
            }
            let target = tab.id.clone();
            self.holding = Some(Hold {
                tab: target.clone(),
                started: now,
                saw_loading: tab.live.loading,
            });
            self.task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HOLD_TIMEOUT).await;
                let _ = this.update(cx, |view, cx| {
                    if field(view).expire(&target) {
                        cx.notify();
                    }
                });
            }));
            return true;
        }
        let Some(hold) = self.holding.as_mut() else {
            return false;
        };
        if hold.tab != tab.id {
            return self.clear();
        }
        if tab.live.loading {
            hold.saw_loading = true;
        }
        let ready = (hold.saw_loading && !tab.live.loading)
            || (!tab.title.is_empty() && tab.live.progress >= READY_PROGRESS)
            || now.saturating_duration_since(hold.started) >= HOLD_TIMEOUT;
        if ready {
            return self.clear();
        }
        false
    }

    pub fn is_holding(&self, tab: &TabId) -> bool {
        self.holding.as_ref().is_some_and(|hold| &hold.tab == tab)
    }

    pub fn wrap(&self, tab: &TabId, live: AnyElement) -> AnyElement {
        if self.is_holding(tab) {
            div().size_full().opacity(0.).child(live).into_any_element()
        } else {
            live
        }
    }

    fn expire(&mut self, target: &TabId) -> bool {
        if self.is_holding(target) {
            self.clear()
        } else {
            false
        }
    }

    fn clear(&mut self) -> bool {
        self.task = None;
        self.holding.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::{ProfileId, WindowId};
    use gpui::AppContext as _;

    fn make_tab(id: &str, url: &str, title: &str, loading: bool, progress: f32) -> Tab {
        let mut tab = Tab::new(
            TabId::new(id),
            WindowId::new("w1"),
            ProfileId::new("p1"),
            url,
            0,
        );
        tab.title = title.to_owned();
        tab.live.loading = loading;
        tab.live.progress = progress;
        tab
    }

    struct Holder {
        reveal: NtpReveal,
    }

    #[gpui::test]
    fn holds_native_view_from_ntp_until_title_and_progress_or_load_finish(
        cx: &mut gpui::TestAppContext,
    ) {
        let holder = cx.new(|_| Holder {
            reveal: NtpReveal::default(),
        });
        let id = TabId::new("t1");
        holder.update(cx, |h, cx| {
            let ntp = make_tab("t1", "", "", false, 0.0);
            h.reveal.sync(Some(&ntp), |v| &mut v.reveal, cx);
            assert!(!h.reveal.is_holding(&id));

            let pre_load = make_tab("t1", "https://www.google.com/search?q=a", "", false, 0.0);
            assert!(h.reveal.sync(Some(&pre_load), |v| &mut v.reveal, cx));
            assert!(h.reveal.is_holding(&id));

            assert!(!h.reveal.sync(Some(&pre_load), |v| &mut v.reveal, cx));
            assert!(h.reveal.is_holding(&id));

            let nav = make_tab("t1", "https://www.google.com/search?q=a", "", true, 0.15);
            assert!(!h.reveal.sync(Some(&nav), |v| &mut v.reveal, cx));
            assert!(h.reveal.is_holding(&id));

            let mid = make_tab("t1", "https://www.google.com/search?q=a", "", true, 0.6);
            assert!(!h.reveal.sync(Some(&mid), |v| &mut v.reveal, cx));
            assert!(h.reveal.is_holding(&id));

            let ready = make_tab(
                "t1",
                "https://www.google.com/search?q=a",
                "a - Google Search",
                true,
                0.6,
            );
            assert!(h.reveal.sync(Some(&ready), |v| &mut v.reveal, cx));
            assert!(!h.reveal.is_holding(&id));

            let bg_ntp = make_tab("t2", "", "", false, 0.0);
            h.reveal.sync(Some(&bg_ntp), |v| &mut v.reveal, cx);
            let bg_done = make_tab("t2", "https://example.com", "Example Domain", false, 0.0);
            assert!(!h.reveal.sync(Some(&bg_done), |v| &mut v.reveal, cx));
            assert!(!h.reveal.is_holding(&TabId::new("t2")));

            let closed_ntp = make_tab("t3", "", "", false, 0.0);
            h.reveal.sync(Some(&closed_ntp), |v| &mut v.reveal, cx);
            h.reveal.retain(|tab| tab != &TabId::new("t3"));
            let reopened = make_tab("t3", "https://example.com", "", true, 0.1);
            assert!(!h.reveal.sync(Some(&reopened), |v| &mut v.reveal, cx));
            assert!(!h.reveal.is_holding(&TabId::new("t3")));
        });
    }
}
