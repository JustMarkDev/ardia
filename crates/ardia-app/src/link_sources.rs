use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use ardia_state::DataDir;
use ardia_state::air_traffic::{LinkSource, SourceApp};
use ardia_state::link_routing::source_app_key;
use ardia_state::persistence::documents::{MAX_RECENT_APPS, load_recent_apps, save_recent_apps};
use ardia_state::settled::Settled;
use parking_lot::{Condvar, Mutex};

use crate::control_scope::{ControlScope, PerScope};

pub use crate::platform::link_sources::current_sender;

const REMEMBERED: usize = 64;

static SAVER: PerScope<Arc<Saver>> = PerScope::new();
static SENDERS: Mutex<VecDeque<(String, LinkSource)>> = Mutex::new(VecDeque::new());

pub fn remember(urls: &[String], source: &LinkSource) {
    if source.bundle_id.is_none() && source.app_name.is_none() {
        return;
    }
    let mut senders = SENDERS.lock();
    for url in urls.iter().filter(|u| !u.is_empty()) {
        senders.retain(|(known, _)| known != url);
        senders.push_back((url.clone(), source.clone()));
    }
    while senders.len() > REMEMBERED {
        senders.pop_front();
    }
}

pub fn take(url: &str) -> LinkSource {
    let mut senders = SENDERS.lock();
    let at = senders
        .iter()
        .position(|(known, _)| known == url || known.trim() == url);
    at.and_then(|i| senders.remove(i))
        .map(|(_, source)| source)
        .unwrap_or_default()
}

pub fn source_app_of(source: &LinkSource) -> Option<SourceApp> {
    let bundle_id = source
        .bundle_id
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .map(str::to_owned);
    let name = source
        .app_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .or_else(|| bundle_id.clone())?;
    Some(SourceApp { bundle_id, name })
}

pub fn with_recent_app(recent: &[SourceApp], source: &LinkSource) -> Option<Vec<SourceApp>> {
    let app = source_app_of(source)?;
    let key = source_app_key(&app);
    if recent
        .first()
        .is_some_and(|first| source_app_key(first) == key && first.name == app.name)
    {
        return None;
    }
    let mut next = vec![app];
    next.extend(recent.iter().filter(|a| source_app_key(a) != key).cloned());
    next.truncate(MAX_RECENT_APPS);
    Some(next)
}

type Noted = VecDeque<crate::counted::Counted<(PathBuf, LinkSource)>>;

#[derive(Default)]
struct Unsaved {
    sources: VecDeque<crate::counted::Counted<(PathBuf, LinkSource)>>,
    saving: bool,
    failed: bool,
}

impl Unsaved {
    fn add(&mut self, data_dir: &Path, source: &LinkSource) {
        let Some(app) = source_app_of(source) else {
            return;
        };
        let key = source_app_key(&app);
        self.sources.retain(|noted| {
            let (dir, known) = noted.get();
            dir != data_dir || source_app_of(known).is_some_and(|app| source_app_key(&app) != key)
        });
        self.sources.push_back(crate::counted::Counted::new((
            data_dir.to_path_buf(),
            source.clone(),
        )));
        while self.sources.len() > MAX_RECENT_APPS {
            self.sources.pop_front();
        }
    }

    fn needs_a_worker(&mut self) -> bool {
        !self.sources.is_empty() && !std::mem::replace(&mut self.saving, true)
    }

    fn take(&mut self) -> Noted {
        let taken = std::mem::take(&mut self.sources);
        self.saving = !taken.is_empty();
        taken
    }
}

#[derive(Default)]
struct Saver {
    unsaved: Mutex<Unsaved>,
    settled: Condvar,
}

impl Saver {
    fn current() -> Arc<Self> {
        SAVER.with(|saver| Arc::clone(saver))
    }

    fn start(
        self: &Arc<Self>,
        spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
    ) {
        if !self.unsaved.lock().needs_a_worker() {
            return;
        }
        let saver = Arc::clone(self);
        if let Err(problem) = spawn(Box::new(move || saver.save_all())) {
            let mut unsaved = self.unsaved.lock();
            unsaved.saving = false;
            unsaved.failed = true;
            log::warn!("[airTraffic] couldn't start saving link-sources.json: {problem}");
        }
    }

