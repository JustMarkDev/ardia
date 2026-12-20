use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::coordinator::AppCoordinator;
use crate::counted::Counted;

pub const MAX_FILE_ICONS: usize = 256;
pub const MAX_WAITING_FILE_ICONS: usize = 32;
pub const FILE_ICON_RETRY: Duration = Duration::from_secs(10);

pub(crate) type DrawFileIcon = fn(&str, f64) -> Option<Vec<u8>>;
pub(crate) type DrawRunningAppIcon = fn(i32, f64) -> Option<Vec<u8>>;
pub(crate) type FindBrowserApp = fn(&str) -> Option<String>;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum IconKey {
    File(String, u32),
    RunningApp(i32, u32),
    BrowserApp(String, u32),
}

pub(crate) enum IconSubject {
    File(String, DrawFileIcon),
    RunningApp(i32, DrawRunningAppIcon),
    BrowserApp(String, FindBrowserApp, DrawFileIcon),
}

impl IconSubject {
    fn key(&self, points: f32) -> IconKey {
        match self {
            IconSubject::File(path, _) => IconKey::File(path.clone(), points.to_bits()),
            IconSubject::RunningApp(pid, _) => IconKey::RunningApp(*pid, points.to_bits()),
            IconSubject::BrowserApp(browser, _, _) => {
                IconKey::BrowserApp(browser.clone(), points.to_bits())
            }
        }
    }

    fn draw(&self, points: f32) -> Option<Vec<u8>> {
        match self {
            IconSubject::File(path, draw) => draw(path, f64::from(points)),
            IconSubject::RunningApp(pid, draw) => draw(*pid, f64::from(points)),
            IconSubject::BrowserApp(browser, find, draw) => {
                find(browser).and_then(|path| draw(&path, f64::from(points)))
            }
        }
    }
}

enum FileIconEntry {
    Waiting(u64),
    Drawn(Arc<gpui::Image>),
    Failed(Instant),
}

pub(crate) struct FileIconJob {
    key: IconKey,
    subject: IconSubject,
    points: f32,
    request: u64,
}

struct FileIconAsk {
    start_drawing: bool,
    dropped: u64,
}

#[derive(Default)]
pub struct FileIcons {
    entries: HashMap<IconKey, FileIconEntry>,
    waiting: VecDeque<crate::counted::Counted<FileIconJob>>,
    drawing: bool,
    requests: u64,
}

enum IconLookup {
    Miss,
    Hit(Option<Arc<gpui::Image>>),
}

