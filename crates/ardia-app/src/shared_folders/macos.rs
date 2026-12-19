use crate::coordinator::AppCoordinator;
use crate::shared_folders::{FolderError, Identity, SharedFolders, file_url_of};
use crate::sync_engine::actions::ActionContext;
use ardia_state::WindowId;
use ardia_ui::sync_api::SyncAnswer;

pub(crate) fn parent_question() -> ardia_ui::Confirmation {
    ardia_ui::Confirmation {
        title: "iCloud Drive Is Off".into(),
        message: "Shared folders live in iCloud Drive, where the people you invite get your changes. Turn it on in System Settings › Apple Account › iCloud, or keep the folder in another folder that syncs, like one in Dropbox.".into(),
        confirm: "Choose Folder…".into(),
        destructive: false,
    }
}

pub(crate) fn parent(
    _: &SharedFolders,
    path: String,
) -> Result<(String, Option<Identity>), FolderError> {
    Ok((path, None))
}

pub(crate) fn share(engine: &ActionContext, window: &WindowId, path: &str) -> SyncAnswer {
    let Some(url) = file_url_of(path) else {
        return SyncAnswer::Flag(false);
    };
    let window_id = window.clone();
    let shown = engine
        .on_main(move |c| c.share_folder_url(&window_id, &url))
        .unwrap_or(false);
    SyncAnswer::Flag(shown)
}

impl AppCoordinator {
    pub(crate) fn share_folder_url(&self, window: &ardia_state::WindowId, url: &str) -> bool {
        use ardia_engine::macos::dialogs::{ShareItem, share};
        let anchor = self
            .engine_window(window)
            .and_then(|w| self.engine()?.window_host_view(w).ok());
        anchor.is_some_and(|anchor| {
            let rect = ardia_engine::Rect::new(0.0, 0.0, 1.0, 1.0);
            share(&[ShareItem::Url(url.to_owned())], &anchor, rect).is_ok()
        })
    }
}

pub(crate) fn binary_plist_as_xml(data: &[u8]) -> Option<String> {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::NSData;
    let class = AnyClass::get(c"NSPropertyListSerialization")?;
    let ns_data = NSData::with_bytes(data);
    unsafe {
        let mut problem: *mut AnyObject = std::ptr::null_mut();
        let plist: Option<Retained<AnyObject>> = msg_send![class, propertyListWithData: &*ns_data, options: 0usize, format: std::ptr::null_mut::<usize>(), error: &mut problem];
        let plist = plist?;
        let xml: Option<Retained<NSData>> = msg_send![class, dataWithPropertyList: &*plist, format: 100usize, options: 0usize, error: &mut problem];
        String::from_utf8(xml?.to_vec()).ok()
    }
}
