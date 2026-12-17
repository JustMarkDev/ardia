use super::{App, Shell, ShellBackend, WindowId};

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
        let (leave, verb) = Shell::QUIT_WORDS;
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
}

#[derive(Clone, Copy, Debug)]
pub(super) struct DownloadsChoice {
    pub(super) leave: bool,
    pub(super) chosen: bool,
}

impl DownloadsChoice {
    pub(super) fn chosen(leave: bool) -> Self {
        Self {
            leave,
            chosen: true,
        }
    }

    pub(super) fn unchosen(leave: bool) -> Self {
        Self {
            leave,
            chosen: false,
        }
    }
}

impl Shell {
    pub(super) fn ask_about_downloads(
        &mut self,
        window: Option<WindowId>,
        question: DownloadsQuestion,
        unanswerable: bool,
        cx: &mut App,
        answer: impl FnOnce(DownloadsChoice) + 'static,
    ) {
        let shown = window
            .and_then(|window| self.coordinator.gpui_window(&window))
            .or_else(|| cx.active_window());
        let prompt = shown.and_then(|handle| {
            handle
                .update(cx, |_, window, cx| {
                    Self::show_downloads(&question, window, cx)
                })
                .ok()
        });
        let carried = crate::counted::carried();
        match prompt {
            Some(prompt) => cx
                .spawn(async move |_| {
                    let choice = match prompt.await {
                        Ok(choice) => DownloadsChoice::chosen(choice == 0),
                        Err(_) => DownloadsChoice::unchosen(false),
                    };
                    let _counting = carried.enter();
                    answer(choice)
                })
                .detach(),
            None => Self::ask_without_a_window(&self.coordinator, question, unanswerable, answer),
        }
    }
}