impl FileIcons {
    fn look(&self, key: &IconKey, now: Instant) -> IconLookup {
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

    fn waits_for(&self, key: &IconKey, request: u64) -> bool {
        matches!(self.entries.get(key), Some(FileIconEntry::Waiting(waiting)) if *waiting == request)
    }

    fn forget_waiting(&mut self, key: &IconKey, request: u64) {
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
        key: IconKey,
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
        self.file_icon_drawn_by(path, points, crate::native_ui::file_icon_png)
    }

    pub fn cached_running_app_icon(&self, pid: i32, points: f32) -> Option<Arc<gpui::Image>> {
        self.running_app_icon_drawn_by(pid, points, crate::platform::app_icons::running_icon)
    }

    pub fn cached_browser_icon(&self, browser: &str, points: f32) -> Option<Arc<gpui::Image>> {
        self.browser_icon_drawn_by(
            browser,
            points,
            crate::app_icons::browser_app_path,
            crate::native_ui::file_icon_png,
        )
    }

    pub(crate) fn browser_icon_drawn_by(
        &self,
        browser: &str,
        points: f32,
        find: FindBrowserApp,
        draw: DrawFileIcon,
    ) -> Option<Arc<gpui::Image>> {
        self.system_icon(
            IconSubject::BrowserApp(browser.to_owned(), find, draw),
            points,
        )
    }

    pub(crate) fn file_icon_drawn_by(
        &self,
        path: &str,
        points: f32,
        draw: DrawFileIcon,
    ) -> Option<Arc<gpui::Image>> {
        self.system_icon(IconSubject::File(path.to_owned(), draw), points)
    }

    pub(crate) fn running_app_icon_drawn_by(
        &self,
        pid: i32,
        points: f32,
        draw: DrawRunningAppIcon,
    ) -> Option<Arc<gpui::Image>> {
        self.system_icon(IconSubject::RunningApp(pid, draw), points)
    }

    fn system_icon(&self, subject: IconSubject, points: f32) -> Option<Arc<gpui::Image>> {
        let key = subject.key(points);
        let now = self.clock_now();
        let asked = {
            let mut bridge = self.bridge.lock();
            if let IconLookup::Hit(found) = bridge.file_icons.look(&key, now) {
                return found;
            }
            bridge.file_icons.queue(FileIconJob {
                key,
                subject,
                points,
                request: 0,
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
            crate::counted::utility_under("ardia-file-icon", crate::counted::token(), move || {
                loop {
                    let next = match me.upgrade() {
                        Some(coordinator) => coordinator.bridge.lock().file_icons.next(),
                        None => return,
                    };
                    let Some(job) = next else {
                        return;
                    };
                    let drawn = job.run(|job| {
                        let png = job.subject.draw(job.points);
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

    fn file_icon_drawn(&self, key: IconKey, request: u64, png: Option<Vec<u8>>) {
        let icon = png.map(|png| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)));
        let now = self.clock_now();
        let shown = self.bridge.lock().file_icons.drawn(key, request, icon, now);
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
        self.system_icon_kept(&IconKey::File(path.to_owned(), points.to_bits()))
    }

    #[cfg(test)]
    pub(crate) fn running_app_icon_kept(&self, pid: i32, points: f32) -> Option<bool> {
        self.system_icon_kept(&IconKey::RunningApp(pid, points.to_bits()))
    }

    #[cfg(test)]
    pub(crate) fn browser_icon_kept(&self, browser: &str, points: f32) -> Option<bool> {
        self.system_icon_kept(&IconKey::BrowserApp(browser.to_owned(), points.to_bits()))
    }

    #[cfg(test)]
    fn system_icon_kept(&self, key: &IconKey) -> Option<bool> {
        match self.bridge.lock().file_icons.entries.get(key)? {
            FileIconEntry::Drawn(_) => Some(true),
            FileIconEntry::Waiting(_) | FileIconEntry::Failed(_) => Some(false),
        }
    }

    #[cfg(test)]
    pub(crate) fn file_icon_failed(&self, path: &str, points: f32) -> bool {
        self.system_icon_failed(&IconKey::File(path.to_owned(), points.to_bits()))
    }

    #[cfg(test)]
    pub(crate) fn running_app_icon_failed(&self, pid: i32, points: f32) -> bool {
        self.system_icon_failed(&IconKey::RunningApp(pid, points.to_bits()))
    }

    #[cfg(test)]
    pub(crate) fn browser_icon_failed(&self, browser: &str, points: f32) -> bool {
        self.system_icon_failed(&IconKey::BrowserApp(browser.to_owned(), points.to_bits()))
    }

    #[cfg(test)]
    fn system_icon_failed(&self, key: &IconKey) -> bool {
        matches!(
            self.bridge.lock().file_icons.entries.get(key),
            Some(FileIconEntry::Failed(_))
        )
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::{FILE_ICON_RETRY, FileIconJob, FileIcons, IconKey, IconLookup, IconSubject};

    fn retry_key() -> IconKey {
        IconKey::File("/retry/a.pdf".to_owned(), 16.0f32.to_bits())
    }

    const DEPTH: usize = 8;

    #[derive(Clone, Copy, Debug)]
    enum Step {
        Ask,
        FailureLands,
        HalfTheRetryPasses,
    }

    const STEPS: [Step; 3] = [Step::Ask, Step::FailureLands, Step::HalfTheRetryPasses];

    fn never_drawn(_: &str, _: f64) -> Option<Vec<u8>> {
        None
    }

    struct World {
        icons: FileIcons,
        now: Instant,
        in_flight: Option<u64>,
        failed_at: Option<Instant>,
        draws: usize,
    }

    impl World {
        fn started(now: Instant) -> Self {
            let mut world = Self {
                icons: FileIcons::default(),
                now,
                in_flight: None,
                failed_at: None,
                draws: 0,
            };
            assert!(world.ask(), "the first ask draws the icon");
            world
        }

        fn ask(&mut self) -> bool {
            if let IconLookup::Hit(found) = self.icons.look(&retry_key(), self.now) {
                assert!(found.is_none(), "a failing icon is never drawn");
                return false;
            }
            self.icons.queue(FileIconJob {
                key: retry_key(),
                subject: IconSubject::File("/retry/a.pdf".to_owned(), never_drawn),
                points: 16.0,
                request: 0,
            });
            let job = self.icons.next().expect("the asked icon is queued");
            let job = job.into_inner();
            assert_eq!(job.key, retry_key());
            self.in_flight = Some(job.request);
            self.failed_at = None;
            self.draws += 1;
            true
        }

        fn step(&mut self, step: Step, path: &[Step]) {
            match step {
                Step::Ask => {
                    let due = self.in_flight.is_none()
                        && self
                            .failed_at
                            .is_some_and(|at| self.now >= at + FILE_ICON_RETRY);
                    assert_eq!(
                        self.ask(),
                        due,
                        "an ask retries exactly when the recorded failure is a full retry old: {path:?}"
                    );
                }
                Step::FailureLands => {
                    if let Some(request) = self.in_flight.take() {
                        let shown = self.icons.drawn(retry_key(), request, None, self.now);
                        assert!(!shown, "a failure shows nothing");
                        self.failed_at = Some(self.now);
                    }
                }
                Step::HalfTheRetryPasses => self.now += FILE_ICON_RETRY / 2,
            }
        }
    }

    fn walk(path: &mut Vec<Step>, start: Instant, retried: &mut usize) {
        let mut world = World::started(start);
        for (at, step) in path.iter().enumerate() {
            world.step(*step, &path[..=at]);
        }
        assert!(
            world.icons.waiting.is_empty(),
            "every ask was taken to draw"
        );
        if world.draws > 1 {
            *retried += 1;
        }
        if path.len() == DEPTH {
            let mut settled = world;
            settled.step(Step::FailureLands, path);
            settled.step(Step::HalfTheRetryPasses, path);
            settled.step(Step::HalfTheRetryPasses, path);
            assert!(
                settled.ask(),
                "a failure that lands at any point is tried again once a retry passes: {path:?}"
            );
            return;
        }
        for step in STEPS {
            path.push(step);
            walk(path, start, retried);
            path.pop();
        }
    }

    #[test]
    fn a_failed_icon_is_retried_once_its_retry_passes_whenever_the_failure_lands() {
        let mut retried = 0;
        walk(&mut Vec::new(), Instant::now(), &mut retried);
        assert!(retried > 0, "the walk reaches a retry");
    }

    fn no_app_icon(_: i32, _: f64) -> Option<Vec<u8>> {
        None
    }

    fn app_job(pid: i32) -> FileIconJob {
        let subject = IconSubject::RunningApp(pid, no_app_icon);
        FileIconJob {
            key: subject.key(32.0),
            subject,
            points: 32.0,
            request: 0,
        }
    }

    fn app_key(pid: i32) -> IconKey {
        IconKey::RunningApp(pid, 32.0f32.to_bits())
    }

    #[test]
    fn a_running_app_icon_being_drawn_is_asked_for_once() {
        let mut icons = FileIcons::default();
        let now = Instant::now();
        assert!(matches!(icons.look(&app_key(7), now), IconLookup::Miss));
        assert!(icons.queue(app_job(7)).start_drawing);
        assert!(matches!(
            icons.look(&app_key(7), now),
            IconLookup::Hit(None)
        ));
        assert!(!icons.queue(app_job(8)).start_drawing);
        assert_eq!(icons.waiting.len(), 2);
        assert!(matches!(
            icons.look(&IconKey::RunningApp(7, 16.0f32.to_bits()), now),
            IconLookup::Miss
        ));
        assert!(matches!(
            icons.look(&IconKey::File("7".to_owned(), 32.0f32.to_bits()), now),
            IconLookup::Miss
        ));
    }

    #[test]
    fn a_worker_that_never_started_leaves_nothing_waiting_so_the_next_ask_retries() {
        let mut icons = FileIcons::default();
        let now = Instant::now();
        assert!(icons.queue(app_job(7)).start_drawing);
        assert!(!icons.queue(app_job(8)).start_drawing);
        icons.stop_drawing();
        assert!(icons.waiting.is_empty());
        assert!(matches!(icons.look(&app_key(7), now), IconLookup::Miss));
        assert!(matches!(icons.look(&app_key(8), now), IconLookup::Miss));
        assert!(icons.queue(app_job(7)).start_drawing);
    }

    #[test]
    fn a_running_app_icon_drawn_for_a_cleared_ask_is_not_put_back() {
        let mut icons = FileIcons::default();
        let now = Instant::now();
        icons.queue(app_job(7));
        let first = icons.next().expect("queued").into_inner();
        icons.stop_drawing();
        icons.queue(app_job(7));
        let image = std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![1]));
        assert!(!icons.drawn(first.key, first.request, Some(image), now));
        assert!(matches!(
            icons.look(&app_key(7), now),
            IconLookup::Hit(None)
        ));
    }

    fn no_browser_app(_: &str) -> Option<String> {
        None
    }

    fn browser_app_at(browser: &str) -> Option<String> {
        Some(format!("/Applications/{browser}.app"))
    }

    fn drawn_path(path: &str, points: f64) -> Option<Vec<u8>> {
        Some(format!("{path}@{points}").into_bytes())
    }

    #[test]
    fn a_browser_icon_finds_its_app_and_draws_it_in_one_job() {
        let found = IconSubject::BrowserApp("chrome".to_owned(), browser_app_at, drawn_path);
        assert_eq!(
            found.draw(32.0),
            Some(b"/Applications/chrome.app@32".to_vec())
        );
        let missing = IconSubject::BrowserApp("chrome".to_owned(), no_browser_app, drawn_path);
        assert_eq!(missing.draw(32.0), None);
        assert_eq!(
            found.key(32.0),
            IconKey::BrowserApp("chrome".to_owned(), 32.0f32.to_bits())
        );
        assert_ne!(
            found.key(32.0),
            IconKey::File("chrome".to_owned(), 32.0f32.to_bits())
        );
    }
}
