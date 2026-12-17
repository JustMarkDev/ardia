use std::sync::{Arc, Weak};

use ardia_engine::{BrowserEngine, EngineProfileId, Services};
use ardia_state::{BrowserState, ProfileId};
use serde_json::Value;

use super::{
    BLOCKED_MESSAGE, Finished, Job, PROFILE_MOVED_MESSAGE, PROFILE_UNREADY_MESSAGE, ScriptsOutcome,
    Shared, Verify, Work,
};
use crate::coordinator::AppCoordinator;

fn without_private(path: &str) -> &str {
    path.strip_prefix("/private")
        .filter(|rest| {
            rest.starts_with("/tmp/") || rest.starts_with("/var/") || rest.starts_with("/etc/")
        })
        .unwrap_or(path)
}

fn loaded_from(ext: &Value, path: &str) -> bool {
    ext.get("path")
        .and_then(Value::as_str)
        .is_some_and(|loaded| {
            !loaded.is_empty() && without_private(loaded) == without_private(path)
        })
}

async fn list_extensions(
    engine: &Arc<dyn BrowserEngine>,
    profile: &str,
) -> Result<Vec<Value>, String> {
    let reply = Services::new(engine.as_ref(), profile)
        .extensions()
        .list()
        .await
        .map_err(|e| e.to_string())?;
    Ok(reply
        .get("extensions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Live {
    Enabled,
    Disabled,
    Blocked,
    Absent,
}

fn live_state(list: &[Value], path: &str) -> Live {
    match list.iter().find(|ext| loaded_from(ext, path)) {
        None => Live::Absent,
        Some(ext) if ext.get("blockedByPolicy") == Some(&Value::Bool(true)) => Live::Blocked,
        Some(ext) if ext.get("enabled") == Some(&Value::Bool(true)) => Live::Enabled,
        Some(_) => Live::Disabled,
    }
}

async fn load_in_profile(
    engine: &Arc<dyn BrowserEngine>,
    profile: &str,
    path: &str,
    halted: &dyn Fn() -> bool,
    moved: &dyn Fn() -> bool,
    owed: bool,
) -> Option<Finished> {
    let list = match list_extensions(engine, profile).await {
        Ok(list) => list,
        Err(error) => return Some(Finished::engine_failed(error).owing_disable(owed)),
    };
    if halted() {
        return None;
    }
    let disable = owed || live_state(&list, path) == Live::Disabled;
    let installed = match Services::new(engine.as_ref(), profile)
        .extensions()
        .install(path)
        .await
    {
        Ok(reply) => reply,
        Err(error) => {
            return Some(
                Finished::settled(ScriptsOutcome::Error(error.to_string())).owing_disable(disable),
            );
        }
    };
    let Some(id) = installed.get("id").and_then(Value::as_str) else {
        return Some(
            Finished::settled(ScriptsOutcome::Error("The extension didn't load.".into()))
                .owing_disable(disable),
        );
    };
    if disable {
        return disable_new_copy(engine, profile, id, moved, owed).await;
    }
    if halted() {
        return None;
    }
    let after = match list_extensions(engine, profile).await {
        Ok(list) => list,
        Err(error) => return Some(Finished::engine_failed(error)),
    };
    let Some(loaded) = after
        .iter()
        .find(|ext| ext.get("id").and_then(Value::as_str) == Some(id))
    else {
        return Some(Finished::settled(ScriptsOutcome::Error(
            "The extension didn't load.".into(),
        )));
    };
    if loaded.get("blockedByPolicy") == Some(&Value::Bool(true)) {
        let message = loaded
            .get("errors")
            .and_then(Value::as_array)
            .and_then(|errors| errors.first())
            .and_then(Value::as_str)
            .unwrap_or(BLOCKED_MESSAGE);
        return Some(Finished::settled(ScriptsOutcome::Error(message.to_owned())));
    }
    if loaded.get("enabled") == Some(&Value::Bool(true)) {
        return Some(Finished::settled(ScriptsOutcome::Ok));
    }
    let state = loaded
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("UNKNOWN");
    Some(Finished::settled(if state == "DISABLED" {
        ScriptsOutcome::Disabled
    } else {
        ScriptsOutcome::Error(format!("The extension is {}.", state.to_lowercase()))
    }))
}

async fn disable_new_copy(
    engine: &Arc<dyn BrowserEngine>,
    profile: &str,
    id: &str,
    moved: &dyn Fn() -> bool,
    owed: bool,
) -> Option<Finished> {
    let moved_away = || Some(Finished::engine_failed(PROFILE_MOVED_MESSAGE).owing_disable(true));
    if moved() {
        return moved_away();
    }
    if let Err(error) = Services::new(engine.as_ref(), profile)
        .extensions()
        .set_enabled(id, false)
        .await
    {
        return Some(
            Finished::engine_failed(format!(
                "The new copy loaded but couldn't be kept disabled: {error}"
            ))
            .owing_disable(true),
        );
    }
    if moved() {
        return moved_away();
    }
    let after = match list_extensions(engine, profile).await {
        Ok(list) => list,
        Err(error) => return Some(Finished::engine_failed(error).owing_disable(true)),
    };
    let finished = match after
        .iter()
        .find(|ext| ext.get("id").and_then(Value::as_str) == Some(id))
    {
        Some(loaded) if loaded.get("blockedByPolicy") == Some(&Value::Bool(true)) => {
            Finished::settled(ScriptsOutcome::Error(BLOCKED_MESSAGE.to_owned())).owing_disable(owed)
        }
        Some(loaded) if loaded.get("enabled") != Some(&Value::Bool(true)) => {
            Finished::settled(ScriptsOutcome::Disabled)
        }
        Some(_) => {
            Finished::engine_failed("The new copy couldn't be kept disabled.").owing_disable(true)
        }
        None => Finished::engine_failed("The new copy didn't show up after it was disabled.")
            .owing_disable(true),
    };
    Some(finished)
}

async fn unload_in_profile(
    engine: &Arc<dyn BrowserEngine>,
    profile: &str,
    path: &str,
    halted: &dyn Fn() -> bool,
) -> Option<Finished> {
    let list = match list_extensions(engine, profile).await {
        Ok(list) => list,
        Err(error) => return Some(Finished::engine_failed(error)),
    };
    for ext in list.iter().filter(|ext| loaded_from(ext, path)) {
        if halted() {
            return None;
        }
        if let Some(id) = ext.get("id").and_then(Value::as_str)
            && let Err(error) = Services::new(engine.as_ref(), profile)
                .extensions()
                .uninstall(id)
                .await
        {
            return Some(Finished::engine_failed(error.to_string()));
        }
    }
    Some(Finished::settled(ScriptsOutcome::Removed))
}

fn verified(list: &[Value], path: &str, verify: &Verify, work: &Work) -> Option<ScriptsOutcome> {
    let live = live_state(list, path);
    match (verify, work, live) {
        (Verify::Saved(ScriptsOutcome::Ok), _, Live::Enabled) => Some(ScriptsOutcome::Ok),
        (Verify::Saved(ScriptsOutcome::Disabled), _, Live::Disabled) => {
            Some(ScriptsOutcome::Disabled)
        }
        (Verify::Saved(ScriptsOutcome::Removed), _, Live::Absent) => Some(ScriptsOutcome::Removed),
        (Verify::Live, Work::Load(_), Live::Enabled) => Some(ScriptsOutcome::Ok),
        (Verify::Live, Work::Load(_), Live::Disabled) => Some(ScriptsOutcome::Disabled),
        (Verify::Live, Work::Unload(_), Live::Absent) => Some(ScriptsOutcome::Removed),
        _ => None,
    }
}

fn with_unload_error(unloaded: Finished, refused: &str) -> Finished {
    let outcome = match unloaded.outcome {
        ScriptsOutcome::Error(error) => ScriptsOutcome::Error(format!(
            "{refused} (and the loaded copy couldn't be removed: {error})"
        )),
        _ => ScriptsOutcome::Error(refused.to_owned()),
    };
    Finished {
        outcome,
        ..unloaded
    }
}

pub(super) async fn run_jobs(
    engine: &Arc<dyn BrowserEngine>,
    coordinator: &Weak<AppCoordinator>,
    shared: &Weak<Shared>,
    jobs: Vec<Job>,
) -> Vec<(String, Finished)> {
    let halted = || {
        shared.upgrade().is_none_or(|shared| shared.halted())
            || !coordinator
                .upgrade()
                .is_some_and(|coordinator| coordinator.program_control_on())
    };
    let mut results = Vec::with_capacity(jobs.len());
    for job in jobs {
        if halted() {
            break;
        }
        let moved = || {
            let moved = !job_still_bound(coordinator, &job);
            if moved {
                replan(shared);
            }
            moved
        };
        if moved() {
            continue;
        }
        let Some(dir) = coordinator
            .upgrade()
            .and_then(|coordinator| coordinator.service_profile_dir(&job.profile))
        else {
            let unready = Finished::engine_failed(PROFILE_UNREADY_MESSAGE).owing_disable(job.owed);
            results.push((job.folder, unready));
            continue;
        };
        let stop = || halted() || moved();
        let Some(finished) = run_job(engine, &job, &dir, &stop, &moved).await else {
            break;
        };
        results.push((job.folder, finished));
    }
    results
}

fn job_still_bound(coordinator: &Weak<AppCoordinator>, job: &Job) -> bool {
    coordinator.upgrade().is_some_and(|coordinator| {
        still_bound(
            &coordinator.store().snapshot(),
            coordinator.engine_profile(&job.profile),
            &job.profile,
            &job.folder,
            job.engine,
        )
    })
}

pub(super) fn still_bound(
    state: &BrowserState,
    bound: Option<EngineProfileId>,
    profile: &ProfileId,
    folder: &str,
    engine: EngineProfileId,
) -> bool {
    bound == Some(engine) && crate::reconcile::canonical_profile_folder(state, profile) == folder
}

fn replan(shared: &Weak<Shared>) {
    if let Some(shared) = shared.upgrade() {
        shared.inner.lock().dirty = true;
        shared.changed.notify_all();
    }
}

async fn run_job(
    engine: &Arc<dyn BrowserEngine>,
    job: &Job,
    dir: &str,
    halted: &dyn Fn() -> bool,
    moved: &dyn Fn() -> bool,
) -> Option<Finished> {
    if let Some(verify) = job.verify.as_ref() {
        match list_extensions(engine, dir).await {
            Ok(list) => {
                if let Some(outcome) = verified(&list, job.work.path(), verify, &job.work) {
                    return Some(Finished::settled(outcome));
                }
            }
            Err(error) => return Some(Finished::engine_failed(error)),
        }
        if halted() {
            return None;
        }
    }
    match &job.work {
        Work::Load(path) => load_in_profile(engine, dir, path, halted, moved, job.owed).await,
        Work::Unload(path) | Work::Refuse { path, .. } => {
            let unloaded = unload_in_profile(engine, dir, path, halted).await?;
            let owes = job.owed && unloaded.outcome != ScriptsOutcome::Removed;
            let finished = match &job.work {
                Work::Refuse { error, .. } => with_unload_error(unloaded, error),
                _ => unloaded,
            };
            Some(finished.owing_disable(owes))
        }
    }
}