    fn save_all(&self) {
        loop {
            let taken = self.unsaved.lock().take();
            if taken.is_empty() {
                self.settled.notify_all();
                return;
            }
            let saved = save(taken);
            self.unsaved.lock().failed = !saved;
        }
    }

    fn settled_by(&self, deadline: Instant) -> Settled {
        let mut unsaved = self.unsaved.lock();
        while unsaved.saving {
            if self.settled.wait_until(&mut unsaved, deadline).timed_out() {
                break;
            }
        }
        Settled::of(!unsaved.saving, !unsaved.failed)
    }
}

fn on_a_worker(save: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
    let scope = ControlScope::current();
    crate::counted::utility_under("link-history", crate::counted::token(), move || {
        scope.run(save)
    })
}

pub fn note(data_dir: &Path, source: &LinkSource) {
    let saver = Saver::current();
    saver.unsaved.lock().add(data_dir, source);
    saver.start(on_a_worker);
}

pub fn saved_by(deadline: Instant) -> Settled {
    let saver = Saver::current();
    saver.start(on_a_worker);
    saver.settled_by(deadline)
}

fn save(noted: Noted) -> bool {
    let _counting = noted.back().map(crate::counted::Counted::enter);
    let mut by_dir: Vec<(PathBuf, Vec<LinkSource>)> = Vec::new();
    for (dir, source) in noted.into_iter().map(crate::counted::Counted::into_inner) {
        match by_dir.iter_mut().find(|(known, _)| *known == dir) {
            Some((_, sources)) => sources.push(source),
            None => by_dir.push((dir, vec![source])),
        }
    }
    let mut saved = true;
    for (dir, sources) in by_dir {
        let dir = DataDir::new(dir);
        let recent = load_recent_apps(&dir);
        if let Some(next) = with_recent_apps(&recent, &sources)
            && let Err(problem) = save_recent_apps(&dir, &next)
        {
            log::warn!("[airTraffic] couldn't save link-sources.json: {problem}");
            saved = false;
        }
    }
    saved
}

