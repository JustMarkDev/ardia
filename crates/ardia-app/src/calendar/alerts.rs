use std::collections::BTreeSet;
use std::sync::Arc;

use ardia_state::{Action, NewTab, WindowId};
use ardia_ui::live::{
    CalendarEvent, CalendarView, call_key, due_alerts, is_meeting, join_link, related_links,
};

use super::CalendarHub;
use crate::live::now_ms;

pub fn notification_text(event: &CalendarEvent, now: i64) -> (String, String) {
    let when = ardia_ui::live::relative_time(event.start, now);
    let lead = if when == "Now" {
        "Starting now".to_owned()
    } else if event.start < now {
        format!("Started {when}")
    } else {
        format!("Starts {when}")
    };
    let link = join_link(event)
        .map(|(_, provider)| format!(" · {}", ardia_ui::live::join_title(Some(provider))))
        .unwrap_or_default();
    (
        ardia_ui::live::alert_title(event).to_owned(),
        format!("{lead}{link}"),
    )
}

fn in_call(tab: &ardia_state::tabs::Tab) -> bool {
    tab.page.has_page()
        && tab.page.pending_restore().is_none()
        && !tab.live.discarded
        && !tab.live.peek
        && !tab.is_incognito()
}

impl CalendarHub {
    pub fn note_app_active(&self, active: bool) {
        let _delivery = self.alert_delivery.lock();
        *self.app_active.lock() = Some(active);
    }

    pub fn check_alerts(&self) {
        self.check_alerts_at(now_ms());
    }

    fn open_call_keys(&self) -> BTreeSet<String> {
        let Some(store) = &self.store else {
            return BTreeSet::new();
        };
        store
            .snapshot()
            .tabs
            .values()
            .filter(|tab| in_call(tab))
            .filter_map(|tab| ardia_ui::live::meeting_of(&tab.url))
            .map(|(_, key)| key)
            .collect()
    }

    fn joined_alerts(
        &self,
        view: &CalendarView,
        lead: Option<i64>,
        dismissed: &BTreeSet<String>,
        now: i64,
    ) -> Vec<String> {
        let due: BTreeSet<&str> = lead
            .map(|lead| due_alerts(&view.events, now, lead, dismissed))
            .unwrap_or_default()
            .into_iter()
            .map(|event| event.occurrence.as_str())
            .collect();
        let shown = view.alert.as_ref().map(|event| event.occurrence.as_str());
        let notified = self.notified.lock().clone();
        let candidates: Vec<&CalendarEvent> = view
            .events
            .iter()
            .filter(|event| {
                is_meeting(event) && now < event.end && !dismissed.contains(&event.occurrence)
            })
            .filter(|event| {
                due.contains(event.occurrence.as_str())
                    || shown == Some(event.occurrence.as_str())
                    || notified.contains(&event.occurrence)
            })
            .collect();
        if candidates.is_empty() {
            return Vec::new();
        }
        let open_calls = self.open_call_keys();
        candidates
            .into_iter()
            .filter(|event| call_key(event).is_some_and(|key| open_calls.contains(&key)))
            .map(|event| event.occurrence.clone())
            .collect()
    }

