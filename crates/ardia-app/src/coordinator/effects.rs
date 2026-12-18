use ardia_state::windows::WindowKind;
use ardia_state::{TabId, WindowId};
use ardia_ui::UtilityWindowKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostedWindow {
    pub window: usize,
    pub view: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShellEffect {
    OpenBrowserWindow {
        window: WindowId,
        kind: WindowKind,
        host: Option<HostedWindow>,
    },
    CloseWindow {
        window: WindowId,
    },
    FocusWindow {
        window: WindowId,
    },
    FocusWindowWithToken {
        window: WindowId,
        token: String,
    },
    DockReopened,
    ActivateNotification {
        window: WindowId,
        token: Option<String>,
    },
    OpenUtility(UtilityWindowKind),
    OpenOnboardingPicker,
    UtilityCommand {
        kind: UtilityWindowKind,
        command: String,
    },
    OpenSettings {
        destination: Option<ardia_ui::settings::SettingsDestination>,
        activate: bool,
    },
    #[cfg(not(target_os = "macos"))]
    ChooseSyncFolder {
        id: uuid::Uuid,
        prompt: &'static str,
    },
    OpenPluginSettings(String),
    #[cfg(target_os = "linux")]
    UpdateNotice(
        crate::linux_update_kind::UpdateNotice,
        crate::counted::Carried,
    ),
    ConfirmCloseWithDownloads {
        window: Option<WindowId>,
        request: u64,
        count: u32,
        quitting: bool,
    },
    ConfirmQuitWithDownloads {
        count: u32,
        attempt: u64,
    },
    DismissQuitQuestion {
        attempt: u64,
    },
    PluginPageMenu(TabId),
    InstallMenu,
    Copy(String),
    Quit,
    WindowsRanOut,
    SyntheticInput {
        window: WindowId,
        steps: Vec<crate::synthetic_input::Step>,
    },
    RunCommand {
        window: WindowId,
        window_number: Option<isize>,
        command: String,
        mouse_flags: Option<u64>,
    },
    DismissOverlay {
        window: WindowId,
        generation: u64,
    },
    RunPageShortcut {
        window: WindowId,
        command: String,
        hold: u64,
    },
    AskControlPeer {
        question: crate::control_doorbell::Question,
        window: Option<WindowId>,
    },
    DismissControlPeer {
        ask: u64,
    },
    Confirm(crate::webkit::tabs::ConfirmRequest),
    ChoosePath {
        id: u64,
        request: crate::path_picker::PathRequest,
    },
    DisplayOptions(ardia_ui::look::DisplayOptions),
    SystemReduceMotion(bool),
    #[cfg(not(target_os = "macos"))]
    ApplyAppIcon,
    ScreenLocked,
    ToggleKeepOnTop {
        window: WindowId,
    },
    ShowAbout,
    MinimizeAll,
    ArrangeInFront,
    ToggleLittleSearch,
    TrimMemory,
}

impl ShellEffect {
    pub(crate) fn open_settings(
        destination: Option<ardia_ui::settings::SettingsDestination>,
    ) -> Self {
        Self::OpenSettings {
            destination,
            activate: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presentation {
    Activate,
    ShowInactive,
}
