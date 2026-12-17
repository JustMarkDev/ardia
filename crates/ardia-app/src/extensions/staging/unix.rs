use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use ardia_fs::atomic;

use super::{
    STAGED_CRX_NAME, STAGED_THIS_RUN, STAGING_MARKER, STAGING_PREFIX, is_staging_name, refused,
};

#[cfg(test)]
thread_local! {
    static AFTER_STAGING_LISTED: std::cell::RefCell<Option<Box<dyn Fn()>>> =
        std::cell::RefCell::new(None);
}

pub struct StagedCrx {
    pub folder: PathBuf,
    pub file: PathBuf,
    root: OwnedFd,
    name: String,
}

impl Drop for StagedCrx {
    fn drop(&mut self) {
        match remove_staged_folder(self.root.as_fd(), OsStr::new(&self.name)) {
            Ok(true) => {}
            Ok(false) => log::warn!("a staged extension's folder changed, so it was left"),
            Err(problem) => log::warn!("a staged extension wasn't removed: {problem}"),
        }
        STAGED_THIS_RUN.lock().remove(&self.name);
    }
}

fn private_staging_folder(owner: u32, mode: u64, me: u32) -> io::Result<()> {
    if owner != me {
        return Err(refused("the staging folder belongs to someone else"));
    }
    if mode & 0o077 != 0 {
        return Err(refused("the staging folder is open to other users"));
    }
    Ok(())
}

fn open_staging_root(root: &Path, create: bool) -> io::Result<Option<OwnedFd>> {
    if create {
        if let Some(parent) = root.parent() {
            std::fs::create_dir_all(parent)?;
        }
        match std::fs::DirBuilder::new().mode(0o700).create(root) {
            Err(problem) if problem.kind() != io::ErrorKind::AlreadyExists => {
                return Err(problem);
            }
            _ => {}
        }
    }
    let dir = match atomic::open_dir_no_follow(root) {
        Ok(dir) => dir,
        Err(problem) if !create && problem.kind() == io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(problem) if problem.raw_os_error() == Some(libc::ELOOP) => {
            return Err(refused("the staging folder is a link"));
        }
        Err(problem) => return Err(problem),
    };
    let info = atomic::fstat(&dir)?;
    if !atomic::is_dir(&info) {
        return Err(refused("the staging folder isn't a folder"));
    }
    private_staging_folder(info.st_uid, u64::from(info.st_mode), unsafe {
        libc::geteuid()
    })?;
    Ok(Some(dir))
}

fn remove_staged_folder(root: BorrowedFd<'_>, name: &OsStr) -> io::Result<bool> {
    if !is_staging_name(name.as_bytes()) {
        return Ok(false);
    }
    let dir = match atomic::open_dir_at(root, name) {
        Ok(dir) => dir,
        Err(problem)
            if matches!(
                problem.raw_os_error(),
                Some(libc::ENOENT | libc::ELOOP | libc::ENOTDIR)
            ) =>
        {
            return Ok(false);
        }
        Err(problem) => return Err(problem),
    };
    let me = unsafe { libc::geteuid() };
    let info = atomic::fstat(&dir)?;
    if info.st_uid != me {
        return Ok(false);
    }
    let marker = OsStr::new(STAGING_MARKER);
    let staged = OsStr::new(STAGED_CRX_NAME);
    let entries = atomic::read_dir_names(&dir)?;
    let has_entry = |target: &OsStr| entries.iter().any(|entry| entry.as_os_str() == target);
    if !has_entry(marker)
        || entries
            .iter()
            .any(|entry| entry.as_os_str() != marker && entry.as_os_str() != staged)
    {
        return Ok(false);
    }
    let ours = |file: &OsStr| {
        atomic::fstat_at(&dir, file).map(|info| atomic::is_regular(&info) && info.st_uid == me)
    };
    if !ours(marker)? || (has_entry(staged) && !ours(staged)?) {
        return Ok(false);
    }
    #[cfg(test)]
    AFTER_STAGING_LISTED.with(|hook| {
        if let Some(hook) = hook.borrow().as_ref() {
            hook();
        }
    });
    for file in [staged, marker] {
        if !has_entry(file) {
            continue;
        }
        if !ours(file)? {
            return Ok(false);
        }
        if let Err(problem) = atomic::unlink_at(&dir, file)
            && problem.raw_os_error() != Some(libc::ENOENT)
        {
            return Err(problem);
        }
    }
    drop(dir);
    match atomic::remove_dir_at(root, name) {
        Ok(()) => Ok(true),
        Err(problem) => match problem.raw_os_error() {
            Some(libc::ENOENT) => Ok(true),
            Some(libc::ENOTEMPTY | libc::EEXIST) => Ok(false),
            _ => Err(problem),
        },
    }
}

