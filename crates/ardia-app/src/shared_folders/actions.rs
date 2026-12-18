use super::*;
use crate::sync_engine::actions::ActionContext;
use ardia_ui::sync_api::SyncAnswer;

fn folders_of(engine: &ActionContext) -> Option<Arc<SharedFolders>> {
    engine
        .on_main(crate::sync_engine::ui_bridge::shared_folders)
        .flatten()
}

fn ask(
    engine: &ActionContext,
    window: &ardia_state::WindowId,
    question: ardia_ui::Confirmation,
) -> bool {
    let window = window.clone();
    let Some(reply) = engine.on_main(move |c| c.ask_in_window(&window, question)) else {
        return false;
    };
    ardia_profile::strict::blocking(ardia_profile::strict::Blocking::Ipc);
    futures::executor::block_on(reply).unwrap_or(false)
}

fn toast(
    engine: &ActionContext,
    window: &ardia_state::WindowId,
    title: &str,
    message: Option<&str>,
    icon: &str,
) {
    let now = ardia_state::store::now_ms();
    let text = match message {
        Some(message) => format!("{title}\n{message}"),
        None => title.to_owned(),
    };
    let toast = ardia_state::windows::Toast {
        id: ardia_ui::popovers::toast::next_toast_id(),
        kind: ardia_state::windows::ToastKind::Info,
        message: text,
        action: None,
        icon: Some(icon.to_owned()),
        created_at: now,
        expires_at: Some(now + ardia_ui::popovers::toast::TOAST_ACTION_MS),
    };
    let _ = engine.host().dispatch(Action::PushToast {
        window: window.clone(),
        toast,
    });
}

fn choose_parent(
    engine: &ActionContext,
    folders: &SharedFolders,
    window: &ardia_state::WindowId,
) -> Option<String> {
    let (location, icloud) = folders.location();
    if icloud {
        return Some(location.to_string_lossy().into_owned());
    }
    let question = sharing::parent_question();
    if !ask(engine, window, question) {
        return None;
    }
    crate::sync_engine::actions::platform::pick_folder(engine, None, "Use Folder", None)
}

fn group_label(s: &BrowserState, group: &GroupId) -> String {
    s.groups
        .get(group)
        .map(|g| sf::group_name(g))
        .unwrap_or_default()
}

