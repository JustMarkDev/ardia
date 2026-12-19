use std::path::PathBuf;

use futures::channel::oneshot;

use crate::coordinator::AppCoordinator;

pub type Picked = Result<Option<PathBuf>, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathRequest {
    OpenFile { extensions: Vec<String> },
    OpenFolder,
    Save { name: String },
}

impl PathRequest {
    pub fn open_file(extensions: &[&str]) -> Self {
        Self::OpenFile {
            extensions: extensions.iter().map(|ext| (*ext).to_owned()).collect(),
        }
    }

    pub fn save(name: &str) -> Self {
        Self::Save {
            name: name.to_owned(),
        }
    }

    pub fn open_options(&self) -> Option<gpui::PathPromptOptions> {
        let directories = match self {
            Self::OpenFile { .. } => false,
            Self::OpenFolder => true,
            Self::Save { .. } => return None,
        };
        Some(gpui::PathPromptOptions {
            files: !directories,
            directories,
            multiple: false,
            prompt: None,
        })
    }

    pub fn suggested_name(&self) -> Option<&str> {
        match self {
            Self::Save { name } => Some(name),
            Self::OpenFile { .. } | Self::OpenFolder => None,
        }
    }

    pub fn picker(&self) -> &'static str {
        match self {
            Self::OpenFile { .. } => "file",
            Self::OpenFolder => "folder",
            Self::Save { .. } => "save location",
        }
    }
}

pub fn save_folder() -> PathBuf {
    if cfg!(windows) {
        PathBuf::new()
    } else {
        crate::import::user_home().unwrap_or_default()
    }
}

#[derive(Default)]
pub struct PathPickers {
    next: u64,
    waiting: std::collections::HashMap<u64, oneshot::Sender<Picked>>,
}

impl PathPickers {
    pub fn ask(&mut self) -> (u64, oneshot::Receiver<Picked>) {
        let (answer, reply) = oneshot::channel();
        self.next += 1;
        self.waiting.insert(self.next, answer);
        (self.next, reply)
    }

    pub fn is_waiting(&self, id: u64) -> bool {
        self.waiting.contains_key(&id)
    }

    pub fn take(&mut self, id: u64) -> Option<oneshot::Sender<Picked>> {
        self.waiting.remove(&id)
    }

    pub fn answer(&mut self, id: u64, picked: Picked) -> bool {
        self.take(id)
            .is_some_and(|answer| answer.send(picked).is_ok())
    }
}

impl AppCoordinator {
    pub(crate) fn pending_path_picker(&self, id: u64) -> bool {
        self.bridge.lock().path_pickers.is_waiting(id)
    }

    pub(crate) fn answer_path_picker(&self, id: u64, picked: Picked) {
        let waiting = self.bridge.lock().path_pickers.take(id);
        if !waiting.is_some_and(|answer| answer.send(picked).is_ok()) {
            log::debug!("a path picker answered after its asker stopped waiting");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::executor::block_on;

    #[test]
    fn each_request_asks_the_platform_for_one_path_of_its_kind() {
        let file = PathRequest::open_file(&["csv"]).open_options().unwrap();
        assert!(file.files && !file.directories && !file.multiple);
        let folder = PathRequest::OpenFolder.open_options().unwrap();
        assert!(!folder.files && folder.directories && !folder.multiple);
        assert!(PathRequest::save("Bookmarks.html").open_options().is_none());
        assert_eq!(
            PathRequest::save("Bookmarks.html").suggested_name(),
            Some("Bookmarks.html")
        );
        assert_eq!(PathRequest::OpenFolder.suggested_name(), None);
    }

    #[test]
    fn a_picker_answer_reaches_only_the_asker_it_belongs_to() {
        let mut pickers = PathPickers::default();
        let (first, first_reply) = pickers.ask();
        let (second, second_reply) = pickers.ask();
        assert_ne!(first, second);
        assert!(pickers.is_waiting(first) && pickers.is_waiting(second));
        assert!(pickers.answer(second, Ok(Some(PathBuf::from("b.html")))));
        assert!(!pickers.is_waiting(second));
        assert!(!pickers.answer(second, Ok(None)));
        assert!(pickers.answer(first, Ok(None)));
        assert_eq!(block_on(first_reply), Ok(Ok(None)));
        assert_eq!(
            block_on(second_reply),
            Ok(Ok(Some(PathBuf::from("b.html"))))
        );
    }

    #[test]
    fn an_asker_that_stopped_waiting_is_forgotten() {
        let mut pickers = PathPickers::default();
        let (id, reply) = pickers.ask();
        drop(reply);
        assert!(!pickers.answer(id, Ok(None)));
        assert!(!pickers.is_waiting(id));
    }
}
