use std::path::PathBuf;

use ardia_state::WindowId;
use gpui::{App, Window};

use crate::msg::{Emit, Msg};
use crate::window::page_overlays::{dropped_file_entries, dropped_inputs, is_crx_input};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DroppedFiles {
    pub extensions: Vec<String>,
    pub inputs: Vec<String>,
}

pub fn sort_dropped_files(paths: &[PathBuf]) -> DroppedFiles {
    let named: Vec<String> = paths
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    let extensions = crate::host_data::crx_paths(&named);
    if !extensions.is_empty() {
        return DroppedFiles {
            extensions,
            inputs: Vec::new(),
        };
    }
    DroppedFiles {
        extensions: Vec::new(),
        inputs: dropped_inputs(&dropped_file_entries(paths))
            .into_iter()
            .filter(|input| !is_crx_input(input))
            .collect(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileDropLanding {
    NewTabs {
        window: WindowId,
        index: Option<usize>,
    },
    NewTabPage(ardia_state::TabId),
    CommandBar(ardia_state::TabId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDrop {
    pub landing: FileDropLanding,
    pub installs_extensions: bool,
}

impl FileDrop {
    pub fn new_tabs(window: &WindowId, index: Option<usize>, installs_extensions: bool) -> Self {
        FileDrop {
            landing: FileDropLanding::NewTabs {
                window: window.clone(),
                index,
            },
            installs_extensions,
        }
    }

    pub fn new_tab_page(tab: &ardia_state::TabId, installs_extensions: bool) -> Self {
        FileDrop {
            landing: FileDropLanding::NewTabPage(tab.clone()),
            installs_extensions,
        }
    }

    pub fn command_bar(tab: &ardia_state::TabId, installs_extensions: bool) -> Self {
        FileDrop {
            landing: FileDropLanding::CommandBar(tab.clone()),
            installs_extensions,
        }
    }

    pub fn message(&self, dropped: DroppedFiles) -> Option<Msg> {
        if !dropped.extensions.is_empty() {
            return self
                .installs_extensions
                .then_some(Msg::DropFiles(dropped.extensions));
        }
        self.landing_message(dropped.inputs)
    }

    pub fn landing_message(&self, inputs: Vec<String>) -> Option<Msg> {
        match &self.landing {
            FileDropLanding::NewTabs { window, index } => {
                crate::sidebar::drag::opened_files_drop(window, *index, inputs)
            }
            FileDropLanding::NewTabPage(tab) => (!inputs.is_empty()).then(|| {
                Msg::PaneOverlay(crate::window::page_overlays::PaneOverlayMsg::DropOnNewTab {
                    tab: tab.clone(),
                    inputs,
                })
            }),
            FileDropLanding::CommandBar(tab) => {
                (!inputs.is_empty()).then(|| Msg::DropInBar(tab.clone(), inputs))
            }
        }
    }
}

pub fn window_drop(
    to: FileDrop,
    emit: &Emit,
) -> impl Fn(&gpui::ExternalPaths, &mut Window, &mut App) + use<> {
    let emit = emit.clone();
    move |paths, window, cx| open_dropped_files(paths.paths(), to.clone(), &emit, window, cx)
}

pub fn root_drop(
    window: &WindowId,
    private: bool,
    emit: &Emit,
) -> impl Fn(&gpui::ExternalPaths, &mut Window, &mut App) + use<> {
    window_drop(FileDrop::new_tabs(window, None, !private), emit)
}

pub fn open_dropped_files(
    paths: &[PathBuf],
    to: FileDrop,
    emit: &Emit,
    window: &mut Window,
    cx: &mut App,
) {
    if paths.is_empty() {
        return;
    }
    let paths = paths.to_vec();
    let emit = emit.clone();
    window
        .spawn(cx, async move |cx| {
            let dropped = cx
                .background_executor()
                .spawn(async move { sort_dropped_files(&paths) })
                .await;
            if let Some(msg) = to.message(dropped) {
                cx.update(|window, cx| emit.send(msg, window, cx)).ok();
            }
        })
        .detach();
}

impl crate::window::browser_window::BrowserWindowView {
    pub(crate) fn drop_in_bar(
        &mut self,
        tab: ardia_state::TabId,
        inputs: Vec<String>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.dismiss_bar(window, cx);
        let dropped = crate::window::page_overlays::PaneOverlayMsg::DropOnNewTab { tab, inputs };
        self.handle(Msg::PaneOverlay(dropped), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ardia-file-drop-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(dir: &std::path::Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, b"x").unwrap();
        path
    }

    fn url_of(path: &std::path::Path) -> String {
        crate::window::page_overlays::file_url(path).expect("an absolute path")
    }

    #[test]
    fn dropped_documents_become_encoded_file_urls_in_drop_order() {
        let dir = scratch_dir("documents");
        let pdf = touch(&dir, "report.pdf");
        let png = touch(&dir, "photo.PNG");
        let html = touch(&dir, "My Page #1.html");
        let unicode = touch(&dir, "Résumé 日本 100%.txt");
        let sorted = sort_dropped_files(&[pdf.clone(), png.clone(), html.clone(), unicode.clone()]);
        assert!(sorted.extensions.is_empty());
        assert_eq!(
            sorted.inputs,
            vec![url_of(&pdf), url_of(&png), url_of(&html), url_of(&unicode)]
        );
        assert!(sorted.inputs[2].ends_with("/My%20Page%20%231.html"));
        assert!(sorted.inputs[3].ends_with("/R%C3%A9sum%C3%A9%20%E6%97%A5%E6%9C%AC%20100%25.txt"));
        for input in &sorted.inputs {
            assert!(
                ardia_state::omnibox::local_file::is_local_file_url(input),
                "{input} is a hostless file URL"
            );
            assert!(!input.contains(' '), "{input} is percent-encoded");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_relative_and_folder_paths_open_nothing() {
        let dir = scratch_dir("refused");
        let bundle = dir.join("Calculator.app");
        std::fs::create_dir_all(bundle.join("Contents")).unwrap();
        let kept = touch(&dir, "kept.pdf");
        let sorted = sort_dropped_files(&[
            dir.join("gone.pdf"),
            PathBuf::from("relative.pdf"),
            PathBuf::new(),
            bundle,
            dir.clone(),
            kept.clone(),
        ]);
        assert_eq!(sorted.inputs, vec![url_of(&kept)]);
        assert_eq!(
            sort_dropped_files(&[dir.join("gone.pdf")]),
            DroppedFiles::default()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extensions_go_to_the_installer_and_never_open_as_pages() {
        let dir = scratch_dir("extensions");
        let crx = touch(&dir, "tool.crx");
        let pdf = touch(&dir, "doc.pdf");
        let only = sort_dropped_files(std::slice::from_ref(&crx));
        assert_eq!(only.extensions, vec![crx.to_string_lossy().into_owned()]);
        assert!(only.inputs.is_empty());
        let mixed = sort_dropped_files(&[crx, pdf.clone()]);
        assert!(mixed.extensions.is_empty());
        assert_eq!(mixed.inputs, vec![url_of(&pdf)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_private_window_drops_extensions_without_installing() {
        let window = WindowId::new("w");
        let crx = DroppedFiles {
            extensions: vec!["/x/tool.crx".into()],
            inputs: Vec::new(),
        };
        assert!(matches!(
            FileDrop::new_tabs(&window, None, true).message(crx.clone()),
            Some(Msg::DropFiles(paths)) if paths == ["/x/tool.crx"]
        ));
        assert!(
            FileDrop::new_tabs(&window, None, false)
                .message(crx)
                .is_none()
        );
        assert!(
            FileDrop::new_tabs(&window, None, true)
                .message(DroppedFiles::default())
                .is_none()
        );
    }
}