pub fn add_shared_folder(engine: &ActionContext, window: &ardia_state::WindowId) -> SyncAnswer {
    let Some(folders) = folders_of(engine) else {
        return SyncAnswer::Flag(false);
    };
    let state = engine.host().state();
    let Some(w) = state
        .windows
        .get(window)
        .filter(|w| w.kind == WindowKind::Main && !w.profile_id.is_incognito())
    else {
        return SyncAnswer::Flag(false);
    };
    let profile = w.profile_id.clone();
    let (location, icloud) = folders.location();
    let start = if icloud {
        Some(location.to_string_lossy().into_owned())
    } else {
        choose_parent(engine, &folders, window)
    };
    let Some(start) = start else {
        return SyncAnswer::Flag(false);
    };
    let Some(picked) =
        crate::sync_engine::actions::platform::pick_folder(engine, Some(start), "Add Folder", None)
    else {
        return SyncAnswer::Flag(false);
    };
    let found = match resolve(&picked) {
        Ok(found) => found,
        Err(problem) => {
            toast(
                engine,
                window,
                "Couldn’t add this folder",
                Some(&problem.text()),
                "exclamationmark.icloud",
            );
            return SyncAnswer::Failed(problem.text());
        }
    };
    let state = engine.host().state();
    if state.windows.get(window).map(|w| &w.profile_id) != Some(&profile) {
        return SyncAnswer::Flag(false);
    }
    if let Some(key) = folders.bound_at(&profile, &found) {
        let shown = state
            .groups
            .values()
            .find(|g| g.profile_id == profile && g.pinned && g.pin_key() == key)
            .map(|g| sf::group_name(g))
            .unwrap_or_else(|| last_component(&found.path));
        toast(
            engine,
            window,
            &format!("“{shown}” is already in your sidebar"),
            None,
            "person.2",
        );
        folders.schedule(&profile, &key, Duration::ZERO);
        return SyncAnswer::Done;
    }
    let name = Path::new(&found.path).file_name().map_or_else(
        || "Shared Folder".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    let store = engine.host().store().clone();
    let window_id = window.clone();
    let made = engine
        .on_main(move |c| {
            let s = store.snapshot();
            let (next, group) = with_shared_group(
                &s,
                &window_id,
                &name,
                store.ids(),
                ardia_state::store::now_ms(),
            )?;
            c.store.replace(next);
            let key = c.store.snapshot().groups.get(&group)?.pin_key().to_owned();
            Some(key)
        })
        .flatten();
    let Some(key) = made else {
        return SyncAnswer::Flag(false);
    };
    if !folders.bind(&profile, &key, &found.path, Some(found.identity)) {
        return SyncAnswer::Failed(SAVE_FAILED.to_owned());
    }
    folders.round(&profile, &key);
    SyncAnswer::Done
}

fn share_failed(
    engine: &ActionContext,
    window: &ardia_state::WindowId,
    reason: String,
) -> SyncAnswer {
    toast(
        engine,
        window,
        "Couldn’t share this folder",
        Some(&reason),
        "exclamationmark.icloud",
    );
    SyncAnswer::Failed(reason)
}

pub fn share_folder(
    engine: &ActionContext,
    window: &ardia_state::WindowId,
    group: &GroupId,
) -> SyncAnswer {
    let Some(folders) = folders_of(engine) else {
        return SyncAnswer::Flag(false);
    };
    let state = engine.host().state();
    let Some(g) = state
        .groups
        .get(group)
        .filter(|g| g.pinned && g.parent_id.is_none() && !g.profile_id.is_incognito())
        .cloned()
    else {
        return SyncAnswer::Flag(false);
    };
    let key = g.pin_key().to_owned();
    let label = group_label(&state, group);
    if folders.bound(&g.profile_id, &key).is_none() {
        let Some(parent) = choose_parent(engine, &folders, window) else {
            return SyncAnswer::Flag(false);
        };
        let (parent, parent_identity) = match sharing::parent(folders.as_ref(), parent) {
            Ok(parent) => parent,
            Err(problem) => return share_failed(engine, window, problem.text()),
        };
        let made = match create(
            &parent,
            parent_identity,
            if label.is_empty() {
                "Shared Folder"
            } else {
                &label
            },
        ) {
            Ok(made) => made,
            Err(problem) => return share_failed(engine, window, problem.text()),
        };
        match folders.bind_if_unbound(&g.profile_id, &key, &made) {
            Binding::Bound => {}
            Binding::AlreadyBound => {
                discard(&made);
            }
            Binding::NotSaved => return SyncAnswer::Failed(SAVE_FAILED.to_owned()),
        }
    }
    folders.round(&g.profile_id, &key);
    if folders.save_failed() {
        return SyncAnswer::Failed(SAVE_FAILED.to_owned());
    }
    let Some(folder) = folders.bound(&g.profile_id, &key) else {
        return SyncAnswer::Flag(false);
    };
    let state_now = folders.sync_state(&g.profile_id, key);
    match state_now {
        Some(SharedFolderState::Synced) | Some(SharedFolderState::Waiting(_)) => {}
        other => {
            let reason = match other {
                Some(SharedFolderState::Error(e)) => e,
                Some(SharedFolderState::Missing) => {
                    "Its folder can’t be found any more. Stop syncing it, then share it again."
                        .to_owned()
                }
                _ => "Its links aren’t in the folder yet. Try again in a moment.".to_owned(),
            };
            toast(
                engine,
                window,
                "Couldn’t share this folder yet",
                Some(&reason),
                "exclamationmark.icloud",
            );
            return SyncAnswer::Failed(reason);
        }
    }
    sharing::share(engine, window, &folder.path)
}

pub fn reveal_group_folder(engine: &ActionContext, group: &GroupId) -> SyncAnswer {
    let Some(folders) = folders_of(engine) else {
        return SyncAnswer::Flag(false);
    };
    let Some((_, _, folder)) = shared_group_of(&engine.host().state(), &folders, group) else {
        return SyncAnswer::Flag(false);
    };
    crate::sync_engine::actions::platform::reveal(&folder.path);
    SyncAnswer::Done
}

pub const SAVE_FAILED: &str = "Ardia couldn’t save that change to your shared folders. Try again.";

pub fn stop_syncing_group(engine: &ActionContext, group: &GroupId) -> SyncAnswer {
    let Some(folders) = folders_of(engine) else {
        return SyncAnswer::Flag(false);
    };
    let Some((profile, key, _)) = shared_group_of(&engine.host().state(), &folders, group) else {
        return SyncAnswer::Flag(false);
    };
    if !folders.unbind(&profile, &key) {
        return SyncAnswer::Failed(SAVE_FAILED.to_owned());
    }
    SyncAnswer::Done
}

pub fn removal_question(
    s: &BrowserState,
    folders: &SharedFolders,
    group: &GroupId,
) -> Option<ardia_ui::Confirmation> {
    let (_, _, folder) = shared_group_of(s, folders, group)?;
    let name = Some(group_label(s, group))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "this folder".to_owned());
    Some(ardia_ui::Confirmation {
        title: format!("Remove “{name}” from the Sidebar?"),
        message: format!(
            "The folder stays in {}, with every link in it, and the people you shared it with keep it. Ardia only stops syncing it on this Mac.",
            folder_label(&folder.path)
        ),
        confirm: "Remove".into(),
        destructive: true,
    })
}

