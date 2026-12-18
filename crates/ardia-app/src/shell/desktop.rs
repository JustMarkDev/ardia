use super::{
    App, AppCoordinator, DownloadsChoice, DownloadsQuestion, Shell, ShellEffect, UnboundedReceiver,
};

#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod native;

#[derive(Clone, Debug, PartialEq)]
pub enum PlatformEffect {
    ChooseSyncFolder {
        id: uuid::Uuid,
        prompt: &'static str,
    },
    ApplyAppIcon,
    #[cfg(target_os = "linux")]
    UpdateNotice(
        crate::linux_update_kind::UpdateNotice,
        crate::counted::Carried,
    ),
}

impl PlatformEffect {
    pub(super) fn apply(self, shell: &mut Shell, cx: &mut App) {
        match self {
            Self::ChooseSyncFolder { id, prompt } => shell.choose_sync_folder(id, prompt, cx),
            Self::ApplyAppIcon => shell.apply_app_icon(cx),
            #[cfg(target_os = "linux")]
            Self::UpdateNotice(notice, carried) => shell.show_update_notice(notice, carried, cx),
        }
    }
}

#[derive(Default)]
pub(super) struct MenuState {}

impl MenuState {
    pub(super) fn invalidate(&mut self) {}
}

pub(super) fn install_shift_layer(_: &mut App) {}

impl Shell {
    pub(super) fn sync_menu(&mut self, _: &mut App) {}

    pub(super) async fn wait_for_pump(
        &mut self,
        wakes: &mut UnboundedReceiver<()>,
        _: impl FnMut(&mut Self),
    ) -> bool {
        futures::StreamExt::next(wakes).await.is_some()
    }

    fn choose_sync_folder(&self, id: uuid::Uuid, prompt: &'static str, cx: &mut App) {
        if self.coordinator.pending_sync_picker(id) {
            let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(prompt.into()),
            });
            let coordinator = self.coordinator.clone();
            self.coordinator
                .spawn_under(crate::counted::token(), async move {
                    let folder = ardia_ui::file_prompt::chosen_path(paths, "sync folder")
                        .await
                        .and_then(|path| path.into_os_string().into_string().ok());
                    coordinator.answer_sync_picker(id, folder);
                });
        }
    }

    fn apply_app_icon(&self, cx: &mut App) {
        let coordinator = self.coordinator.weak();
        crate::app_icon_choice::apply_to_windows(cx, move || {
            if let Some(coordinator) = coordinator.upgrade() {
                coordinator.effect(ShellEffect::Platform(PlatformEffect::ApplyAppIcon));
            }
        });
    }

    pub(super) fn ask_about_quitting_with_downloads(
        &mut self,
        count: u32,
        attempt: u64,
        cx: &mut App,
    ) {
        let coordinator = self.coordinator.clone();
        self.ask_about_downloads(
            None,
            DownloadsQuestion::new(count, true),
            true,
            cx,
            move |choice: DownloadsChoice| {
                if choice.leave {
                    coordinator.quit_with_downloads_confirmed(attempt);
                } else {
                    coordinator.quit_with_downloads_declined(attempt);
                }
            },
        );
    }

    pub(super) fn note_app_active(coordinator: &AppCoordinator, active: bool) {
        crate::calendar::note_app_active(coordinator, active);
    }
}
