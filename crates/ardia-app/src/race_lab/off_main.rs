use super::{Lab, LabOptions};

mod trash {
    use std::sync::Mutex;

    use ardia_state::Action;
    use ardia_state::downloads::{Download, DownloadState, TrashRequest};

    use super::{Lab, LabOptions};
    use crate::native_ui::Trashed;

    static MOVED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn trash_folder(path: &str) -> std::path::PathBuf {
        let folder = std::path::Path::new(path)
            .parent()
            .expect("parent")
            .join("Trash");
        std::fs::create_dir_all(&folder).expect("trash folder");
        folder
    }

    fn into_trash(path: &str) -> std::path::PathBuf {
        let name = std::path::Path::new(path).file_name().expect("name");
        let landed = trash_folder(path).join(name);
        std::fs::rename(path, &landed).expect("moved to the trash");
        landed
    }

    fn pretend_to_move(path: &str) -> Trashed {
        MOVED.lock().expect("moved").push(path.to_owned());
        Trashed::Moved {
            landed: Some(into_trash(path)),
        }
    }

    fn swap_then_trash(path: &str) -> Trashed {
        std::fs::rename(path, format!("{path}.ours")).expect("swapped out");
        std::fs::write(path, b"someone else's file").expect("swapped in");
        Trashed::Moved {
            landed: Some(into_trash(path)),
        }
    }

    fn swap_trash_then_retake(path: &str) -> Trashed {
        let trashed = swap_then_trash(path);
        std::fs::write(path, b"a new download").expect("retaken");
        trashed
    }

    fn trashed_without_a_place(path: &str) -> Trashed {
        into_trash(path);
        Trashed::Moved { landed: None }
    }

    fn moved(path: &str) -> bool {
        MOVED.lock().expect("moved").iter().any(|p| p == path)
    }

    fn finished(path: &str) -> Download {
        serde_json::from_value(serde_json::json!({
            "id": "trash-d1",
            "url": "https://files.example/a.zip",
            "filename": "a.zip",
            "path": path,
            "state": "finished",
            "received": 3.0,
            "total": 3.0,
            "startTime": 1000.0,
        }))
        .expect("download")
    }

    fn ask(lab: &Lab, request: TrashRequest) -> bool {
        futures::executor::block_on(lab.app.trash_download_with(request, pretend_to_move))
            .unwrap_or(false)
    }

    fn upsert(lab: &Lab, download: &Download) {
        lab.app
            .store()
            .dispatch(Action::UpsertDownload {
                download: Box::new(download.clone()),
            })
            .expect("upsert");
    }

