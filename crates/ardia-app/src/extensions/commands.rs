use ardia_ui::host::ExtensionCommand;
use ardia_ui::host_data::HostTopics;

use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn run_extension_command(&self, command: ExtensionCommand) {
        match command {
            ExtensionCommand::ExecuteAction {
                tab,
                extension_id,
                anchor,
            } => {
                self.run_extension_action(&tab, &extension_id, anchor);
            }
            ExtensionCommand::SetPinned {
                window,
                extension_id,
                pinned,
            } => self.pin_extension(&window, &extension_id, pinned),
            ExtensionCommand::ClosePopup(window) => self.close_popup(&window),
            ExtensionCommand::FocusExtensionView(window, view) => {
                self.focus_extension_view(&window, view);
            }
            ExtensionCommand::Remove {
                window,
                extension_id,
            } => self.uninstall_extension(&window, &extension_id),
            ExtensionCommand::Move {
                window,
                extension_id,
                to,
            } => self.reorder_extension(&window, &extension_id, to),
            ExtensionCommand::ToggleSidePanel {
                window,
                extension_id,
            } => self.flip_side_panel(&window, &extension_id),
            ExtensionCommand::CloseSidePanel(window) => self.close_side_panel_on_tab(&window),
            ExtensionCommand::ResolveInstall {
                request_id,
                accepted,
            } => self.answer_install(&request_id, accepted),
            ExtensionCommand::SetPinDialog { window, open } => {
                let changed = {
                    let mut bridge = self.bridge.lock();
                    if open {
                        bridge.pin_dialogs.insert(window)
                    } else {
                        bridge.pin_dialogs.remove(&window)
                    }
                };
                if changed {
                    self.signal.emit(HostTopics::EXTENSIONS);
                }
            }
            ExtensionCommand::InstallCrx { window, path } => {
                self.install_dropped_crx(&window, &path);
            }
        }
    }
}
