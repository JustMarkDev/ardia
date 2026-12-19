use crate::shared_folders::{FolderError, Identity, SharedFolders, resolve};
use crate::sync_engine::actions::ActionContext;
use ardia_state::WindowId;
use ardia_ui::sync_api::SyncAnswer;

pub(crate) fn parent_question() -> ardia_ui::Confirmation {
    ardia_ui::Confirmation {
        title: "Choose Where to Share This Folder".into(),
        message: "Choose a folder that syncs with the people you want to share with.".into(),
        confirm: "Choose Folder…".into(),
        destructive: false,
    }
}

pub(crate) fn parent(
    folders: &SharedFolders,
    path: String,
) -> Result<(String, Option<Identity>), FolderError> {
    if folders.location().1 {
        return Ok((path, None));
    }
    let found = resolve(&path)?;
    Ok((found.path, Some(found.identity)))
}

pub(crate) fn share(engine: &ActionContext, _: &WindowId, path: &str) -> SyncAnswer {
    if !engine
        .on_main(|app| app.config().background)
        .unwrap_or(true)
    {
        crate::sync_engine::actions::platform::reveal(path);
    }
    SyncAnswer::Done
}

pub(crate) fn binary_plist_as_xml(_data: &[u8]) -> Option<String> {
    None
}
