use crate::plugins::v3::ui::FileDialog;

pub(crate) fn show(
    dialog: &FileDialog,
    _: &gpui::App,
) -> impl Future<Output = Result<Vec<std::path::PathBuf>, String>> + use<> {
    use ardia_engine::macos::dialogs::{FilePanel, FilePanelKind};
    let panel = FilePanel {
        kind: if dialog.save {
            FilePanelKind::Save
        } else {
            FilePanelKind::Open
        },
        multiple: dialog.multiple,
        name: dialog.default_name.clone(),
        message: dialog.title.clone(),
        extensions: dialog.extensions.clone(),
        ..FilePanel::default()
    };
    let picked = panel.show(None);
    async move { picked.await.map_err(|e| e.to_string()) }
}