thread_local! {
    #[cfg(test)]
    pub(super) static SCRIPTED_REMOVAL: std::cell::Cell<Option<(bool, usize)>> = const { std::cell::Cell::new(None) };
    static REMOVAL_CONFIRMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn removed_group(action: &Action, s: &BrowserState) -> Option<GroupId> {
    let group = match action {
        Action::Ungroup { group }
        | Action::CloseGroup { group }
        | Action::DeleteGroup { group } => group.clone(),
        Action::UpdateGroup { group, patch } if patch.pinned == Some(false) => group.clone(),
        Action::MoveGroupToWindow { group, .. } | Action::MoveGroupToProfile { group, .. } => {
            group.clone()
        }
        _ => return None,
    };
    s.groups
        .get(&group)
        .filter(|g| g.pinned && g.parent_id.is_none())
        .map(|g| g.id.clone())
}

impl AppCoordinator {
    pub(crate) fn guard_shared_removal(&self, action: &Action) -> bool {
        if REMOVAL_CONFIRMED.with(std::cell::Cell::get)
            || crate::sync_engine::pin_choices::writing_from_sync()
        {
            return false;
        }
        let state = self.store.snapshot();
        let Some(group) = removed_group(action, &state) else {
            return false;
        };
        let Some(folders) = crate::sync_engine::ui_bridge::shared_folders(self) else {
            return self.hold_removal_until_folders_are_known(action);
        };
        if crate::close_warnings::warnings_paused() && folders.take_confirmed_removal(&group) {
            self.remove_confirmed(&folders, &group, action.clone());
            return true;
        }
        folders.take_confirmed_removal(&group);
        let Some(question) = removal_question(&state, &folders, &group) else {
            return false;
        };
        let Some(window) = state.groups.get(&group).map(|g| g.window_id.clone()) else {
            return false;
        };
        let reply = self.ask_removal(&window, question);
        let action = action.clone();
        let me = self.weak();
        let consent = ardia_telemetry::counts::consent_in_scope();
        self.spawn(ardia_telemetry::counts::counting_in(consent, async move {
            if !reply.await.unwrap_or(false) {
                return;
            }
            let Some(me) = me.upgrade() else { return };
            me.remove_confirmed(&folders, &group, action);
        }));
        true
    }

    fn ask_removal(
        &self,
        window: &ardia_state::WindowId,
        question: ardia_ui::Confirmation,
    ) -> futures::channel::oneshot::Receiver<bool> {
        #[cfg(test)]
        if let Some((answer, asked)) = SCRIPTED_REMOVAL.get() {
            SCRIPTED_REMOVAL.set(Some((answer, asked + 1)));
            let (sender, reply) = futures::channel::oneshot::channel();
            let _ = sender.send(answer);
            return reply;
        }
        self.ask_in_window(window, question)
    }

    pub(crate) fn remove_confirmed(
        &self,
        folders: &SharedFolders,
        group: &GroupId,
        action: Action,
    ) -> Removal {
        folders.remove_then_detach(group, || {
            REMOVAL_CONFIRMED.with(|c| c.set(true));
            let done = self.dispatch_action(action);
            REMOVAL_CONFIRMED.with(|c| c.set(false));
            done
        })
    }

    fn hold_removal_until_folders_are_known(&self, action: &Action) -> bool {
        if !crate::sync_engine::ui_bridge::can_build(self) {
            return false;
        }
        ardia_telemetry::counts::count("shared_folder_removals_held_for_cold_init");
        let action = action.clone();
        let me = self.weak();
        let consent = ardia_telemetry::counts::consent_in_scope();
        crate::sync_engine::ui_bridge::when_ready(self, move |engine| {
            let Some(me) = me.upgrade() else { return };
            if engine.is_none() || crate::sync_engine::ui_bridge::shared_folders(&me).is_none() {
                log::info!("[shared-folders] sync didn't start, so the held removal is dropped");
                return;
            }
            let held =
                ardia_telemetry::counts::counting_under(consent, || me.dispatch_action(action));
            if let Err(problem) = held {
                log::debug!("[shared-folders] the held removal changed nothing: {problem}");
            }
        });
        true
    }
}
