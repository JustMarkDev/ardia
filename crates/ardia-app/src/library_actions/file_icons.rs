use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::coordinator::AppCoordinator;
use crate::counted::Counted;

pub const MAX_FILE_ICONS: usize = 256;
pub const MAX_WAITING_FILE_ICONS: usize = 32;
pub const FILE_ICON_RETRY: Duration = Duration::from_secs(10);

pub(crate) type DrawFileIcon = fn(&str, f64) -> Option<Vec<u8>>;

enum FileIconEntry {
    Waiting(u64),
    Drawn(Arc<gpui::Image>),
    Failed(Instant),
}

pub(crate) struct FileIconJob {
    key: String,
    path: String,
    points: f32,
    request: u64,
    draw: DrawFileIcon,
}

struct FileIconAsk {
    start_drawing: bool,
    dropped: u64,
}

#[derive(Default)]
pub struct FileIcons {
    entries: HashMap<String, FileIconEntry>,
    waiting: VecDeque<crate::counted::Counted<FileIconJob>>,
    drawing: bool,
    requests: u64,
}

enum IconLookup {
    Miss,
    Hit(Option<Arc<gpui::Image>>),
}

impl FileIcons {
    fn look(&self, key: &str, now: Instant) -> IconLookup {
        match self.entries.get(key) {
            Some(FileIconEntry::Drawn(icon)) => IconLookup::Hit(Some(Arc::clone(icon))),
            Some(FileIconEntry::Waiting(_)) => IconLookup::Hit(None),
            Some(FileIconEntry::Failed(at))
                if now.saturating_duration_since(*at) < FILE_ICON_RETRY =>
            {
                IconLookup::Hit(None)
            }
            Some(FileIconEntry::Failed(_)) | None => IconLookup::Miss,
        }
    }

    fn queue(&mut self, mut job: FileIconJob) -> FileIconAsk {
        if self.entries.len() >= MAX_FILE_ICONS {
            self.entries.clear();
            self.waiting.clear();
        }
        self.requests += 1;
        job.request = self.requests;
        self.entries
            .insert(job.key.clone(), FileIconEntry::Waiting(job.request));
        self.waiting.push_back(Counted::new(job));
        let mut dropped = 0;
        while self.waiting.len() > MAX_WAITING_FILE_ICONS {
            if let Some(old) = self.waiting.pop_front() {
                let old = old.into_inner();
                self.forget_waiting(&old.key, old.request);
                dropped += 1;
            }
        }
        let start_drawing = !self.drawing;
        self.drawing = true;
        FileIconAsk {
            start_drawing,
            dropped,
        }
    }

    fn waits_for(&self, key: &str, request: u64) -> bool {
        matches!(self.entries.get(key), Some(FileIconEntry::Waiting(waiting)) if *waiting == request)
    }

    fn forget_waiting(&mut self, key: &str, request: u64) {
        if self.waits_for(key, request) {
            self.entries.remove(key);
        }
    }

    fn next(&mut self) -> Option<Counted<FileIconJob>> {
        let job = self.waiting.pop_front();
        if job.is_none() {
            self.drawing = false;
        }
        job
    }

    fn stop_drawing(&mut self) {
        for job in std::mem::take(&mut self.waiting) {
            let job = job.into_inner();
            self.forget_waiting(&job.key, job.request);
        }
        self.drawing = false;
    }

    fn drawn(
        &mut self,
        key: String,
        request: u64,
        icon: Option<Arc<gpui::Image>>,
        now: Instant,
    ) -> bool {
        if !self.waits_for(&key, request) {
            return false;
        }
        match icon {
            Some(icon) => {
                self.entries.insert(key, FileIconEntry::Drawn(icon));
                true
            }
            None => {
                self.entries.insert(key, FileIconEntry::Failed(now));
                false
            }
        }
    }
}

impl AppCoordinator {
    pub fn cached_file_icon(&self, path: &str, points: f32) -> Option<Arc<gpui::Image>> {
        self.file_icon_drawn_by(
            path,
            points,
            crate::native_ui::file_icon_png,
            Instant::now(),
        )
    }

    pub(crate) fn file_icon_drawn_by(
        &self,
        path: &str,
        points: f32,
        draw: DrawFileIcon,
        now: Instant,
    ) -> Option<Arc<gpui::Image>> {
        let key = format!("{path}@{points}");
        let asked = {
            let mut bridge = self.bridge.lock();
            if let IconLookup::Hit(found) = bridge.file_icons.look(&key, now) {
                return found;
            }
            bridge.file_icons.queue(FileIconJob {
                key,
                path: path.to_owned(),
                points,
                request: 0,
                draw,
            })
        };
        if asked.dropped > 0 {
            ardia_telemetry::counts::add("file_icons_dropped_waiting", asked.dropped);
        }
        if asked.start_drawing {
            self.start_drawing_file_icons();
        }
        None
    }

    fn start_drawing_file_icons(&self) {
        let me = self.weak();
        let started =
            crate::counted::thread_under("ardia-file-icon", crate::counted::token(), move || {
                loop {
                    let next = match me.upgrade() {
                        Some(coordinator) => coordinator.bridge.lock().file_icons.next(),
                        None => return,
                    };
                    let Some(job) = next else {
                        return;
                    };
                    let drawn = job.run(|job| {
                        let png = (job.draw)(&job.path, f64::from(job.points));
                        let Some(coordinator) = me.upgrade() else {
                            return false;
                        };
                        let FileIconJob { key, request, .. } = job;
                        coordinator.post(move |c| c.file_icon_drawn(key, request, png));
                        true
                    });
                    if !drawn {
                        return;
                    }
                }
            });
        if let Err(problem) = started {
            log::debug!("file icons couldn't be drawn: {problem}");
            self.bridge.lock().file_icons.stop_drawing();
        }
    }

    fn file_icon_drawn(&self, key: String, request: u64, png: Option<Vec<u8>>) {
        let icon = png.map(|png| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)));
        let shown = self
            .bridge
            .lock()
            .file_icons
            .drawn(key, request, icon, Instant::now());
        if shown {
            self.signal
                .emit(ardia_ui::host_data::HostTopics::FILE_ICONS);
        }
    }

    #[cfg(test)]
    pub(crate) fn file_icons_waiting(&self) -> usize {
        self.bridge.lock().file_icons.waiting.len()
    }

    #[cfg(test)]
    pub(crate) fn file_icon_kept(&self, path: &str, points: f32) -> Option<bool> {
        match self
            .bridge
            .lock()
            .file_icons
            .entries
            .get(&format!("{path}@{points}"))?
        {
            FileIconEntry::Drawn(_) => Some(true),
            FileIconEntry::Waiting(_) | FileIconEntry::Failed(_) => Some(false),
        }
    }
}