    pub(super) fn check_alerts_at(&self, now: i64) {
        let (live, event, published) = {
            let _delivery = self.alert_delivery.lock();
            let live = self.live.snapshot();
            let view = self.view();
            let lead = live.calendar.alert_minutes();
            let dismissed: BTreeSet<String> = live.dismissed_alerts.iter().cloned().collect();
            let joined = self.joined_alerts(&view, lead, &dismissed, now);
            if !joined.is_empty() {
                self.live.update(true, |s| {
                    for occurrence in &joined {
                        s.dismiss_alert(occurrence);
                    }
                });
                for _ in &joined {
                    ardia_telemetry::counts::count("meeting_alerts_dismissed_in_call");
                }
                let notes: Vec<String> = joined.iter().map(|o| format!("meeting:{o}")).collect();
                self.notifier.remove(&notes);
            }
            let event = lead.and_then(|lead| {
                due_alerts(&view.events, now, lead, &dismissed)
                    .into_iter()
                    .find(|e| !joined.contains(&e.occurrence))
                    .cloned()
            });
            let published = {
                let mut shown = self.view.lock();
                let current = shown.alert.as_ref().map(|e| &e.occurrence);
                let changed = event.as_ref().map(|e| &e.occurrence) != current;
                if changed {
                    Arc::make_mut(&mut shown).alert = event.clone();
                }
                changed
            };
            (live, event, published)
        };
        if published {
            self.announce();
        }
        let Some(event) = event else {
            return;
        };
        let always = live.calendar.alert_condition == ardia_state::live::AlertCondition::Always;
        if !always {
            return;
        }
        let activity_unknown = self.app_active.lock().is_none();
        let fallback = activity_unknown && self.notifier.app_active();
        let _delivery = self.alert_delivery.lock();
        if self.app_active.lock().unwrap_or(fallback)
            || self
                .live
                .snapshot()
                .dismissed_alerts
                .contains(&event.occurrence)
            || call_key(&event).is_some_and(|key| self.open_call_keys().contains(&key))
            || !self.notified.lock().insert(event.occurrence.clone())
        {
            return;
        }
        let (title, body) = notification_text(&event, now);
        let note = crate::notifications::RichNotification {
            id: format!("meeting:{}", event.occurrence),
            title,
            body,
            ..Default::default()
        };
        let notified = Arc::downgrade(&self.notified);
        let release = move |report: crate::notifications::PostReport| {
            if report.failed
                && let Some(notified) = notified.upgrade()
            {
                notified.lock().remove(&event.occurrence);
            }
        };
        self.notifier
            .post_rich_with_failure(&note, Box::new(release.clone()), Box::new(release));
    }

    pub fn dismiss(&self, occurrence: &str) {
        self.live.update(true, |s| s.dismiss_alert(occurrence));
        {
            let _delivery = self.alert_delivery.lock();
            self.notifier.remove(&[format!("meeting:{occurrence}")]);
        }
        self.set(|v| {
            if v.alert.as_ref().is_some_and(|a| a.occurrence == occurrence) {
                v.alert = None;
            }
        });
        self.check_alerts();
    }

    pub fn join(&self, occurrence: &str, open_all: bool, window: Option<WindowId>) {
        let Some(event) = self
            .view()
            .events
            .iter()
            .find(|e| e.occurrence == occurrence)
            .cloned()
        else {
            return;
        };
        let Some((url, _)) = join_link(&event) else {
            return;
        };
        let Some(store) = &self.store else {
            return;
        };
        let state = store.snapshot();
        let window = window.or_else(|| {
            state
                .window_order
                .iter()
                .find(|w| {
                    state
                        .window(w.as_str())
                        .is_some_and(|w| w.kind == ardia_state::windows::WindowKind::Main)
                })
                .cloned()
        });
        let Some(window) = window else {
            return;
        };
        let call = store
            .dispatch(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(url),
                    ..NewTab::default()
                },
            })
            .ok()
            .and_then(|o| o.tab);
        if open_all && let Some(call) = &call {
            let mut after = Some(call.clone());
            let mut companions = Vec::new();
            for related in related_links(&event) {
                if let Some(tab) = store
                    .dispatch(Action::NewTab {
                        window: window.clone(),
                        tab: NewTab {
                            url: Some(related),
                            background: true,
                            after: after.clone(),
                            ..NewTab::default()
                        },
                    })
                    .ok()
                    .and_then(|o| o.tab)
                {
                    after = Some(tab.clone());
                    companions.push(tab);
                }
            }
            self.group_call(call, Some(&event), &companions);
            let _ = store.dispatch(Action::ActivateTab { tab: call.clone() });
        }
        self.dismiss(occurrence);
    }
}
