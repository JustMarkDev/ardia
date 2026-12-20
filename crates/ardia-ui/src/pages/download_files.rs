use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use ardia_state::DownloadId;
use ardia_state::downloads::{Download, DownloadList, DownloadState, FileIdentity, TrashRequest};
use gpui::App;

#[derive(Clone, Copy, Default)]
struct FileCheck {
    found: Option<bool>,
    stale: bool,
    probing: bool,
    asked: u64,
}

impl FileCheck {
    fn ask(&mut self) -> u64 {
        self.stale = false;
        self.probing = true;
        self.asked += 1;
        self.asked
    }
}

type Probe = (String, u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuScope {
    Page,
    Panel,
}

pub struct MenuProbe {
    probe: Option<Probe>,
    scope: MenuScope,
    request: u64,
}

thread_local! {
    static EXISTS: RefCell<HashMap<String, FileCheck>> = RefCell::new(HashMap::new());
    static WAITING: RefCell<Vec<Probe>> = const { RefCell::new(Vec::new()) };
    static FINISHED: RefCell<Vec<(DownloadId, String)>> = const { RefCell::new(Vec::new()) };
    static MENU_REQUESTS: Cell<[u64; 2]> = const { Cell::new([0; 2]) };
}

pub fn recheck_files() {
    EXISTS.with(|cell| {
        for check in cell.borrow_mut().values_mut() {
            check.stale = true;
        }
    });
    crate::primitives::file_drag::forget_verdicts();
}

pub(super) fn recheck_when_finished_changed(list: &DownloadList) {
    let finished: Vec<(DownloadId, String)> = list
        .items()
        .iter()
        .filter(|download| download.state == DownloadState::Finished)
        .map(|download| (download.id.clone(), download.path.clone()))
        .collect();
    let changed = FINISHED.with(|cell| {
        let mut known = cell.borrow_mut();
        let changed = *known != finished;
        if changed {
            forget_unlisted_checks(&finished);
            *known = finished;
        }
        changed
    });
    if changed {
        recheck_files();
    }
}

fn forget_unlisted_checks(finished: &[(DownloadId, String)]) {
    let listed: std::collections::HashSet<&str> =
        finished.iter().map(|(_, path)| path.as_str()).collect();
    EXISTS.with(|cell| {
        cell.borrow_mut()
            .retain(|path, check| check.probing || listed.contains(path.as_str()))
    });
}

pub fn recheck_file(path: &str) {
    EXISTS.with(|cell| {
        if let Some(check) = cell.borrow_mut().get_mut(path) {
            check.stale = true;
        }
    });
    crate::primitives::file_drag::forget_verdict(std::path::Path::new(path));
}

pub fn file_exists(download: &Download) -> bool {
    download.state != DownloadState::Finished
        || (!download.path.is_empty() && known_file(download) != Some(false))
}

pub(super) fn known_file(download: &Download) -> Option<bool> {
    if download.state != DownloadState::Finished || download.path.is_empty() {
        return None;
    }
    EXISTS.with(|cell| {
        let mut checks = cell.borrow_mut();
        if !checks.contains_key(&download.path) {
            checks.insert(
                download.path.clone(),
                FileCheck {
                    stale: true,
                    ..FileCheck::default()
                },
            );
        }
        let check = checks.get_mut(&download.path)?;
        if check.stale && !check.probing {
            let asked = check.ask();
            WAITING.with(|waiting| waiting.borrow_mut().push((download.path.clone(), asked)));
        }
        check.found
    })
}

fn file_found(path: &str) -> bool {
    FileIdentity::of(path).is_some()
}

fn settle_probe(
    checks: &mut HashMap<String, FileCheck>,
    probe: Probe,
    present: bool,
) -> Option<bool> {
    let (path, asked) = probe;
    let check = checks.get_mut(&path)?;
    if check.asked != asked {
        return None;
    }
    let changed = check.found.unwrap_or(true) != present;
    check.found = Some(present);
    if check.stale {
        let again = check.ask();
        WAITING.with(|waiting| waiting.borrow_mut().push((path, again)));
    } else {
        check.probing = false;
    }
    Some(changed)
}

fn settle_probes(found: Vec<(Probe, bool)>) -> bool {
    EXISTS.with(|cell| {
        let mut checks = cell.borrow_mut();
        found.into_iter().fold(false, |changed, (probe, present)| {
            settle_probe(&mut checks, probe, present).unwrap_or(false) || changed
        })
    })
}

fn take_waiting_probes() -> Vec<Probe> {
    WAITING.with(|waiting| std::mem::take(&mut *waiting.borrow_mut()))
}

fn run_probes(waiting: Vec<Probe>) -> Vec<(Probe, bool)> {
    waiting
        .into_iter()
        .map(|probe| {
            let present = file_found(&probe.0);
            (probe, present)
        })
        .collect()
}

fn has_pending_or_unsettled_probes() -> bool {
    if WAITING.with(|waiting| !waiting.borrow().is_empty()) {
        return true;
    }
    FINISHED.with(|finished| {
        let finished = finished.borrow();
        if finished.is_empty() {
            return false;
        }
        EXISTS.with(|exists| {
            let checks = exists.borrow();
            finished.iter().any(|(_, path)| {
                !path.is_empty()
                    && checks
                        .get(path)
                        .is_none_or(|check| check.stale && !check.probing)
            })
        })
    })
}

pub fn probe_files_after_draw(cx: &mut App) {
    if has_pending_or_unsettled_probes() {
        cx.defer(probe_waiting_files);
    }
}

fn probe_waiting_files(cx: &mut App) {
    let waiting = take_waiting_probes();
    if waiting.is_empty() {
        return;
    }
    let probe = cx
        .background_executor()
        .spawn(async move { run_probes(waiting) });
    cx.spawn(async move |cx: &mut gpui::AsyncApp| {
        let changed = settle_probes(probe.await);
        cx.update(|cx| {
            if changed {
                cx.refresh_windows();
            }
            probe_waiting_files(cx);
        });
    })
    .detach();
}

fn request_index(scope: MenuScope) -> usize {
    match scope {
        MenuScope::Page => 0,
        MenuScope::Panel => 1,
    }
}

fn next_menu_request(scope: MenuScope) -> u64 {
    MENU_REQUESTS.with(|requests| {
        let mut all = requests.get();
        all[request_index(scope)] += 1;
        requests.set(all);
        all[request_index(scope)]
    })
}

pub fn forget_menu_requests(scope: MenuScope) {
    next_menu_request(scope);
}

pub fn begin_menu_probe(download: &Download, scope: MenuScope) -> MenuProbe {
    crate::primitives::file_drag::forget_verdict(std::path::Path::new(&download.path));
    let request = next_menu_request(scope);
    let probe =
        (download.state == DownloadState::Finished && !download.path.is_empty()).then(|| {
            let path = download.path.clone();
            let asked =
                EXISTS.with(|cell| cell.borrow_mut().entry(path.clone()).or_default().ask());
            (path, asked)
        });
    MenuProbe {
        probe,
        scope,
        request,
    }
}

pub fn finish_menu_probe(menu: MenuProbe, present: Option<bool>) -> (bool, bool) {
    let settled = match (menu.probe, present) {
        (Some(probe), Some(present)) => {
            EXISTS.with(|cell| settle_probe(&mut cell.borrow_mut(), probe, present))
        }
        _ => Some(false),
    };
    let current =
        MENU_REQUESTS.with(|requests| requests.get()[request_index(menu.scope)] == menu.request);
    (settled.unwrap_or(false), settled.is_some() && current)
}

pub fn after_file_probe(
    download: &Download,
    scope: MenuScope,
    cx: &mut App,
    then: impl FnOnce(&mut App) + 'static,
) {
    let menu = begin_menu_probe(download, scope);
    let Some((path, _)) = menu.probe.clone() else {
        if finish_menu_probe(menu, None).1 {
            then(cx);
        }
        return;
    };
    let probe = cx
        .background_executor()
        .spawn(async move { file_found(&path) });
    cx.spawn(async move |cx: &mut gpui::AsyncApp| {
        let (changed, run) = finish_menu_probe(menu, Some(probe.await));
        cx.update(|cx| {
            if changed {
                cx.refresh_windows();
            }
            probe_waiting_files(cx);
            if run {
                then(cx);
            }
        });
    })
    .detach();
}

#[cfg(test)]
pub(crate) fn settle_file_probes_now() {
    settle_probes(run_probes(take_waiting_probes()));
}

pub fn trash_request(download: &Download) -> Option<TrashRequest> {
    (download.state == DownloadState::Finished
        && !download.path.is_empty()
        && file_exists(download))
    .then(|| TrashRequest {
        download: download.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finished(name: &str) -> Download {
        Download {
            id: DownloadId::new(name),
            url: format!("https://files.example/{name}"),
            filename: name.into(),
            path: std::env::temp_dir()
                .join(format!("ardia-menu-probe-{}-{name}", std::process::id()))
                .to_string_lossy()
                .into_owned(),
            state: DownloadState::Finished,
            failure_reason: None,
            paused: false,
            dangerous: None,
            received: 1.0,
            total: 1.0,
            speed: 0.0,
            mime_type: String::new(),
            profile: None,
            off_the_record: None,
            staging: None,
            start_time: None,
            file: None,
            extra: Default::default(),
        }
    }

    fn answers(present: bool) -> Vec<(Probe, bool)> {
        take_waiting_probes()
            .into_iter()
            .map(|probe| (probe, present))
            .collect()
    }

    #[test]
    fn an_older_probe_never_overrides_a_newer_one_after_the_file_leaves_and_returns() {
        let file = finished("in-flight.zip");
        let listed = || DownloadList::from_saved(vec![file.clone()]);
        recheck_when_finished_changed(&listed());
        known_file(&file);
        let older = answers(false);
        recheck_when_finished_changed(&DownloadList::from_saved(Vec::new()));
        recheck_when_finished_changed(&listed());
        known_file(&file);
        settle_probes(answers(true));
        settle_probes(older);
        settle_probes(answers(true));
        assert!(file_exists(&file), "the newest probe decides");
    }

    #[test]
    fn checks_for_downloads_that_left_the_list_are_forgotten() {
        let kept = finished("kept.zip");
        let gone = finished("gone.zip");
        known_file(&kept);
        known_file(&gone);
        settle_probes(answers(true));
        let checked = |path: &str| EXISTS.with(|cell| cell.borrow().contains_key(path));
        assert!(checked(&gone.path));
        recheck_when_finished_changed(&DownloadList::from_saved(vec![kept.clone()]));
        assert!(checked(&kept.path));
        assert!(!checked(&gone.path));
    }

    #[test]
    fn a_newer_menu_request_wins_when_probes_finish_out_of_order() {
        let file = finished("out-of-order.zip");
        let older = begin_menu_probe(&file, MenuScope::Page);
        let newer = begin_menu_probe(&file, MenuScope::Page);
        assert!(finish_menu_probe(newer, Some(false)).1);
        assert!(!file_exists(&file));
        assert!(
            !finish_menu_probe(older, Some(true)).1,
            "the older request neither opens a menu nor overwrites the newer answer"
        );
        assert!(!file_exists(&file));
    }

    #[test]
    fn only_the_newest_menu_request_opens_when_probes_finish_in_order() {
        let file = finished("in-order.zip");
        let older = begin_menu_probe(&file, MenuScope::Page);
        let newer = begin_menu_probe(&file, MenuScope::Page);
        assert!(!finish_menu_probe(older, Some(true)).1);
        assert!(finish_menu_probe(newer, Some(true)).1);
        assert!(file_exists(&file));
    }

    #[test]
    fn a_superseded_probe_answer_opens_no_menu_even_for_the_current_request() {
        let file = finished("superseded.zip");
        let page = begin_menu_probe(&file, MenuScope::Page);
        let panel = begin_menu_probe(&file, MenuScope::Panel);
        assert!(
            !finish_menu_probe(page, Some(true)).1,
            "the page menu doesn't open on the cached answer its probe lost to a newer one"
        );
        assert!(finish_menu_probe(panel, Some(false)).1);
        assert!(!file_exists(&file));
    }

    #[test]
    fn dismissing_cancels_a_pending_menu_but_keeps_its_answer() {
        let file = finished("dismissed.zip");
        let pending = begin_menu_probe(&file, MenuScope::Panel);
        forget_menu_requests(MenuScope::Panel);
        assert_eq!(finish_menu_probe(pending, Some(false)), (true, false));
        assert!(!file_exists(&file), "the probe still updates the row");
    }

    #[test]
    fn dismissing_the_panel_leaves_a_page_menu_request_alone() {
        let file = finished("other-scope.zip");
        let pending = begin_menu_probe(&file, MenuScope::Page);
        forget_menu_requests(MenuScope::Panel);
        assert!(finish_menu_probe(pending, Some(true)).1);
    }
}