pub fn stage_dropped_crx(path: &Path, root: &Path, limit: u64) -> io::Result<StagedCrx> {
    if !path.is_absolute()
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("crx"))
    {
        return Err(refused("not an absolute path to a .crx file"));
    }
    let source = File::from(atomic::open_path(path, libc::O_RDONLY | libc::O_NONBLOCK)?);
    let meta = source.metadata()?;
    if !meta.is_file() {
        return Err(refused("not a regular file"));
    }
    if meta.len() > limit {
        return Err(refused("over the size limit"));
    }
    let Some(root_fd) = open_staging_root(root, true)? else {
        return Err(refused("the staging folder is missing"));
    };
    let name = format!("{STAGING_PREFIX}{}", uuid::Uuid::new_v4().simple());
    STAGED_THIS_RUN.lock().insert(name.clone());
    if let Err(problem) = atomic::mkdir_at(&root_fd, &name, 0o700) {
        STAGED_THIS_RUN.lock().remove(&name);
        return Err(problem);
    }
    let folder = root.join(&name);
    let staged = StagedCrx {
        file: folder.join(STAGED_CRX_NAME),
        folder,
        root: root_fd,
        name,
    };
    let folder_fd = atomic::open_dir_at(&staged.root, &staged.name)?;
    drop(atomic::create_file_excl_at(
        &folder_fd,
        STAGING_MARKER,
        0o600,
    )?);
    let mut out = File::from(atomic::create_file_excl_at(
        &folder_fd,
        STAGED_CRX_NAME,
        0o600,
    )?);
    let copied = io::copy(&mut source.take(limit + 1), &mut out)?;
    if copied > limit {
        return Err(refused("over the size limit"));
    }
    out.sync_all()?;
    Ok(staged)
}

