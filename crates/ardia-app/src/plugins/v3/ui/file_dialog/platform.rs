use crate::plugins::v3::ui::FileDialog;

pub(crate) fn show(
    dialog: &FileDialog,
    cx: &gpui::App,
) -> impl Future<Output = Result<Vec<std::path::PathBuf>, String>> + use<> {
    if dialog.save {
        let picked = cx.prompt_for_new_path(
            &crate::path_picker::save_folder(),
            dialog.default_name.as_deref(),
        );
        futures::future::Either::Left(async move {
            let path = picked
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            Ok(path.into_iter().collect())
        })
    } else {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: dialog.multiple,
            prompt: dialog.title.clone().map(Into::into),
        });
        futures::future::Either::Right(async move {
            Ok(picked
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?
                .unwrap_or_default())
        })
    }
}
