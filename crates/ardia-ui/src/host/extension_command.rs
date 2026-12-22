use ardia_state::{TabId, WindowId};

#[derive(Clone, Debug, PartialEq)]
pub enum ExtensionCommand {
    ExecuteAction {
        tab: TabId,
        extension_id: String,
        anchor: Option<crate::window::layout::Rect>,
    },
    SetPinned {
        window: WindowId,
        extension_id: String,
        pinned: bool,
    },
    ClosePopup(WindowId),
    FocusExtensionView(WindowId, ardia_engine::ViewToken),
    Remove {
        window: WindowId,
        extension_id: String,
    },
    Move {
        window: WindowId,
        extension_id: String,
        to: usize,
    },
    ToggleSidePanel {
        window: WindowId,
        extension_id: String,
    },
    CloseSidePanel(WindowId),
    ResolveInstall {
        request_id: String,
        accepted: bool,
    },
    SetPinDialog {
        window: WindowId,
        open: bool,
    },
    InstallCrx {
        window: WindowId,
        path: String,
    },
}
