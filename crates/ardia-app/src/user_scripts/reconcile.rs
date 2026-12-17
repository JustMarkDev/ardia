use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use serde_json::Value;

use super::engine::{run_jobs, still_bound};
use super::snapshot::{Opened, open_scripts, read_snapshot, read_text};
use super::tree::Dir;
use super::{
    Applied, EngineReply, Finished, FolderState, Job, LOCK_FILE, ReplySlot, STATUS_FILE,
    STATUS_LIMIT, STATUS_VERSION, ScriptsOutcome, Shared, Target, UNFINISHED_MESSAGE,
    UserScriptsFolder, Verify, Wanted, Work, extension_path_string, format_status, scripts_targets,
};
use crate::coordinator::AppCoordinator;

fn status_temp_name() -> String {
    format!(
        ".status.json.{}.{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    )
}

enum Published {
    Done,
    Stale,
    Retry,
}

impl Shared {
    fn seed_if_needed(&self, scripts: &Dir, targets: &BTreeMap<String, Target>) {
        if std::mem::replace(&mut self.inner.lock().seeded, true) {
            return;
        }
        let parsed = read_text(scripts, STATUS_FILE, STATUS_LIMIT)
            .ok()
            .flatten()
            .and_then(|(text, _)| serde_json::from_str::<Value>(&text).ok());
        let Some(doc) = parsed.as_ref().and_then(Value::as_object) else {
            return;
        };
        if doc.get("version").and_then(Value::as_i64) != Some(STATUS_VERSION) {
            return;
        }
        let Some(generation) = doc.get("generation").and_then(Value::as_i64) else {
            return;
        };
        let Some(profiles) = doc.get("profiles").and_then(Value::as_object) else {
            return;
        };
        let mut inner = self.inner.lock();
        for (folder, target) in targets {
            let outcomes: Vec<Option<ScriptsOutcome>> = target
                .names
                .iter()
                .map(|name| profiles.get(name).and_then(ScriptsOutcome::from_json))
                .collect();
            let Some(first) = outcomes.first().and_then(Option::as_ref) else {
                continue;
            };
            if first.is_error() || outcomes.iter().any(|item| item.as_ref() != Some(first)) {
                continue;
            }
            inner.applied.insert(
                folder.clone(),
                Applied {
                    generation,
                    wanted: first.wanted(),
                    token: None,
                    engine: None,
                    outcome: first.clone(),
                },
            );
        }
    }

    fn run_engine(
        self: &Arc<Self>,
        coordinator: &Weak<AppCoordinator>,
        jobs: Vec<Job>,
    ) -> EngineReply {
        let id = {
            let mut inner = self.inner.lock();
            inner.request += 1;
            inner.request
        };
        let slot = ReplySlot {
            shared: Arc::downgrade(self),
            id,
            sent: false,
        };
        {
            let coordinator = coordinator.upgrade()?;
            let shared = Arc::downgrade(self);
            coordinator.post(move |coordinator| {
                let weak = coordinator.weak();
                let engine = coordinator.engine();
                coordinator.spawn(async move {
                    let reply = match engine {
                        Some(engine) => Some(run_jobs(&engine, &weak, &shared, jobs).await),
                        None => None,
                    };
                    slot.send(reply);
                });
            });
        }
        let mut inner = self.inner.lock();
        loop {
            if inner.stopped {
                return None;
            }
            if inner.reply.as_ref().is_some_and(|(got, _)| *got == id) {
                return inner.reply.take().and_then(|(_, reply)| reply);
            }
            self.changed.wait(&mut inner);
        }
    }

    fn publish(&self, used: &Dir, path: &str, token: &str, encoded: &str) -> Published {
        #[cfg(test)]
        let hook = self.before_publish.lock().clone();
        #[cfg(test)]
        hook.into_iter().for_each(|hook| hook());
        #[cfg(test)]
        if self
            .refused_publishes
            .try_update(
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
                |left| left.checked_sub(1),
            )
            .is_ok()
        {
            return Published::Retry;
        }
        let scripts = match open_scripts(&self.data_dir) {
            Opened::Scripts(current) => current,
            Opened::Refused(_) | Opened::Trouble(_) => return Published::Stale,
        };
        if !matches!((scripts.identity(), used.identity()), (Ok(now), Ok(then)) if now == then) {
            return Published::Stale;
        }
        let scripts = &scripts;
        let held = match scripts.lock_shared(LOCK_FILE) {
            Ok(Some(held)) => held,
            Ok(None) => return Published::Retry,
            Err(problem) => {
                log::warn!("[scripts] couldn't lock Scripts to write status.json: {problem}");
                return Published::Retry;
            }
        };
        #[cfg(test)]
        let hook = self.after_publish_lock.lock().clone();
        #[cfg(test)]
        hook.into_iter().for_each(|hook| hook());
        if !self.still_in_place(scripts) {
            return Published::Stale;
        }
        if read_snapshot(scripts, path.to_owned()).token != token {
            return Published::Stale;
        }
        if self.halted() {
            return Published::Retry;
        }
        let written = read_text(scripts, STATUS_FILE, STATUS_LIMIT)
            .ok()
            .flatten()
            .map(|(text, _)| text);
        if written.as_deref() == Some(encoded) {
            return Published::Done;
        }
        if encoded.len() as u64 > STATUS_LIMIT {
            log::warn!("[scripts] status.json would be too large");
            return Published::Retry;
        }
        if let Err(problem) =
            scripts.write_atomic(STATUS_FILE, &status_temp_name(), encoded.as_bytes())
        {
            log::warn!("[scripts] couldn't write status.json: {problem}");
            return Published::Retry;
        }
        drop(held);
        #[cfg(test)]
        let hook = self.after_publish.lock().clone();
        #[cfg(test)]
        hook.into_iter().for_each(|hook| hook());
        Published::Done
    }

    fn still_in_place(&self, scripts: &Dir) -> bool {
        let Opened::Scripts(at_path) = open_scripts(&self.data_dir) else {
            return false;
        };
        matches!(
            (at_path.identity(), scripts.identity()),
            (Ok(now), Ok(locked)) if now == locked
        )
    }

    fn snapshot(
        &self,
        targets: &BTreeMap<String, Target>,
        path: &str,
    ) -> Option<(Option<Dir>, UserScriptsFolder)> {
        let scripts = match open_scripts(&self.data_dir) {
            Opened::Scripts(scripts) => scripts,
            Opened::Refused(folder) => return Some((None, folder)),
            Opened::Trouble(error) => {
                log::warn!("[scripts] {error}");
                self.arm_retry();
                return None;
            }
        };
        self.seed_if_needed(&scripts, targets);
        let held = match scripts.lock_shared(LOCK_FILE) {
            Ok(Some(held)) => held,
            Ok(None) => {
                self.arm_retry();
                return None;
            }
            Err(problem) => {
                log::warn!("[scripts] couldn't open Scripts/.lock: {problem}");
                self.arm_retry();
                return None;
            }
        };
        let folder = read_snapshot(&scripts, path.to_owned());
        drop(held);
        Some((Some(scripts), folder))
    }

    fn plan(
        &self,
        targets: &BTreeMap<String, Target>,
        generation: i64,
        work: &Work,
        token: &str,
        outcomes: &mut BTreeMap<String, ScriptsOutcome>,
    ) -> Vec<Job> {
        let mut inner = self.inner.lock();
        let verify_live = std::mem::take(&mut inner.verify_live);
        let mut jobs = Vec::new();
        for (folder, target) in targets {
            let owed = inner.owed.contains(folder);
            let done = inner.applied.get(folder).filter(|done| {
                !owed
                    && !matches!(work, Work::Refuse { .. })
                    && done.generation == generation
                    && done.wanted == work.wanted()
            });
            let verify = match done {
                Some(done)
                    if done.token.as_deref() == Some(token)
                        && done.engine == Some(target.engine) =>
                {
                    if !verify_live {
                        outcomes.insert(folder.clone(), done.outcome.clone());
                        continue;
                    }
                    Some(Verify::Live)
                }
                Some(done) if done.token.is_none() => Some(Verify::Saved(done.outcome.clone())),
                _ => None,
            };
            jobs.push(Job {
                folder: folder.clone(),
                profile: target.profile.clone(),
                engine: target.engine,
                work: work.clone(),
                verify,
                owed,
            });
        }
        jobs
    }

    pub(super) fn still_bound_results(
        &self,
        coordinator: &Weak<AppCoordinator>,
        targets: &BTreeMap<String, Target>,
        results: Vec<(String, Finished)>,
    ) -> Vec<(String, Finished)> {
        let Some(coordinator) = coordinator.upgrade() else {
            return Vec::new();
        };
        let state = coordinator.store().snapshot();
        let (kept, moved): (Vec<_>, Vec<_>) = results.into_iter().partition(|(folder, _)| {
            targets.get(folder).is_some_and(|target| {
                still_bound(
                    &state,
                    coordinator.engine_profile(&target.profile),
                    &target.profile,
                    folder,
                    target.engine,
                )
            })
        });
        if !moved.is_empty() {
            let mut inner = self.inner.lock();
            inner.dirty = true;
            for (folder, finished) in moved {
                if finished.owes_disable {
                    inner.owed.insert(folder);
                }
            }
        }
        kept
    }

    fn record(
        &self,
        results: Vec<(String, Finished)>,
        targets: &BTreeMap<String, Target>,
        generation: i64,
        wanted: Wanted,
        token: &str,
        outcomes: &mut BTreeMap<String, ScriptsOutcome>,
    ) -> bool {
        let mut inner = self.inner.lock();
        let mut transient = false;
        for (folder, finished) in results {
            transient |= finished.retry;
            if finished.owes_disable {
                inner.owed.insert(folder.clone());
            } else {
                inner.owed.remove(&folder);
            }
            if !finished.outcome.is_error() {
                inner.applied.insert(
                    folder.clone(),
                    Applied {
                        generation,
                        wanted,
                        token: Some(token.to_owned()),
                        engine: targets.get(&folder).map(|target| target.engine),
                        outcome: finished.outcome.clone(),
                    },
                );
            } else if !finished.retry {
                inner.applied.remove(&folder);
            }
            outcomes.insert(folder, finished.outcome);
        }
        inner.verify_live |= transient;
        transient
    }

    pub(super) fn pass(self: &Arc<Self>, coordinator: &Weak<AppCoordinator>) {
        self.inner.lock().passes += 1;
        let Some(targets) = coordinator
            .upgrade()
            .filter(|coordinator| coordinator.program_control_on())
            .map(|coordinator| scripts_targets(&coordinator, &coordinator.store().snapshot()))
        else {
            return;
        };
        if self.halted() {
            return;
        }
        let path = extension_path_string(&self.data_dir);
        let Some((scripts, folder)) = self.snapshot(&targets, &path) else {
            return;
        };
        let (generation, work) = match &folder.state {
            FolderState::Empty => {
                self.clear_retry();
                return;
            }
            FolderState::Pending { generation } => (generation.unwrap_or(0), None),
            FolderState::Absent { generation, path } => {
                (*generation, Some(Work::Unload(path.clone())))
            }
            FolderState::Invalid {
                generation,
                path,
                error,
            } => (
                *generation,
                Some(Work::Refuse {
                    path: path.clone(),
                    error: error.clone(),
                }),
            ),
            FolderState::Ready { generation, path } => {
                (*generation, Some(Work::Load(path.clone())))
            }
        };
        let mut outcomes: BTreeMap<String, ScriptsOutcome> = BTreeMap::new();
        let mut transient = false;
        match work {
            None => {
                for folder in targets.keys() {
                    outcomes.insert(
                        folder.clone(),
                        ScriptsOutcome::Error(UNFINISHED_MESSAGE.into()),
                    );
                }
            }
            Some(work) => {
                let jobs = self.plan(&targets, generation, &work, &folder.token, &mut outcomes);
                if !jobs.is_empty() {
                    let asked = jobs.len();
                    let Some(results) = self.run_engine(coordinator, jobs) else {
                        return;
                    };
                    let results = self.still_bound_results(coordinator, &targets, results);
                    let cut_short = results.len() < asked;
                    transient = self.record(
                        results,
                        &targets,
                        generation,
                        work.wanted(),
                        &folder.token,
                        &mut outcomes,
                    );
                    if cut_short {
                        return;
                    }
                }
            }
        }
        if self.halted() {
            return;
        }
        let Some(scripts) = scripts else {
            self.clear_retry();
            return;
        };
        let statuses: BTreeMap<String, ScriptsOutcome> = targets
            .iter()
            .filter_map(|(folder, target)| outcomes.get(folder).map(|outcome| (target, outcome)))
            .flat_map(|(target, outcome)| {
                target
                    .names
                    .iter()
                    .map(move |name| (name.clone(), outcome.clone()))
            })
            .collect();
        let encoded = format_status(generation, &statuses);
        match self.publish(&scripts, &path, &folder.token, &encoded) {
            Published::Done if !transient => self.clear_retry(),
            Published::Stale => {
                self.inner.lock().dirty = true;
                self.changed.notify_all();
            }
            Published::Done | Published::Retry => {
                self.arm_retry();
            }
        }
    }
}