fn with_recent_apps(recent: &[SourceApp], sources: &[LinkSource]) -> Option<Vec<SourceApp>> {
    sources.iter().fold(None, |next, source| {
        with_recent_app(next.as_deref().unwrap_or(recent), source).or(next)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(bundle: Option<&str>, name: Option<&str>) -> LinkSource {
        LinkSource {
            bundle_id: bundle.map(str::to_owned),
            app_name: name.map(str::to_owned),
        }
    }

    #[test]
    fn senders_are_kept_per_url_and_taken_once() {
        let slack = source(Some("com.tinyspeck.slackmacgap"), Some("Slack"));
        remember(&["https://a.test/one".into()], &slack);
        remember(&["https://a.test/two".into()], &LinkSource::default());
        assert_eq!(take("https://a.test/one"), slack);
        assert_eq!(take("https://a.test/one"), LinkSource::default());
        assert_eq!(take("https://a.test/two"), LinkSource::default());
    }

    #[test]
    fn recent_apps_move_to_the_front_like_the_old_store() {
        let slack = source(Some("com.tinyspeck.slackmacgap"), Some("Slack"));
        let first = with_recent_app(&[], &slack).expect("added");
        assert_eq!(first[0].name, "Slack");
        assert!(with_recent_app(&first, &slack).is_none());
        let mail = source(Some("com.apple.mail"), None);
        let next = with_recent_app(&first, &mail).expect("added");
        assert_eq!(next[0].name, "com.apple.mail");
        assert_eq!(next[1].name, "Slack");
        assert!(with_recent_app(&next, &LinkSource::default()).is_none());
    }

    #[test]
    fn noting_a_source_writes_link_sources_json() {
        let _scope = ControlScope::isolated();
        let dir = tempfile::tempdir().expect("dir");
        let discord = source(Some("com.hnc.Discord"), Some("Discord"));
        note(dir.path(), &discord);
        assert_eq!(saved_by(soon()), Settled::DONE);
        let saved = load_recent_apps(&DataDir::new(dir.path().to_path_buf()));
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].bundle_id.as_deref(), Some("com.hnc.Discord"));
    }

    fn soon() -> Instant {
        Instant::now() + std::time::Duration::from_secs(20)
    }

    #[test]
    fn a_burst_of_links_needs_one_saver_and_a_short_list() {
        let mut unsaved = Unsaved::default();
        let dir = Path::new("/data");
        unsaved.add(dir, &LinkSource::default());
        assert!(
            !unsaved.needs_a_worker(),
            "a link without an app is not kept"
        );
        unsaved.add(dir, &source(Some("app.0"), None));
        assert!(unsaved.needs_a_worker());
        for k in 0..500 {
            let app = format!("app.{}", k % (2 * MAX_RECENT_APPS));
            unsaved.add(dir, &source(Some(&app), None));
            assert!(
                !unsaved.needs_a_worker(),
                "the one that is running takes it"
            );
            assert!(unsaved.sources.len() <= MAX_RECENT_APPS);
        }
        assert!(!unsaved.take().is_empty());
        unsaved.add(dir, &source(Some("late"), None));
        assert!(!unsaved.needs_a_worker());
        assert_eq!(unsaved.take().len(), 1, "one added during a save is next");
        assert!(unsaved.take().is_empty());
        unsaved.add(dir, &source(Some("next"), None));
        assert!(unsaved.needs_a_worker(), "then a new worker starts");
    }

    #[test]
    fn a_quit_waits_for_a_queued_save_and_no_longer_than_its_deadline() {
        let dir = tempfile::tempdir().expect("dir");
        let saver = Arc::new(Saver::default());
        assert_eq!(saver.settled_by(Instant::now()), Settled::DONE);
        let queued = std::cell::RefCell::new(None);
        saver
            .unsaved
            .lock()
            .add(dir.path(), &source(Some("com.hnc.Discord"), None));
        saver.start(|save| {
            *queued.borrow_mut() = Some(save);
            Ok(())
        });
        assert_eq!(saver.settled_by(Instant::now()), Settled::RUNNING);
        let save = queued.take().expect("a queued save");
        let worker = std::thread::spawn(save);
        assert_eq!(saver.settled_by(soon()), Settled::DONE);
        worker.join().expect("the worker");
        let saved = load_recent_apps(&DataDir::new(dir.path().to_path_buf()));
        assert_eq!(saved.len(), 1);
    }

    #[test]
    fn a_save_that_could_not_start_fails_at_once_and_the_next_one_keeps_it() {
        let dir = tempfile::tempdir().expect("dir");
        let saver = Arc::new(Saver::default());
        saver
            .unsaved
            .lock()
            .add(dir.path(), &source(Some("app.kept"), None));
        saver.start(|_| Err(std::io::Error::other("no threads left")));
        assert_eq!(saver.settled_by(soon()), Settled::FAILED);
        saver.start(|save| {
            save();
            Ok(())
        });
        assert_eq!(saver.settled_by(Instant::now()), Settled::DONE);
        let saved = load_recent_apps(&DataDir::new(dir.path().to_path_buf()));
        assert_eq!(saved[0].bundle_id.as_deref(), Some("app.kept"));
    }

    #[test]
    fn saving_in_batches_ends_like_saving_every_link() {
        let named = |app: usize, name: usize| {
            source(Some(&format!("app.{app}")), Some(&format!("Name {name}")))
        };
        let links: Vec<LinkSource> = (0..4).map(|k| named(k / 2, k % 2)).collect();
        let dir = Path::new("/data");
        for history in 0..4_usize.pow(5) {
            for saved_after in 0..32_u32 {
                let (mut every, mut batched) = (Vec::new(), Vec::new());
                let mut unsaved = Unsaved::default();
                let mut save = |unsaved: &mut Unsaved| {
                    let sources: Vec<LinkSource> = unsaved
                        .take()
                        .into_iter()
                        .map(|noted| noted.into_inner().1)
                        .collect();
                    if let Some(next) = with_recent_apps(&batched, &sources) {
                        batched = next;
                    }
                };
                for step in 0..5 {
                    let link = &links[history / 4_usize.pow(step) % 4];
                    if let Some(next) = with_recent_app(&every, link) {
                        every = next;
                    }
                    unsaved.add(dir, link);
                    if saved_after & (1 << step) != 0 {
                        save(&mut unsaved);
                    }
                }
                save(&mut unsaved);
                assert_eq!(batched, every, "history {history}, saves {saved_after:b}");
            }
        }
    }
}
