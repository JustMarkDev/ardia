use std::collections::HashSet;
use std::time::{Duration, Instant};

use ardia_engine::{CliHold, EngineError, EngineTabId};
use ardia_state::TabId;
use ardia_telemetry::Consent;

use crate::control_scope::{ControlScope, PerScope};
use crate::control_tabs::{HeldTab, held_by_cli, holds_left};
use crate::coordinator::AppCoordinator;

pub const HOLD_REFRESH: Duration = Duration::from_secs(10);
const OPEN_ENDED_HOLD: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Pushing {
    refreshing: bool,
    last_pushed: usize,
    counting_since: Option<Consent>,
    marked: Vec<TabId>,
}

static PUSHING: PerScope<Pushing> = PerScope::new();

fn note_discards_kept(kept: u64, consent: Option<Consent>) {
    PUSHING.with(|pushing| {
        ardia_telemetry::counts::add_for(
            pushing.counting_since.as_ref(),
            "chrome_discards_kept_for_cli",
            kept,
        );
        pushing.counting_since = consent;
    });
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pushed {
    Marked(HashSet<TabId>),
    Failed,
    Unsupported,
}

impl Pushed {
    pub fn engine_keeps(&self, held: &[TabId]) -> Option<bool> {
        match self {
            Self::Unsupported => None,
            Self::Failed => Some(false),
            Self::Marked(marked) => Some(
                held.iter()
                    .all(|tab| marked.contains(tab) && held_by_cli(tab)),
            ),
        }
    }
}

pub fn engine_holds(
    left: &[HeldTab],
    engine_tab: impl Fn(&TabId) -> Option<EngineTabId>,
    now: Instant,
    wall_ms: f64,
) -> Vec<(TabId, CliHold)> {
    left.iter()
        .filter_map(|held| {
            let tab = engine_tab(&held.tab)?;
            let remaining = held.until.map_or(OPEN_ENDED_HOLD, |until| {
                until.saturating_duration_since(now)
            });
            Some((
                held.tab.clone(),
                CliHold {
                    tab,
                    until: wall_ms + remaining.as_millis() as f64,
                    live: held.live,
                },
            ))
        })
        .collect()
}

impl AppCoordinator {
    pub(crate) fn push_cli_holds(&self) -> Pushed {
        let consent = crate::counted::token();
        let left = holds_left();
        if !left.is_empty() {
            self.keep_refreshing_cli_holds();
        }
        let mut marked: Vec<TabId> = left.iter().map(|held| held.tab.clone()).collect();
        marked.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        if PUSHING.with(|pushing| std::mem::replace(&mut pushing.marked, marked.clone())) != marked
        {
            self.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
            self.wake_lifecycle();
        }
        let holds = engine_holds(
            &left,
            |tab| self.engine_tab(tab),
            Instant::now(),
            ardia_state::store::now_ms() as f64,
        );
        let before =
            PUSHING.with(|pushing| std::mem::replace(&mut pushing.last_pushed, holds.len()));
        if holds.is_empty() && before == 0 {
            return Pushed::Marked(HashSet::new());
        }
        let Some(engine) = self.engine() else {
            return Pushed::Failed;
        };
        let sent: Vec<CliHold> = holds.iter().map(|(_, hold)| *hold).collect();
        match engine.hold_tabs_for_cli(&sent) {
            Ok(answer) => {
                note_discards_kept(answer.kept.max(0) as u64, consent);
                Pushed::Marked(
                    holds
                        .into_iter()
                        .filter(|(_, hold)| answer.marked.contains(&hold.tab))
                        .map(|(tab, _)| tab)
                        .collect(),
                )
            }
            Err(EngineError::Unsupported(_)) => Pushed::Unsupported,
            Err(problem) => {
                log::warn!("the engine didn't take the ardia command's tab holds: {problem}");
                Pushed::Failed
            }
        }
    }

    fn keep_refreshing_cli_holds(&self) {
        if PUSHING.with(|pushing| std::mem::replace(&mut pushing.refreshing, true)) {
            return;
        }
        let weak = self.weak();
        let scope = ControlScope::current();
        let spawned = std::thread::Builder::new()
            .name("ardia-cli-holds".into())
            .spawn(move || {
                let _scope = scope.enter();
                loop {
                    std::thread::sleep(HOLD_REFRESH);
                    let Some(coordinator) = weak.upgrade() else {
                        break;
                    };
                    let settled = PUSHING
                        .with(|pushing| pushing.last_pushed == 0 && pushing.marked.is_empty());
                    if holds_left().is_empty() && settled {
                        break;
                    }
                    coordinator.post(|coordinator| {
                        coordinator.push_cli_holds();
                    });
                }
                PUSHING.with(|pushing| pushing.refreshing = false);
            });
        if spawned.is_err() {
            PUSHING.with(|pushing| pushing.refreshing = false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holds_reach_the_engine_with_their_end_time_and_live_flag() {
        let now = Instant::now();
        let left = vec![
            HeldTab {
                tab: TabId::new("a"),
                until: Some(now + Duration::from_secs(30)),
                live: true,
            },
            HeldTab {
                tab: TabId::new("b"),
                until: None,
                live: false,
            },
            HeldTab {
                tab: TabId::new("gone"),
                until: None,
                live: true,
            },
        ];
        let engine_tab = |tab: &TabId| match tab.as_str() {
            "a" => EngineTabId::from_raw(1),
            "b" => EngineTabId::from_raw(2),
            _ => None,
        };
        let holds = engine_holds(&left, engine_tab, now, 1_000.0);
        assert_eq!(holds.len(), 2);
        assert_eq!(holds[0].1.until, 31_000.0);
        assert!(holds[0].1.live);
        assert_eq!(
            holds[1].1.until,
            1_000.0 + OPEN_ENDED_HOLD.as_millis() as f64
        );
        assert!(!holds[1].1.live);
    }

    #[test]
    fn the_discards_chromium_asked_for_on_held_tabs_are_counted_for_the_sharing_period_they_happened_in()
     {
        let started = crate::telemetry::test_client::start(true);
        let field = "chrome_discards_kept_for_cli";
        let taken = |consent: Option<&Consent>| {
            ardia_telemetry::counts::take(consent)
                .get(field)
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        };
        let _scope = ControlScope::isolated();
        let first = ardia_telemetry::consent_now();
        note_discards_kept(0, first.clone());
        taken(first.as_ref());
        note_discards_kept(2, first.clone());
        assert_eq!(taken(first.as_ref()), 2);
        started
            .client
            .set_sharing(false, ardia_telemetry::SharingSource::Settings, None);
        note_discards_kept(0, ardia_telemetry::consent_now());
        started
            .client
            .set_sharing(true, ardia_telemetry::SharingSource::Settings, None);
        let next = ardia_telemetry::consent_now();
        note_discards_kept(3, next.clone());
        assert_eq!(taken(next.as_ref()), 0);
        note_discards_kept(1, next.clone());
        assert_eq!(taken(next.as_ref()), 1);
    }

    #[test]
    fn engine_keeps_only_when_the_engine_marked_every_tab() {
        assert_eq!(Pushed::Unsupported.engine_keeps(&[TabId::new("x")]), None);
        assert_eq!(Pushed::Failed.engine_keeps(&[]), Some(false));
        assert_eq!(Pushed::Marked(HashSet::new()).engine_keeps(&[]), Some(true));
        assert_eq!(
            Pushed::Marked(HashSet::new()).engine_keeps(&[TabId::new("unheld")]),
            Some(false)
        );
    }
}
