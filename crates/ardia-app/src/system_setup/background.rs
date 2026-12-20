use ardia_ui::{OnboardingSystem, OnboardingSystemChoice};
use parking_lot::{Condvar, Mutex};

use super::PlatformSystem;

#[derive(Default)]
struct ProbeCache {
    probing: bool,
    generation: u64,
    queued_apply: u64,
    published_apply: u64,
    answer: Option<OnboardingSystem>,
}

impl ProbeCache {
    fn refreshed(&mut self, generation: u64, answer: OnboardingSystem) {
        self.probing = false;
        if self.generation == generation {
            self.answer = Some(answer);
        }
    }

    fn queue_apply(&mut self) -> u64 {
        self.queued_apply += 1;
        self.queued_apply
    }

    fn applied(&mut self, sequence: u64, answer: OnboardingSystem) {
        if sequence > self.published_apply {
            self.published_apply = sequence;
            self.generation += 1;
            self.answer = Some(answer);
        }
    }
}

static PROBED: Mutex<ProbeCache> = Mutex::new(ProbeCache {
    probing: false,
    generation: 0,
    queued_apply: 0,
    published_apply: 0,
    answer: None,
});
static ANSWER: Condvar = Condvar::new();

fn refresh() {
    let generation = {
        let mut cache = PROBED.lock();
        if std::mem::replace(&mut cache.probing, true) {
            return;
        }
        cache.generation
    };
    let started = crate::counted::thread_under(
        "ardia-default-browser",
        crate::counted::token(),
        move || {
            let answer = crate::system_setup::probe(&PlatformSystem);
            PROBED.lock().refreshed(generation, answer);
            ANSWER.notify_all();
        },
    );
    if started.is_err() {
        PROBED.lock().probing = false;
        ANSWER.notify_all();
    }
}

const FIRST_ANSWER_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);

pub fn probed() -> OnboardingSystem {
    refresh();
    let mut cache = PROBED.lock();
    ANSWER.wait_while_for(
        &mut cache,
        |cache| cache.answer.is_none() && cache.probing,
        FIRST_ANSWER_WAIT,
    );
    cache.answer.unwrap_or_default()
}

pub fn apply(choice: OnboardingSystemChoice, allowed: bool, data_dir: Option<std::path::PathBuf>) {
    let sequence = PROBED.lock().queue_apply();
    let started = crate::counted::thread_under(
        "ardia-default-browser",
        crate::counted::token(),
        move || {
            let calls = PlatformSystem;
            let before = crate::system_setup::probe(&calls);
            let applied = crate::system_setup::apply(&calls, choice, before, allowed);
            let asked_for_trial =
                allowed && choice.set_default && choice.trial && !before.is_default;
            let became_default = applied.became_default
                || (asked_for_trial && super::driver::confirmed_default(&calls));
            if became_default
                && choice.trial
                && let Some(dir) = data_dir
            {
                crate::onboarding_doc::record_trial(&dir, ardia_state::store::now_ms());
            }
            let answer = crate::system_setup::probe(&calls);
            PROBED.lock().applied(sequence, answer);
            ANSWER.notify_all();
        },
    );
    if let Err(problem) = started {
        log::warn!("[system] the default-browser choice wasn't applied: {problem}");
    }
}

#[cfg(test)]
#[test]
fn an_older_apply_cannot_overwrite_a_newer_default_status() {
    let mut cache = ProbeCache::default();
    let is_default = OnboardingSystem {
        is_default: true,
        ..OnboardingSystem::default()
    };
    let old_answer = OnboardingSystem::default();

    let older = cache.queue_apply();
    let newer = cache.queue_apply();
    cache.applied(newer, is_default);
    let published = cache.generation;
    cache.applied(older, old_answer);
    assert_eq!(cache.answer, Some(is_default));
    assert_eq!(cache.generation, published);
}

#[cfg(test)]
#[test]
fn a_refresh_started_before_apply_cannot_overwrite_its_result() {
    let mut cache = ProbeCache {
        probing: true,
        ..ProbeCache::default()
    };
    let stale = cache.generation;
    let is_default = OnboardingSystem {
        is_default: true,
        ..OnboardingSystem::default()
    };
    let not_default = OnboardingSystem::default();

    let apply = cache.queue_apply();
    cache.applied(apply, is_default);
    cache.refreshed(stale, not_default);
    assert!(!cache.probing);
    assert_eq!(cache.answer, Some(is_default));

    cache.refreshed(cache.generation, not_default);
    assert_eq!(cache.answer, Some(not_default));
}

#[cfg(test)]
#[test]
fn the_desktop_probe_answers_without_a_dock_and_matches_system_probe_login() {
    use crate::system_setup::{LoginStatus, SystemCalls, login_status_from_probe, probe};

    let calls = PlatformSystem;
    assert_eq!(calls.in_dock(), None);
    assert_eq!(calls.login_status(), login_status_from_probe());
    let probed = probe(&calls);
    assert!(!probed.dock_available);
    assert_eq!(
        probed.login_enabled,
        login_status_from_probe() == LoginStatus::Enabled
    );
}
