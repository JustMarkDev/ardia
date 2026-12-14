#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadsQuestion {
    pub title: String,
    pub detail: String,
    pub leave: String,
    pub keep: String,
}

impl DownloadsQuestion {
    pub fn new(count: u32, quitting: bool) -> Self {
        if quitting {
            return Self::quitting(count);
        }
        let detail = if count == 1 {
            "A download is still in progress. Closing the window cancels it.".to_owned()
        } else {
            format!("{count} downloads are still in progress. Closing the window cancels them.")
        };
        Self {
            title: "Close and cancel downloads?".to_owned(),
            detail,
            leave: "Close".to_owned(),
            keep: "Keep Downloading".to_owned(),
        }
    }

    fn quitting(count: u32) -> Self {
        let (leave, verb) = if cfg!(target_os = "windows") {
            ("Exit", "exit")
        } else {
            ("Quit", "quit")
        };
        let detail = if count == 1 {
            format!(
                "You have 1 download in progress. If you {verb} now, this download will be cancelled."
            )
        } else {
            format!(
                "You have {count} downloads in progress. If you {verb} now, these downloads will be cancelled."
            )
        };
        Self {
            title: format!("Are you sure you want to {verb} Ardia?"),
            detail,
            leave: leave.to_owned(),
            keep: "Cancel".to_owned(),
        }
    }

    pub(super) fn show(
        &self,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> futures::channel::oneshot::Receiver<usize> {
        #[cfg(target_os = "linux")]
        {
            ardia_ui::host::confirmation_prompt(false, &self.detail, &self.leave, &self.keep).show(
                window,
                cx,
                &self.title,
            )
        }
        #[cfg(not(target_os = "linux"))]
        {
            window.prompt(
                gpui::PromptLevel::Warning,
                &self.title,
                Some(&self.detail),
                &[self.leave.as_str(), self.keep.as_str()],
                cx,
            )
        }
    }
}