    #[test]
    fn move_to_trash_checks_the_row_and_the_file_again_before_moving() {
        let lab = Lab::new(LabOptions::default());
        let dir = scratch("trash-lab");
        let path = dir.join("a.zip").to_string_lossy().into_owned();
        finish_in_engine(&lab, "trash-d1", &path);
        let chosen = lab
            .app
            .store()
            .snapshot()
            .downloads
            .get("trash-d1")
            .cloned()
            .expect("row");
        let request = TrashRequest {
            download: chosen.clone(),
        };
        let mut again = chosen.clone();
        again.state = DownloadState::Downloading;
        upsert(&lab, &again);
        assert!(!ask(&lab, request.clone()), "the row is downloading again");
        assert!(!moved(&path));
        lab.app
            .store()
            .dispatch(Action::RemoveDownload {
                id: "trash-d1".into(),
            })
            .expect("removed");
        assert!(!ask(&lab, request.clone()), "the row is gone");
        assert!(!moved(&path));
        upsert(&lab, &chosen);
        std::fs::remove_file(&path).expect("gone");
        std::fs::write(&path, b"a different file").expect("replaced");
        assert!(!ask(&lab, request.clone()), "another file took its place");
        assert!(!moved(&path));
        std::fs::remove_file(&path).expect("gone");
        assert!(!ask(&lab, request), "the file is gone");
        assert!(!moved(&path));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn trash_finished(
        lab: &Lab,
        id: &str,
        path: &str,
        move_to_trash: crate::native_ui::MoveToTrash,
    ) -> bool {
        finish_in_engine(lab, id, path);
        let chosen = lab
            .app
            .store()
            .snapshot()
            .downloads
            .get(id)
            .cloned()
            .expect("row");
        futures::executor::block_on(
            lab.app
                .trash_download_with(TrashRequest { download: chosen }, move_to_trash),
        )
        .unwrap_or(false)
    }

    fn in_the_trash(path: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(trash_folder(path))
            .expect("trash")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_file_swapped_in_as_the_download_moves_to_the_trash_is_put_back() {
        let lab = Lab::new(LabOptions::default());
        let dir = scratch("trash-swap-lab");
        let path = dir.join("a.zip").to_string_lossy().into_owned();
        let moved = trash_finished(&lab, "trash-d1", &path, swap_then_trash);
        assert!(!moved, "a swapped-in file moving isn't the download moving");
        assert_eq!(
            std::fs::read(&path).expect("put back"),
            b"someone else's file",
            "the swapped-in file is back where it was"
        );
        assert!(
            in_the_trash(&path).is_empty(),
            "nothing is left in the Trash"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_put_back_never_replaces_a_file_that_took_the_path_again() {
        let lab = Lab::new(LabOptions::default());
        let dir = scratch("trash-retaken-lab");
        let path = dir.join("b.zip").to_string_lossy().into_owned();
        let moved = trash_finished(&lab, "trash-d2", &path, swap_trash_then_retake);
        assert!(!moved);
        assert_eq!(
            std::fs::read(&path).expect("kept"),
            b"a new download",
            "the file that took the path again is untouched"
        );
        assert_eq!(
            in_the_trash(&path),
            vec!["b.zip".to_owned()],
            "the swapped-in file stays in the Trash under its own name"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_move_the_trash_took_without_saying_where_still_counts_as_moved() {
        let lab = Lab::new(LabOptions::default());
        let dir = scratch("trash-nowhere-lab");
        let path = dir.join("c.zip").to_string_lossy().into_owned();
        assert!(
            trash_finished(&lab, "trash-d3", &path, trashed_without_a_place),
            "the Trash took the file, so the download isn't reported as left in place"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_put_back_moves_only_the_item_it_saw_in_the_trash() {
        let dir = scratch("trash-put-back-source");
        let landed = dir.join("in-trash.zip").to_string_lossy().into_owned();
        let other = dir.join("other.zip").to_string_lossy().into_owned();
        let to = dir.join("to.zip").to_string_lossy().into_owned();
        std::fs::write(&landed, b"an unrelated item that took the Trash name").expect("landed");
        std::fs::write(&other, b"the item that was seen").expect("other");
        let seen = ardia_state::downloads::FileIdentity::without_following(&other).expect("seen");
        assert!(!crate::library_actions::put_back(&landed, seen, &to));
        assert!(
            !std::path::Path::new(&to).exists(),
            "nothing moves to the download's path"
        );
        assert_eq!(
            std::fs::read(&landed).expect("still there"),
            b"an unrelated item that took the Trash name",
            "the unrelated item keeps its name in the Trash"
        );
        assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_put_back_works_for_the_longest_names_a_folder_allows() {
        let dir = scratch("trash-put-back-long");
        let name = format!("{}.zip", "n".repeat(251));
        let landed = trash_folder(&dir.join("x").to_string_lossy())
            .join(&name)
            .to_string_lossy()
            .into_owned();
        let to = dir.join(&name).to_string_lossy().into_owned();
        std::fs::write(&landed, b"the swapped-in file").expect("landed");
        let seen = ardia_state::downloads::FileIdentity::without_following(&landed).expect("seen");
        assert!(crate::library_actions::put_back(&landed, seen, &to));
        assert_eq!(std::fs::read(&to).expect("back"), b"the swapped-in file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn engine_item(id: &str, path: &str, state: &str) -> ardia_engine::DownloadItem {
        ardia_engine::DownloadItem {
            id: id.into(),
            url: format!("https://files.example/{id}"),
            filename: format!("{id}.zip"),
            path: path.into(),
            state: state.into(),
            received: 3.0,
            total: 3.0,
            start_time: 1000.0,
            ..Default::default()
        }
    }

    fn finish_in_engine(lab: &Lab, id: &str, path: &str) {
        lab.app
            .engine_download_changed(None, engine_item(id, path, "downloading"));
        std::fs::write(path, b"abc").expect("the download lands");
        lab.app
            .engine_download_changed(None, engine_item(id, path, "finished"));
    }

    fn chosen_from_the_menu(lab: &Lab, id: &str) -> TrashRequest {
        ardia_ui::pages::downloads::recheck_files();
        let row = lab
            .app
            .store()
            .snapshot()
            .downloads
            .get(id)
            .cloned()
            .expect("row");
        ardia_ui::pages::downloads::trash_request(&row).expect("the menu offers Move to Trash")
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ardia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    #[test]
    fn a_file_that_replaced_the_download_after_it_finished_is_left_alone() {
        let lab = Lab::new(LabOptions::default());
        let dir = scratch("trash-replaced");
        let path = dir.join("r.zip").to_string_lossy().into_owned();
        finish_in_engine(&lab, "trash-r", &path);
        std::fs::remove_file(&path).expect("gone");
        std::fs::write(&path, b"someone else's file").expect("replaced");
        let request = chosen_from_the_menu(&lab, "trash-r");
        assert!(
            !ask(&lab, request),
            "the file at the path isn't the one that was downloaded"
        );
        assert!(!moved(&path));
        assert!(
            lab.app
                .store()
                .snapshot()
                .downloads
                .get("trash-r")
                .is_some(),
            "its row stays"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_unchanged_downloaded_file_is_moved() {
        let lab = Lab::new(LabOptions::default());
        let dir = scratch("trash-same");
        let path = dir.join("s.zip").to_string_lossy().into_owned();
        finish_in_engine(&lab, "trash-s", &path);
        let request = chosen_from_the_menu(&lab, "trash-s");
        assert!(ask(&lab, request), "the downloaded file moves");
        assert!(moved(&path));
        assert_eq!(in_the_trash(&path), vec!["s.zip".to_owned()]);
        assert!(!std::path::Path::new(&path).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_download_moved_to_another_folder_can_still_be_trashed() {
        let lab = Lab::new(LabOptions::default());
        let dir = scratch("trash-mover");
        let path = dir.join("m.zip").to_string_lossy().into_owned();
        finish_in_engine(&lab, "trash-m", &path);
        let landed = dir.join("moved-m.zip").to_string_lossy().into_owned();
        std::fs::copy(&path, &landed).expect("copied like a move across volumes");
        std::fs::remove_file(&path).expect("the original goes");
        assert!(
            lab.app
                .point_download_row_at(&ardia_state::DownloadId::new("trash-m"), &landed)
        );
        let request = chosen_from_the_menu(&lab, "trash-m");
        assert!(
            ask(&lab, request),
            "the moved download's own file is trashed at its new place"
        );
        assert!(moved(&landed));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_download_saved_before_the_file_was_recorded_is_moved_by_path() {
        let lab = Lab::new(LabOptions::default());
        let dir = scratch("trash-unrecorded");
        let path = dir.join("u.zip").to_string_lossy().into_owned();
        std::fs::write(&path, b"abc").expect("file");
        let mut restored = finished(&path);
        restored.id = "trash-u".into();
        upsert(&lab, &restored);
        let request = chosen_from_the_menu(&lab, "trash-u");
        assert!(
            ask(&lab, request),
            "a regular file at an unrecorded download's path moves, as in the old app"
        );
        assert!(moved(&path));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn an_unrecorded_download_whose_path_is_a_link_is_left_alone() {
        let lab = Lab::new(LabOptions::default());
        let dir = scratch("trash-link");
        let target = dir.join("elsewhere.txt");
        std::fs::write(&target, b"not the download").expect("target");
        let path = dir.join("l.zip").to_string_lossy().into_owned();
        std::os::unix::fs::symlink(&target, &path).expect("link");
        let mut restored = finished(&path);
        restored.id = "trash-l".into();
        upsert(&lab, &restored);
        let request = TrashRequest {
            download: lab
                .app
                .store()
                .snapshot()
                .downloads
                .get("trash-l")
                .cloned()
                .expect("row"),
        };
        assert!(!ask(&lab, request), "a link at the path isn't trashed");
        assert!(!moved(&path));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_recorded_file_survives_a_restart_and_still_guards_the_move() {
        let lab = Lab::new(LabOptions::default());
        let dir = scratch("trash-restart");
        let path = dir.join("k.zip").to_string_lossy().into_owned();
        finish_in_engine(&lab, "trash-k", &path);
        let row = lab
            .app
            .store()
            .snapshot()
            .downloads
            .get("trash-k")
            .cloned()
            .expect("row");
        assert!(
            row.file.is_some(),
            "the finished download recorded its file"
        );
        let saved = serde_json::to_value(&row).expect("saved");
        let restored: Download = serde_json::from_value(saved).expect("restored");
        assert_eq!(
            restored.file, row.file,
            "the record survives a save and load"
        );
        drop(lab);
        let fresh = Lab::new(LabOptions::default());
        upsert(&fresh, &restored);
        std::fs::remove_file(&path).expect("gone");
        std::fs::write(&path, b"someone else's file").expect("replaced");
        let request = chosen_from_the_menu(&fresh, "trash-k");
        assert!(
            !ask(&fresh, request),
            "after a restart, a file that replaced the download is still left alone"
        );
        assert!(!moved(&path));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

mod icons {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use super::{Lab, LabOptions};
    use crate::library_actions::{FILE_ICON_RETRY, MAX_FILE_ICONS, MAX_WAITING_FILE_ICONS};

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

    static DRAWN_ON: std::sync::Mutex<Option<std::thread::ThreadId>> = std::sync::Mutex::new(None);

    fn draw_and_note_the_thread(_: &str, _: f64) -> Option<Vec<u8>> {
        *DRAWN_ON.lock().expect("drawn on") = Some(std::thread::current().id());
        Some(PNG.to_vec())
    }

    #[test]
    fn a_download_icon_is_drawn_off_the_calling_thread_and_cached_when_ready() {
        let lab = Lab::new(LabOptions::default());
        let path = "/off-main/report.pdf";
        let ask = |lab: &Lab| {
            lab.app
                .file_icon_drawn_by(path, 16.0, draw_and_note_the_thread)
        };
        assert!(
            ask(&lab).is_none(),
            "the first ask returns at once and draws the icon elsewhere"
        );
        lab.settle_until("the icon is drawn", |lab| ask(lab).is_some());
        let drawn_on = DRAWN_ON
            .lock()
            .expect("drawn on")
            .expect("the icon was drawn");
        assert_ne!(
            drawn_on,
            std::thread::current().id(),
            "the icon is drawn off the calling thread"
        );
    }

    fn hold(open: &AtomicBool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !open.load(Ordering::Acquire) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    static QUEUE_OPEN: AtomicBool = AtomicBool::new(false);
    static QUEUE_NOW: AtomicUsize = AtomicUsize::new(0);
    static QUEUE_MOST: AtomicUsize = AtomicUsize::new(0);
    static QUEUE_DRAWN: AtomicUsize = AtomicUsize::new(0);

    fn draw_in_line(_: &str, _: f64) -> Option<Vec<u8>> {
        let now = QUEUE_NOW.fetch_add(1, Ordering::AcqRel) + 1;
        QUEUE_MOST.fetch_max(now, Ordering::AcqRel);
        hold(&QUEUE_OPEN);
        QUEUE_NOW.fetch_sub(1, Ordering::AcqRel);
        QUEUE_DRAWN.fetch_add(1, Ordering::AcqRel);
        Some(PNG.to_vec())
    }

    #[test]
    fn file_icons_draw_one_at_a_time_from_a_bounded_queue() {
        let lab = Lab::new(LabOptions::default());
        let asked = MAX_WAITING_FILE_ICONS + 24;
        assert!(
            lab.app
                .file_icon_drawn_by("/queue/0.pdf", 16.0, draw_in_line)
                .is_none()
        );
        let started = Instant::now() + Duration::from_secs(5);
        while QUEUE_NOW.load(Ordering::Acquire) == 0 && Instant::now() < started {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            QUEUE_NOW.load(Ordering::Acquire),
            1,
            "the first ask is drawing before the rest queue up"
        );
        for n in 1..asked {
            let path = format!("/queue/{n}.pdf");
            assert!(
                lab.app
                    .file_icon_drawn_by(&path, 16.0, draw_in_line)
                    .is_none()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
        QUEUE_OPEN.store(true, Ordering::Release);
        lab.settle_until("the queue drains", |_| {
            QUEUE_NOW.load(Ordering::Acquire) == 0 && QUEUE_DRAWN.load(Ordering::Acquire) > 0
        });
        std::thread::sleep(Duration::from_millis(50));
        lab.settle();
        assert_eq!(
            QUEUE_MOST.load(Ordering::Acquire),
            1,
            "one icon draws at a time"
        );
        let drawn = QUEUE_DRAWN.load(Ordering::Acquire);
        assert!(
            drawn <= MAX_WAITING_FILE_ICONS + 1,
            "only the newest asks wait to be drawn: {drawn} of {asked}"
        );
        let last = format!("/queue/{}.pdf", asked - 1);
        assert_eq!(lab.app.file_icon_kept(&last, 16.0), Some(true));
        let first = "/queue/5.pdf";
        assert_eq!(
            lab.app.file_icon_kept(first, 16.0),
            None,
            "a dropped ask isn't left waiting"
        );
    }

    static FAILS_LEFT: AtomicUsize = AtomicUsize::new(1);
    static FAIL_TRIES: AtomicUsize = AtomicUsize::new(0);

    fn draw_after_one_failure(_: &str, _: f64) -> Option<Vec<u8>> {
        FAIL_TRIES.fetch_add(1, Ordering::AcqRel);
        if FAILS_LEFT.swap(0, Ordering::AcqRel) > 0 {
            return None;
        }
        Some(PNG.to_vec())
    }

    #[test]
    fn a_file_icon_that_failed_to_draw_is_tried_again_later() {
        let lab = Lab::new(LabOptions::default());
        let time = lab.hold_time();
        let path = "/retry/a.pdf";
        let ask = |lab: &Lab| {
            lab.app
                .file_icon_drawn_by(path, 16.0, draw_after_one_failure)
        };
        assert!(ask(&lab).is_none());
        lab.settle_until("the first try's failure is recorded", |lab| {
            lab.app.file_icon_failed(path, 16.0)
        });
        assert!(ask(&lab).is_none());
        time.advance(&lab, FILE_ICON_RETRY - Duration::from_millis(1));
        assert!(ask(&lab).is_none());
        assert_eq!(
            lab.app.file_icons_waiting(),
            0,
            "a failure isn't retried before its retry passes"
        );
        assert_eq!(FAIL_TRIES.load(Ordering::Acquire), 1);
        time.advance(&lab, Duration::from_millis(1));
        assert!(ask(&lab).is_none());
        lab.settle_until("the icon is drawn on a later try", |lab| {
            lab.app.file_icon_kept(path, 16.0) == Some(true)
        });
        assert_eq!(FAIL_TRIES.load(Ordering::Acquire), 2);
        assert!(ask(&lab).is_some());
    }

    static APP_ICON_DRAWN_ON: std::sync::Mutex<Option<std::thread::ThreadId>> =
        std::sync::Mutex::new(None);
    static APP_ICON_OPEN: AtomicBool = AtomicBool::new(false);
    static APP_ICON_DRAWS: AtomicUsize = AtomicUsize::new(0);

    fn draw_running_app_icon_when_let_go(_: i32, _: f64) -> Option<Vec<u8>> {
        *APP_ICON_DRAWN_ON.lock().expect("drawn on") = Some(std::thread::current().id());
        APP_ICON_DRAWS.fetch_add(1, Ordering::AcqRel);
        hold(&APP_ICON_OPEN);
        Some(PNG.to_vec())
    }

    #[test]
    fn a_running_app_icon_is_drawn_once_off_the_calling_thread_and_announced() {
        let lab = Lab::new(LabOptions::default());
        let (announce, announced) = std::sync::mpsc::channel();
        let _listening =
            lab.app
                .signal
                .subscribe(ardia_ui::host_data::HostTopics::FILE_ICONS, move |_| {
                    let _ = announce.send(());
                });
        let ask = |lab: &Lab| {
            lab.app
                .running_app_icon_drawn_by(4242, 32.0, draw_running_app_icon_when_let_go)
        };
        assert!(
            ask(&lab).is_none(),
            "a cold share card returns at once and draws the icon elsewhere"
        );
        lab.settle_until("the icon starts drawing", |_| {
            APP_ICON_DRAWS.load(Ordering::Acquire) == 1
        });
        for _ in 0..8 {
            assert!(ask(&lab).is_none(), "the card keeps its fallback meanwhile");
        }
        assert_eq!(lab.app.file_icons_waiting(), 0, "repeat asks don't queue");
        APP_ICON_OPEN.store(true, Ordering::Release);
        lab.settle_until("the icon is cached", |lab| {
            lab.app.running_app_icon_kept(4242, 32.0) == Some(true)
        });
        assert!(ask(&lab).is_some());
        assert!(
            announced.try_recv().is_ok(),
            "the window hears the icon landed"
        );
        assert_eq!(APP_ICON_DRAWS.load(Ordering::Acquire), 1, "drawn once");
        let drawn_on = APP_ICON_DRAWN_ON
            .lock()
            .expect("drawn on")
            .expect("the icon was drawn");
        assert_ne!(drawn_on, std::thread::current().id());
    }

    static APP_ICON_FAILS_LEFT: AtomicUsize = AtomicUsize::new(1);
    static APP_ICON_TRIES: AtomicUsize = AtomicUsize::new(0);

    fn draw_running_app_icon_after_one_failure(_: i32, _: f64) -> Option<Vec<u8>> {
        APP_ICON_TRIES.fetch_add(1, Ordering::AcqRel);
        if APP_ICON_FAILS_LEFT.swap(0, Ordering::AcqRel) > 0 {
            return None;
        }
        Some(PNG.to_vec())
    }

    #[test]
    fn a_running_app_icon_that_failed_falls_back_then_is_tried_again_later() {
        let lab = Lab::new(LabOptions::default());
        let time = lab.hold_time();
        let ask = |lab: &Lab| {
            lab.app
                .running_app_icon_drawn_by(5151, 16.0, draw_running_app_icon_after_one_failure)
        };
        assert!(ask(&lab).is_none());
        lab.settle_until("the failure is recorded", |lab| {
            lab.app.running_app_icon_failed(5151, 16.0)
        });
        assert!(ask(&lab).is_none(), "a failed icon shows the fallback");
        assert_eq!(lab.app.file_icons_waiting(), 0);
        assert_eq!(APP_ICON_TRIES.load(Ordering::Acquire), 1);
        time.advance(&lab, FILE_ICON_RETRY);
        assert!(ask(&lab).is_none());
        lab.settle_until("the icon is drawn on a later try", |lab| {
            lab.app.running_app_icon_kept(5151, 16.0) == Some(true)
        });
        assert_eq!(APP_ICON_TRIES.load(Ordering::Acquire), 2);
        assert!(ask(&lab).is_some());
    }

    static BROWSER_APP_FOUND_ON: std::sync::Mutex<Option<std::thread::ThreadId>> =
        std::sync::Mutex::new(None);
    static BROWSER_ICON_DRAWN_ON: std::sync::Mutex<Option<std::thread::ThreadId>> =
        std::sync::Mutex::new(None);
    static BROWSER_APP_OPEN: AtomicBool = AtomicBool::new(false);
    static BROWSER_APP_FINDS: AtomicUsize = AtomicUsize::new(0);
    static BROWSER_ICON_DRAWS: AtomicUsize = AtomicUsize::new(0);

    fn find_browser_app_when_let_go(browser: &str) -> Option<String> {
        *BROWSER_APP_FOUND_ON.lock().expect("found on") = Some(std::thread::current().id());
        BROWSER_APP_FINDS.fetch_add(1, Ordering::AcqRel);
        hold(&BROWSER_APP_OPEN);
        Some(format!("/Applications/{browser}.app"))
    }

    fn draw_browser_app_icon(path: &str, _: f64) -> Option<Vec<u8>> {
        assert_eq!(path, "/Applications/off-main-browser.app");
        *BROWSER_ICON_DRAWN_ON.lock().expect("drawn on") = Some(std::thread::current().id());
        BROWSER_ICON_DRAWS.fetch_add(1, Ordering::AcqRel);
        Some(PNG.to_vec())
    }

    #[test]
    fn a_browser_icon_finds_its_app_and_draws_off_the_calling_thread_once_and_announces() {
        let lab = Lab::new(LabOptions::default());
        let (announce, announced) = std::sync::mpsc::channel();
        let _listening =
            lab.app
                .signal
                .subscribe(ardia_ui::host_data::HostTopics::FILE_ICONS, move |_| {
                    let _ = announce.send(());
                });
        let ask = |lab: &Lab| {
            lab.app.browser_icon_drawn_by(
                "off-main-browser",
                32.0,
                find_browser_app_when_let_go,
                draw_browser_app_icon,
            )
        };
        assert!(
            ask(&lab).is_none(),
            "a cold import row returns at once and finds the app elsewhere"
        );
        lab.settle_until("the app lookup starts", |_| {
            BROWSER_APP_FINDS.load(Ordering::Acquire) == 1
        });
        for _ in 0..8 {
            assert!(
                ask(&lab).is_none(),
                "the row keeps its bundled icon meanwhile"
            );
        }
        assert_eq!(lab.app.file_icons_waiting(), 0, "repeat asks don't queue");
        BROWSER_APP_OPEN.store(true, Ordering::Release);
        lab.settle_until("the icon is cached", |lab| {
            lab.app.browser_icon_kept("off-main-browser", 32.0) == Some(true)
        });
        assert!(ask(&lab).is_some());
        assert!(
            announced.try_recv().is_ok(),
            "the import window hears the icon landed"
        );
        assert_eq!(
            BROWSER_APP_FINDS.load(Ordering::Acquire),
            1,
            "looked up once"
        );
        assert_eq!(BROWSER_ICON_DRAWS.load(Ordering::Acquire), 1, "drawn once");
        let caller = std::thread::current().id();
        let found_on = BROWSER_APP_FOUND_ON
            .lock()
            .expect("found on")
            .expect("the app was looked up");
        let drawn_on = BROWSER_ICON_DRAWN_ON
            .lock()
            .expect("drawn on")
            .expect("the icon was drawn");
        assert_ne!(
            found_on, caller,
            "the app path is never looked up on the render thread"
        );
        assert_ne!(drawn_on, caller);
    }

    static BROWSER_APP_TRIES: AtomicUsize = AtomicUsize::new(0);
    static BROWSER_ICON_TRIES: AtomicUsize = AtomicUsize::new(0);

    fn find_browser_app_after_one_miss(browser: &str) -> Option<String> {
        if BROWSER_APP_TRIES.fetch_add(1, Ordering::AcqRel) == 0 {
            return None;
        }
        Some(format!("/Applications/{browser}.app"))
    }

    fn draw_browser_app_icon_after_one_failure(_: &str, _: f64) -> Option<Vec<u8>> {
        if BROWSER_ICON_TRIES.fetch_add(1, Ordering::AcqRel) == 0 {
            return None;
        }
        Some(PNG.to_vec())
    }

    #[test]
    fn a_missing_browser_app_or_failed_draw_falls_back_then_is_tried_again_later() {
        let lab = Lab::new(LabOptions::default());
        let time = lab.hold_time();
        let ask = |lab: &Lab| {
            lab.app.browser_icon_drawn_by(
                "retried-browser",
                16.0,
                find_browser_app_after_one_miss,
                draw_browser_app_icon_after_one_failure,
            )
        };
        assert!(ask(&lab).is_none());
        lab.settle_until("the missing app is recorded", |lab| {
            lab.app.browser_icon_failed("retried-browser", 16.0)
        });
        assert!(ask(&lab).is_none(), "a missing app shows the bundled icon");
        assert_eq!(lab.app.file_icons_waiting(), 0);
        assert_eq!(BROWSER_APP_TRIES.load(Ordering::Acquire), 1);
        assert_eq!(BROWSER_ICON_TRIES.load(Ordering::Acquire), 0);
        time.advance(&lab, FILE_ICON_RETRY);
        assert!(ask(&lab).is_none());
        lab.settle_until("the failed draw is recorded", |lab| {
            BROWSER_ICON_TRIES.load(Ordering::Acquire) == 1
                && lab.app.browser_icon_failed("retried-browser", 16.0)
        });
        assert!(ask(&lab).is_none(), "a failed draw shows the bundled icon");
        assert_eq!(BROWSER_APP_TRIES.load(Ordering::Acquire), 2);
        time.advance(&lab, FILE_ICON_RETRY);
        assert!(ask(&lab).is_none());
        lab.settle_until("the icon is drawn on a later try", |lab| {
            lab.app.browser_icon_kept("retried-browser", 16.0) == Some(true)
        });
        assert_eq!(BROWSER_APP_TRIES.load(Ordering::Acquire), 3);
        assert_eq!(BROWSER_ICON_TRIES.load(Ordering::Acquire), 2);
        assert!(ask(&lab).is_some());
    }

    static LATE_OPEN: AtomicBool = AtomicBool::new(false);
    static LATE_STARTED: AtomicBool = AtomicBool::new(false);

    fn draw_late(path: &str, _: f64) -> Option<Vec<u8>> {
        if path.starts_with("/late/slow") {
            LATE_STARTED.store(true, Ordering::Release);
            hold(&LATE_OPEN);
        }
        Some(PNG.to_vec())
    }

    #[test]
    fn a_late_file_icon_does_not_return_after_the_cache_was_cleared() {
        let lab = Lab::new(LabOptions::default());
        let mut filled = 0;
        while filled < MAX_FILE_ICONS - 1 {
            let batch = (filled..(filled + MAX_WAITING_FILE_ICONS).min(MAX_FILE_ICONS - 1))
                .map(|n| format!("/late/fill-{n}.pdf"))
                .collect::<Vec<_>>();
            for path in &batch {
                lab.app.file_icon_drawn_by(path, 16.0, draw_late);
            }
            lab.settle_until("a batch is drawn", |lab| {
                batch
                    .iter()
                    .all(|path| lab.app.file_icon_kept(path, 16.0) == Some(true))
            });
            filled += batch.len();
        }
        let slow = "/late/slow.pdf";
        lab.app.file_icon_drawn_by(slow, 16.0, draw_late);
        lab.settle_until("the slow icon is drawing", |_| {
            LATE_STARTED.load(Ordering::Acquire)
        });
        lab.app
            .file_icon_drawn_by("/late/overflow.pdf", 16.0, draw_late);
        assert_eq!(
            lab.app.file_icon_kept(slow, 16.0),
            None,
            "the full cache was cleared"
        );
        LATE_OPEN.store(true, Ordering::Release);
        lab.settle_until("the overflow icon is drawn", |lab| {
            lab.app.file_icon_kept("/late/overflow.pdf", 16.0) == Some(true)
        });
        assert_eq!(
            lab.app.file_icon_kept(slow, 16.0),
            None,
            "the icon that finished after the clear isn't put back"
        );
    }

    mod prompt_icons {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        use ardia_state::TabId;
        use ardia_ui::site::model::ExternalAppAsk;

        use super::{Lab, LabOptions, PNG, hold};
        use crate::library_actions::{DrawFileIcon, FILE_ICON_RETRY};
        use crate::site::EXTERNAL_APP_ICON_POINTS;

        fn ask_to_open(lab: &Lab, tab: &TabId, id: &str, app_path: &str) {
            let request = serde_json::json!({
                "id": id,
                "app": "Zoom",
                "appPath": app_path,
                "title": "Open Zoom?",
            });
            assert!(lab.app.bridge.lock().prompts.external_app(tab, &request));
        }

        fn external_app_prompt(
            lab: &Lab,
            tab: &TabId,
            draw: DrawFileIcon,
        ) -> Option<ExternalAppAsk> {
            lab.app
                .site_page_drawn_by(tab, draw)
                .and_then(|page| page.external_app)
        }

        fn shows_the_app_glyph(ask: Option<ExternalAppAsk>) -> bool {
            ask.is_some_and(|ask| ask.icon.is_none())
        }

        static DRAWN_ON: std::sync::Mutex<Option<std::thread::ThreadId>> =
            std::sync::Mutex::new(None);
        static DRAWN_PATHS: std::sync::Mutex<Vec<(String, f64)>> =
            std::sync::Mutex::new(Vec::new());
        static OPEN: AtomicBool = AtomicBool::new(false);
        static DRAWS: AtomicUsize = AtomicUsize::new(0);

        fn draw_when_let_go(path: &str, points: f64) -> Option<Vec<u8>> {
            *DRAWN_ON.lock().expect("drawn on") = Some(std::thread::current().id());
            DRAWN_PATHS
                .lock()
                .expect("drawn paths")
                .push((path.to_owned(), points));
            DRAWS.fetch_add(1, Ordering::AcqRel);
            hold(&OPEN);
            Some(PNG.to_vec())
        }

        #[test]
        fn an_external_app_prompt_shows_at_once_and_draws_its_icon_once_off_the_calling_thread() {
            let lab = Lab::new(LabOptions::default());
            let (announce, announced) = std::sync::mpsc::channel();
            let _listening =
                lab.app
                    .signal
                    .subscribe(ardia_ui::host_data::HostTopics::FILE_ICONS, move |_| {
                        let _ = announce.send(());
                    });
            let app = "/Applications/Zoom.app";
            let first = lab.open(&lab.origin("prompt-icon-first"));
            let second = lab.open(&lab.origin("prompt-icon-second"));
            ask_to_open(&lab, &first, "wk-external-1", app);
            assert!(
                shows_the_app_glyph(external_app_prompt(&lab, &first, draw_when_let_go)),
                "the prompt shows at once with the app glyph"
            );
            lab.settle_until("the app icon starts drawing", |_| {
                DRAWS.load(Ordering::Acquire) == 1
            });
            ask_to_open(&lab, &second, "wk-external-2", app);
            for _ in 0..8 {
                assert!(shows_the_app_glyph(external_app_prompt(
                    &lab,
                    &first,
                    draw_when_let_go
                )));
                assert!(shows_the_app_glyph(external_app_prompt(
                    &lab,
                    &second,
                    draw_when_let_go
                )));
            }
            assert_eq!(
                lab.app.file_icons_waiting(),
                0,
                "repeat and concurrent asks for one app don't queue"
            );
            OPEN.store(true, Ordering::Release);
            lab.settle_until("the app icon is cached", |lab| {
                lab.app.file_icon_kept(app, EXTERNAL_APP_ICON_POINTS) == Some(true)
            });
            let shown = external_app_prompt(&lab, &first, draw_when_let_go)
                .and_then(|ask| ask.icon)
                .expect("the prompt shows the drawn icon");
            let again = external_app_prompt(&lab, &second, draw_when_let_go)
                .and_then(|ask| ask.icon)
                .expect("the other prompt shares it");
            assert!(Arc::ptr_eq(&shown, &again), "one cached image for both");
            assert!(
                announced.try_recv().is_ok(),
                "the window hears the icon landed"
            );
            assert_eq!(DRAWS.load(Ordering::Acquire), 1, "drawn once");
            assert_eq!(
                *DRAWN_PATHS.lock().expect("drawn paths"),
                vec![(app.to_owned(), f64::from(EXTERNAL_APP_ICON_POINTS))]
            );
            let drawn_on = DRAWN_ON
                .lock()
                .expect("drawn on")
                .expect("the icon was drawn");
            assert_ne!(drawn_on, std::thread::current().id());
        }

        static GONE_OPEN: AtomicBool = AtomicBool::new(false);
        static GONE_STARTED: AtomicBool = AtomicBool::new(false);
        static GONE_DRAWS: AtomicUsize = AtomicUsize::new(0);

        fn draw_after_the_prompt_is_gone(_: &str, _: f64) -> Option<Vec<u8>> {
            GONE_DRAWS.fetch_add(1, Ordering::AcqRel);
            GONE_STARTED.store(true, Ordering::Release);
            hold(&GONE_OPEN);
            Some(PNG.to_vec())
        }

        #[test]
        fn an_icon_that_lands_after_its_prompt_closed_only_fills_the_cache() {
            let lab = Lab::new(LabOptions::default());
            let app = "/Applications/Gone.app";
            let answered = lab.open(&lab.origin("prompt-icon-answered"));
            let closed = lab.open(&lab.origin("prompt-icon-closed"));
            ask_to_open(&lab, &answered, "wk-external-answered", app);
            ask_to_open(&lab, &closed, "wk-external-closed", app);
            assert!(shows_the_app_glyph(external_app_prompt(
                &lab,
                &answered,
                draw_after_the_prompt_is_gone
            )));
            lab.settle_until("the app icon starts drawing", |_| {
                GONE_STARTED.load(Ordering::Acquire)
            });
            assert_eq!(
                lab.app
                    .bridge
                    .lock()
                    .prompts
                    .settle_request("wk-external-answered"),
                Some(answered.clone())
            );
            lab.close(&closed);
            lab.settle();
            GONE_OPEN.store(true, Ordering::Release);
            lab.settle_until("the late icon lands", |lab| {
                lab.app.file_icon_kept(app, EXTERNAL_APP_ICON_POINTS) == Some(true)
            });
            assert!(
                external_app_prompt(&lab, &answered, draw_after_the_prompt_is_gone).is_none(),
                "an answered prompt stays gone"
            );
            assert!(
                external_app_prompt(&lab, &closed, draw_after_the_prompt_is_gone).is_none(),
                "a closed tab's prompt stays gone"
            );
            let next = lab.open(&lab.origin("prompt-icon-next"));
            ask_to_open(&lab, &next, "wk-external-next", app);
            assert!(
                external_app_prompt(&lab, &next, draw_after_the_prompt_is_gone)
                    .and_then(|ask| ask.icon)
                    .is_some(),
                "the next prompt for that app shows the cached icon at once"
            );
            assert_eq!(GONE_DRAWS.load(Ordering::Acquire), 1);
        }

        static FAILS_LEFT: AtomicUsize = AtomicUsize::new(1);
        static TRIES: AtomicUsize = AtomicUsize::new(0);

        fn draw_after_one_failure(_: &str, _: f64) -> Option<Vec<u8>> {
            TRIES.fetch_add(1, Ordering::AcqRel);
            if FAILS_LEFT.swap(0, Ordering::AcqRel) > 0 {
                return None;
            }
            Some(PNG.to_vec())
        }

        #[test]
        fn a_prompt_icon_that_failed_keeps_the_app_glyph_then_is_tried_again_later() {
            let lab = Lab::new(LabOptions::default());
            let time = lab.hold_time();
            let app = "/Applications/Flaky.app";
            let tab = lab.open(&lab.origin("prompt-icon-flaky"));
            ask_to_open(&lab, &tab, "wk-external-flaky", app);
            assert!(shows_the_app_glyph(external_app_prompt(
                &lab,
                &tab,
                draw_after_one_failure
            )));
            lab.settle_until("the failure is recorded", |lab| {
                lab.app.file_icon_failed(app, EXTERNAL_APP_ICON_POINTS)
            });
            assert!(
                shows_the_app_glyph(external_app_prompt(&lab, &tab, draw_after_one_failure)),
                "a failed icon keeps the app glyph"
            );
            assert_eq!(lab.app.file_icons_waiting(), 0);
            assert_eq!(TRIES.load(Ordering::Acquire), 1);
            time.advance(&lab, FILE_ICON_RETRY);
            assert!(shows_the_app_glyph(external_app_prompt(
                &lab,
                &tab,
                draw_after_one_failure
            )));
            lab.settle_until("the icon is drawn on a later try", |lab| {
                lab.app.file_icon_kept(app, EXTERNAL_APP_ICON_POINTS) == Some(true)
            });
            assert_eq!(TRIES.load(Ordering::Acquire), 2);
            assert!(
                external_app_prompt(&lab, &tab, draw_after_one_failure)
                    .and_then(|ask| ask.icon)
                    .is_some()
            );
        }
    }
}
