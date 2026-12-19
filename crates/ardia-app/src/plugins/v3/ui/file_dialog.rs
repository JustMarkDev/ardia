use gpui::App;
use serde_json::{Value, json};

#[derive(Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct FileDialog {
    title: Option<String>,
    extensions: Vec<String>,
    multiple: bool,
    default_name: Option<String>,
    #[serde(skip)]
    save: bool,
}

impl FileDialog {
    pub fn parse(save: bool, args: &[Value]) -> Result<Self, String> {
        let options = args.first().cloned().unwrap_or_else(|| json!({}));
        if !options.is_object()
            || options
                .get(if save { "multiple" } else { "defaultName" })
                .is_some()
        {
            return Err("invalid file dialog options".into());
        }
        let mut request: Self = serde_json::from_value(options).map_err(|e| e.to_string())?;
        request.save = save;
        if request
            .title
            .as_ref()
            .is_some_and(|s| s.len() > 256 || s.chars().any(char::is_control))
            || request.default_name.as_ref().is_some_and(|s| {
                s.trim().is_empty()
                    || s.len() > 255
                    || matches!(s.as_str(), "." | "..")
                    || s.contains(['/', '\\', ':'])
                    || s.chars().any(char::is_control)
            })
            || request.extensions.len() > 32
            || request.extensions.iter().any(|ext| {
                ext.is_empty() || ext.len() > 32 || !ext.bytes().all(|b| b.is_ascii_alphanumeric())
            })
        {
            return Err("invalid file dialog title, filename or extensions".into());
        }
        if save && let Some(ext) = request.extensions.first() {
            let name = request
                .default_name
                .get_or_insert_with(|| "Document".into());
            if std::path::Path::new(name).extension().is_none() {
                name.push('.');
                name.push_str(ext);
            }
            if name.len() > 255 {
                return Err("the filename is too long".into());
            }
        }
        Ok(request)
    }

    pub fn cancel(&self) -> Value {
        if self.save { Value::Null } else { json!([]) }
    }

    pub(super) fn selected(&self, paths: Vec<std::path::PathBuf>) -> Result<Value, String> {
        if paths.len() > if self.multiple { 256 } else { 1 } {
            return Err("too many files selected".into());
        }
        for path in &paths {
            if !path.is_absolute() || path.to_str().is_none_or(|s| s.len() > 4096) {
                return Err("invalid selected path".into());
            }
            if !self.extensions.is_empty()
                && !path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| self.extensions.iter().any(|e| ext.eq_ignore_ascii_case(e)))
            {
                return Err("the selected file has an unexpected extension".into());
            }
        }
        Ok(if self.save {
            json!(paths.first())
        } else {
            json!(paths)
        })
    }

    pub(super) fn show(
        &self,
        cx: &App,
    ) -> impl Future<Output = Result<Vec<std::path::PathBuf>, String>> + use<> {
        cfg_select! {
            target_os = "macos" => {
                let _ = cx;
                use ardia_engine::macos::dialogs::{FilePanel, FilePanelKind};
                let panel = FilePanel {
                    kind: if self.save {
                        FilePanelKind::Save
                    } else {
                        FilePanelKind::Open
                    },
                    multiple: self.multiple,
                    name: self.default_name.clone(),
                    message: self.title.clone(),
                    extensions: self.extensions.clone(),
                    ..FilePanel::default()
                };
                let picked = panel.show(None);
                async move { picked.await.map_err(|e| e.to_string()) }
            }
            _ => {
                if self.save {
                    let picked = cx.prompt_for_new_path(
                        &crate::path_picker::save_folder(),
                        self.default_name.as_deref(),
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
                        multiple: self.multiple,
                        prompt: self.title.clone().map(Into::into),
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
        }
    }
}
