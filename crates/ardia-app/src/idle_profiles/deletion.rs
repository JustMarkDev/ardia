use std::path::PathBuf;

use ardia_engine::EngineProfileId;
use ardia_state::windows::ToastKind;
use ardia_state::{BrowserState, ProfileId};
use futures::channel::oneshot::Receiver;

use super::folders::{data_folder, same_folder_in};
use super::same_folder;
use crate::coordinator::AppCoordinator;

pub(crate) const DELETE_PROFILE_DATA: &str = "ac_profile_data_delete";

pub(crate) struct ProfileFolder {
    pub name: String,
    pub current_engine: Option<EngineProfileId>,
    pub shared: bool,
    pub stays: bool,
}

struct FolderUse {
    name: String,
    data: Option<PathBuf>,
    current_engine: Option<EngineProfileId>,
    orphaned: Vec<(String, EngineProfileId)>,
    others: Vec<(String, Option<EngineProfileId>)>,
}

impl FolderUse {
    fn compare_on_disk(self) -> ProfileFolder {
        let same = |a: &str, b: &str| same_folder_in(self.data.as_deref(), a, b);
        let owner = match self.current_engine {
            Some(id) => Some((self.name.clone(), id)),
            None => self
                .orphaned
                .iter()
                .find(|(folder, _)| same(folder, &self.name))
                .cloned(),
        };
        let shared = self.others.iter().any(|(folder, engine)| {
            same(folder, &self.name)
                || owner
                    .as_ref()
                    .is_some_and(|(owned, id)| *engine == Some(*id) || same(folder, owned))
        });
        ProfileFolder {
            stays: shared || self.name == "Default",
            current_engine: owner.map(|(_, id)| id),
            name: self.name,
            shared,
        }
    }
}

impl AppCoordinator {
    fn folder_use(&self, state: &BrowserState, profile: &ProfileId) -> FolderUse {
        let folder_of = |id| crate::reconcile::canonical_profile_folder(state, id);
        let others = state.profiles.keys().filter(|other| *other != profile);
        FolderUse {
            name: folder_of(profile),
            data: self
                .engine()
                .and_then(|engine| data_folder(engine.as_ref())),
            current_engine: self.engine_profile(profile),
            others: others
                .map(|other| (folder_of(other), self.engine_profile(other)))
                .collect(),
            orphaned: self
                .bridge
                .lock()
                .lifecycle
                .profiles
                .orphaned
                .iter()
                .map(|(folder, id)| (folder.clone(), *id))
                .collect(),
        }
    }

    pub(crate) fn profile_folder(
        &self,
        state: &BrowserState,
        profile: &ProfileId,
    ) -> ProfileFolder {
        self.folder_use(state, profile).compare_on_disk()
    }

    pub(crate) fn profile_data_stays(&self, profile: &ProfileId) -> Receiver<bool> {
        let folder = self.folder_use(&self.store().snapshot(), profile);
        let (answer, reply) = futures::channel::oneshot::channel();
        let started = crate::counted::thread_under(
            "ardia-profile-folder",
            crate::counted::token(),
            move || {
                let _ = answer.send(folder.compare_on_disk().stays);
            },
        );
        if let Err(problem) = started {
            log::warn!("couldn't check a profile's folder: {problem}");
        }
        reply
    }

    pub(crate) fn delete_engine_profile(
        &self,
        engine_profile: Option<EngineProfileId>,
        folder: &str,
        name: String,
    ) {
        if let Some(profile) = engine_profile {
            self.bridge
                .lock()
                .lifecycle
                .profiles
                .orphaned
                .retain(|_, current| *current != profile);
            self.close_blocker_for_profile(profile);
        }
        let Some(engine) = self.engine() else {
            return;
        };
        let recorded = engine_profile
            .and_then(|profile| engine.profile_info(profile).ok())
            .and_then(|info| {
                let name = std::path::Path::new(&info.path).file_name()?.to_str()?;
                same_folder(name, folder, Some(engine.as_ref())).then(|| name.to_owned())
            });
        let folder = recorded.as_deref().unwrap_or(folder);
        let args = serde_json::json!({ "folder": folder }).to_string();
        let reply = engine.call_service(DELETE_PROFILE_DATA, "", &args);
        let me = self.weak();
        let consent = crate::counted::token();
        self.spawn(async move {
            let left = match reply.await {
                Ok(answer) if answer["deleted"] == true => None,
                Ok(_) => Some((
                    ToastKind::Info,
                    format!("Some data of “{name}” will be deleted when you restart Ardia"),
                )),
                Err(problem) => {
                    log::warn!("the engine kept a deleted profile's data: {problem}");
                    Some((
                        ToastKind::Error,
                        format!(
                            "Ardia couldn't delete the data of “{name}”. It's still on this computer"
                        ),
                    ))
                }
            };
            ardia_telemetry::counts::add_for(
                consent.as_ref(),
                if left.is_none() {
                    "profile_data_removed"
                } else {
                    "profile_data_left"
                },
                1,
            );
            if let Some((kind, message)) = left
                && let Some(me) = me.upgrade()
            {
                me.notify(kind, message);
            }
        });
        if let Some(profile) = engine_profile {
            self.release_hidden_of_profile(profile);
        }
    }
}