pub fn reclaim_dropped_crx_staging(root: &Path) -> io::Result<usize> {
    let Some(dir) = open_staging_root(root, false)? else {
        return Ok(0);
    };
    let mut reclaimed = 0;
    for name in atomic::read_dir_names(&dir)? {
        let staged_now = STAGED_THIS_RUN.lock();
        if name.to_str().is_some_and(|name| staged_now.contains(name)) {
            continue;
        }
        match remove_staged_folder(dir.as_fd(), &name) {
            Ok(true) => reclaimed += 1,
            Ok(false) => {}
            Err(problem) => log::warn!("an abandoned staged extension wasn't removed: {problem}"),
        }
    }
    Ok(reclaimed)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;

    use ardia_engine::BrowserEngine;
    use serde_json::json;

    use super::super::{DROPPED_CRX_FOLDER, MAX_DROPPED_CRX};
    use super::*;
    use crate::coordinator::AppCoordinator;

    fn a_crx_beside(root: &Path) -> PathBuf {
        let dropped = root.join("blocker.crx");
        std::fs::write(&dropped, b"Cr24 checked").unwrap();
        dropped
    }

    #[test]
    fn a_staging_folder_that_is_a_link_or_open_to_others_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let dropped = a_crx_beside(&root);
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o700)).unwrap();
        let linked = root.join("linked");
        std::os::unix::fs::symlink(&elsewhere, &linked).unwrap();
        assert!(
            stage_dropped_crx(&dropped, &linked, MAX_DROPPED_CRX).is_err(),
            "a linked staging folder was used"
        );
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);

        let shared = root.join("shared");
        std::fs::create_dir(&shared).unwrap();
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o770)).unwrap();
        assert!(
            stage_dropped_crx(&dropped, &shared, MAX_DROPPED_CRX).is_err(),
            "a group-writable staging folder was used"
        );
        assert_eq!(std::fs::read_dir(&shared).unwrap().count(), 0);

        let fresh = root.join("fresh");
        let staged = stage_dropped_crx(&dropped, &fresh, MAX_DROPPED_CRX).unwrap();
        assert_eq!(std::fs::read(&staged.file).unwrap(), b"Cr24 checked");
        assert_eq!(
            std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    #[test]
    fn a_staging_folder_owned_by_someone_else_is_refused() {
        let me = unsafe { libc::geteuid() };
        assert!(private_staging_folder(me, 0o40700, me).is_ok());
        assert!(private_staging_folder(me + 1, 0o40700, me).is_err());
        assert!(private_staging_folder(me, 0o40701, me).is_err());
        assert!(private_staging_folder(me, 0o40750, me).is_err());
        let dir = tempfile::tempdir().unwrap();
        let dropped = a_crx_beside(&std::fs::canonicalize(dir.path()).unwrap());
        let problem = stage_dropped_crx(&dropped, Path::new("/usr"), 64)
            .err()
            .expect("a root-owned folder was used");
        assert!(problem.to_string().contains("someone else"), "{problem}");
    }

    #[test]
    fn launch_reclaim_removes_only_folders_it_staged_and_leaves_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let dropped = a_crx_beside(&root);
        let staging = root.join(DROPPED_CRX_FOLDER);
        let live = stage_dropped_crx(&dropped, &staging, MAX_DROPPED_CRX).unwrap();
        let abandoned = stage_dropped_crx(&dropped, &staging, MAX_DROPPED_CRX).unwrap();
        let abandoned_folder = abandoned.folder.clone();
        std::mem::forget(abandoned);
        STAGED_THIS_RUN
            .lock()
            .remove(abandoned_folder.file_name().unwrap().to_str().unwrap());
        let outside = root.join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("keep.txt"), b"keep").unwrap();
        let unknown_folder = staging.join("someone-elses");
        std::fs::create_dir(&unknown_folder).unwrap();
        std::fs::write(unknown_folder.join("extension.crx"), b"theirs").unwrap();
        let unmarked = staging.join(format!("{STAGING_PREFIX}{}", "0".repeat(32)));
        std::fs::create_dir(&unmarked).unwrap();
        std::fs::write(unmarked.join("extension.crx"), b"no marker").unwrap();
        let crowded = staging.join(format!("{STAGING_PREFIX}{}", "1".repeat(32)));
        std::fs::create_dir(&crowded).unwrap();
        std::fs::write(crowded.join(STAGING_MARKER), b"").unwrap();
        std::fs::write(crowded.join("notes.txt"), b"not ours").unwrap();
        let linked = staging.join(format!("{STAGING_PREFIX}{}", "2".repeat(32)));
        std::os::unix::fs::symlink(&outside, &linked).unwrap();
        std::fs::write(staging.join("loose.txt"), b"loose").unwrap();
        assert_eq!(reclaim_dropped_crx_staging(&staging).unwrap(), 1);
        assert!(
            !abandoned_folder.exists(),
            "the abandoned staged drop is reclaimed"
        );
        assert!(unknown_folder.join("extension.crx").exists());
        assert!(unmarked.join("extension.crx").exists());
        assert!(crowded.join("notes.txt").exists());
        assert!(std::fs::symlink_metadata(&linked).is_ok());
        assert!(staging.join("loose.txt").exists());
        assert_eq!(std::fs::read(outside.join("keep.txt")).unwrap(), b"keep");
        assert_eq!(
            std::fs::read(&live.file).unwrap(),
            b"Cr24 checked",
            "a drop staged in this run is kept"
        );
        let folder = live.folder.clone();
        drop(live);
        assert!(!folder.exists());
        assert_eq!(
            reclaim_dropped_crx_staging(&root.join("missing")).unwrap(),
            0
        );
        let linked_root = root.join("linked");
        std::os::unix::fs::symlink(&outside, &linked_root).unwrap();
        assert!(reclaim_dropped_crx_staging(&linked_root).is_err());
        assert!(outside.join("keep.txt").exists());
    }

    #[test]
    fn clean_up_never_unlinks_a_file_that_appeared_after_it_listed_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let staging = root.join(DROPPED_CRX_FOLDER);
        let staged = stage_dropped_crx(&a_crx_beside(&root), &staging, MAX_DROPPED_CRX).unwrap();
        let folder = staged.folder.clone();
        std::mem::forget(staged);
        STAGED_THIS_RUN
            .lock()
            .remove(folder.file_name().unwrap().to_str().unwrap());
        std::fs::remove_file(folder.join(STAGED_CRX_NAME)).unwrap();
        let late = folder.join(STAGED_CRX_NAME);
        let planted = late.clone();
        AFTER_STAGING_LISTED.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                std::fs::write(&planted, b"appeared later").unwrap();
            }));
        });
        let reclaimed = reclaim_dropped_crx_staging(&staging);
        AFTER_STAGING_LISTED.with(|hook| hook.borrow_mut().take());
        assert_eq!(reclaimed.unwrap(), 0, "a folder that changed isn't counted");
        assert_eq!(
            std::fs::read(&late).unwrap(),
            b"appeared later",
            "the late file is left alone"
        );
    }

    type SeenInstalls = Arc<parking_lot::Mutex<Vec<(String, Vec<u8>)>>>;

    fn dropping_app(
        root: &Path,
    ) -> (
        Arc<AppCoordinator>,
        Arc<ardia_engine::MockBrowserEngine>,
        SeenInstalls,
    ) {
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("crx-staging"),
        ));
        let engine = Arc::new(ardia_engine::MockBrowserEngine::started());
        let seen = SeenInstalls::default();
        let saw = seen.clone();
        engine.set_service_handler("ac_extensions_install_crx", move |_, args| {
            let path = args["path"].as_str().unwrap_or_default().to_owned();
            let bytes = std::fs::read(&path).unwrap_or_default();
            saw.lock().push((path, bytes));
            Ok(json!({"id": "abcdefghijklmnopabcdefghijklmnop"}))
        });
        let shared: Arc<dyn ardia_engine::BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(
            store,
            shared,
            crate::CoordinatorConfig {
                data_dir: Some(root.to_path_buf()),
                ..crate::CoordinatorConfig::default()
            },
        );
        app.start();
        app.pump();
        (app, engine, seen)
    }

    fn installs(engine: &ardia_engine::MockBrowserEngine) -> usize {
        engine
            .calls()
            .into_iter()
            .filter(|call| {
                matches!(
                    call,
                    ardia_engine::mock::MockCall::Service { name, .. }
                        if name == "ac_extensions_install_crx"
                )
            })
            .count()
    }

    fn pump_until(app: &AppCoordinator, done: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !done() && std::time::Instant::now() < deadline {
            app.pump();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        app.pump();
    }

    #[test]
    fn a_dropped_crx_is_staged_off_the_calling_thread_then_installed_from_the_staged_copy() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let dropped = a_crx_beside(&root);
        let staging = root.join(DROPPED_CRX_FOLDER);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&staging)
            .unwrap();
        let abandoned = staging.join(format!("{STAGING_PREFIX}{}", "a".repeat(32)));
        std::fs::create_dir(&abandoned).unwrap();
        std::fs::write(abandoned.join(STAGING_MARKER), b"").unwrap();
        std::fs::write(abandoned.join("extension.crx"), b"left").unwrap();
        let (app, engine, seen) = dropping_app(&root);
        pump_until(&app, || !abandoned.exists());
        assert!(
            !abandoned.exists(),
            "a launch reclaims what a quit left staged"
        );
        let window = app.focused_window().expect("a window");
        app.install_dropped_crx(&window, dropped.to_str().unwrap());
        assert_eq!(
            installs(&engine),
            0,
            "the copy runs on a worker, so nothing is installed before the caller returns"
        );
        pump_until(&app, || installs(&engine) > 0);
        let seen = seen.lock().clone();
        assert_eq!(seen.len(), 1);
        assert!(Path::new(&seen[0].0).starts_with(&staging));
        assert_eq!(seen[0].1, b"Cr24 checked");
        assert_eq!(
            std::fs::read_dir(&staging).unwrap().count(),
            0,
            "the staged copy goes once the install replies"
        );
    }

    #[test]
    fn repeated_crx_drops_share_staging_slots() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let dropped = a_crx_beside(&root);
        let (app, engine, _) = dropping_app(&root);
        let window = app.focused_window().unwrap();
        let path = dropped.to_str().unwrap();

        for _ in 0..5 {
            app.install_dropped_crx(&window, path);
        }
        let state = app.store().snapshot();
        let toasts = &state.window(window.as_str()).unwrap().chrome.toasts;
        assert!(
            toasts
                .iter()
                .any(|toast| toast.message.contains("Too many extension installs"))
        );

        let staging = root.join(DROPPED_CRX_FOLDER);
        let finished = |total| {
            installs(&engine) >= total
                && std::fs::read_dir(&staging).is_ok_and(|mut files| files.next().is_none())
        };
        pump_until(&app, || finished(4));
        assert!(finished(4));
        assert_eq!(installs(&engine), 4);

        app.install_dropped_crx(&window, path);
        pump_until(&app, || finished(5));
        assert!(finished(5));
        assert_eq!(installs(&engine), 5);
    }

    #[test]
    fn a_crx_dropped_on_a_page_is_staged_like_one_dropped_on_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let dropped = a_crx_beside(&root);
        let page = root.join("page.html");
        std::fs::write(&page, b"<p>").unwrap();
        let (app, engine, seen) = dropping_app(&root);
        let window = app.focused_window().unwrap();
        let previous_profile = app
            .store()
            .snapshot()
            .window(window.as_str())
            .unwrap()
            .profile_id
            .clone();
        let profile = app
            .dispatch_action(ardia_state::Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        let state_tab = app
            .dispatch_action(ardia_state::Action::NewTab {
                window: window.clone(),
                tab: ardia_state::NewTab {
                    profile: Some(profile.clone()),
                    url: Some("https://example.test/".into()),
                    ..Default::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        pump_until(&app, || app.engine_tab(&state_tab).is_some());
        let tab = app.engine_tab(&state_tab).unwrap();
        app.dispatch_action(ardia_state::Action::SwitchProfile {
            window: window.clone(),
            profile: previous_profile,
        })
        .unwrap();
        app.pump();
        assert_ne!(
            app.store()
                .snapshot()
                .window(window.as_str())
                .unwrap()
                .profile_id,
            profile
        );
        let path = |file: &Path| file.to_string_lossy().into_owned();
        engine.emit(ardia_engine::EngineEvent::ExtensionFilesDropped {
            tab: None,
            paths: vec![path(&dropped)],
        });
        engine.emit(ardia_engine::EngineEvent::ExtensionFilesDropped {
            tab: Some(tab),
            paths: vec![path(&dropped), path(&page)],
        });
        app.pump();
        engine.emit(ardia_engine::EngineEvent::ExtensionFilesDropped {
            tab: Some(tab),
            paths: vec![path(&dropped)],
        });
        pump_until(&app, || installs(&engine) > 0);
        let install_profile = app.service_profile_dir(&profile).unwrap();
        assert!(engine.calls().iter().any(|call| {
            matches!(
                call,
                ardia_engine::mock::MockCall::Service { name, profile_dir, args }
                    if name == "ac_extensions_install_crx" && profile_dir == &install_profile
                        && args["tabId"] == engine.tab_info(tab).unwrap().tab_id
            )
        }));
        let seen = seen.lock().clone();
        assert_eq!(
            seen.len(),
            1,
            "a drop with a file that isn't a .crx installs nothing"
        );
        let staging = root.join(DROPPED_CRX_FOLDER);
        assert!(
            Path::new(&seen[0].0).starts_with(&staging),
            "{} wasn't staged",
            seen[0].0
        );
        assert_eq!(seen[0].1, b"Cr24 checked");
        assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);
    }

    #[test]
    fn a_dropped_crx_is_copied_from_the_file_that_was_checked_into_a_private_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let dropped = root.join("blocker.crx");
        std::fs::write(&dropped, b"Cr24 checked").unwrap();
        let staging = root.join("staging");
        let staged = stage_dropped_crx(&dropped, &staging, MAX_DROPPED_CRX).unwrap();
        std::fs::write(&dropped, b"swapped after the check").unwrap();
        assert_eq!(std::fs::read(&staged.file).unwrap(), b"Cr24 checked");
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&staged.folder), 0o700);
        assert_eq!(mode(&staged.file), 0o600);
        let folder = staged.folder.clone();
        drop(staged);
        assert!(
            !folder.exists(),
            "the staged copy goes once the install is done"
        );

        let fifo = root.join("pipe.crx");
        let name = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let (done, finished) = std::sync::mpsc::channel();
        let (fifo_path, fifo_staging) = (fifo, staging.clone());
        std::thread::spawn(move || {
            let _ =
                done.send(stage_dropped_crx(&fifo_path, &fifo_staging, MAX_DROPPED_CRX).is_err());
        });
        assert_eq!(
            finished.recv_timeout(std::time::Duration::from_secs(5)),
            Ok(true),
            "a FIFO is refused at once"
        );
        std::fs::create_dir(root.join("folder.crx")).unwrap();
        let big = std::fs::File::create(root.join("big.crx")).unwrap();
        big.set_len(65).unwrap();
        std::fs::write(root.join("page.html"), b"<p>").unwrap();
        for refused in [
            root.join("folder.crx"),
            root.join("big.crx"),
            root.join("missing.crx"),
            root.join("page.html"),
            PathBuf::from("relative.crx"),
        ] {
            assert!(
                stage_dropped_crx(&refused, &staging, 64).is_err(),
                "{refused:?} was staged"
            );
        }
        assert_eq!(
            std::fs::read_dir(&staging).unwrap().count(),
            0,
            "a refused drop leaves nothing staged"
        );
    }
}
