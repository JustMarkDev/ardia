use super::platform::STAGING_PREFIX;
use super::*;
use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(30);

struct Fixture {
    _dir: tempfile::TempDir,
    home: PathBuf,
    source: PathBuf,
    store: PathBuf,
    next_id: std::cell::Cell<u32>,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir_all(home.join("Downloads")).unwrap();
        let (source, store) = (home.join("src"), home.join("prefs.json"));
        let next_id = std::cell::Cell::new(0);
        Self {
            _dir: dir,
            home,
            source,
            store,
            next_id,
        }
    }

    fn start() -> (Self, DownloadMover) {
        let f = Self::new();
        let m = f.mover();
        (f, m)
    }

    fn start_arc() -> (Self, Arc<DownloadMover>) {
        let (f, m) = Self::start();
        (f, Arc::new(m))
    }

    fn mover(&self) -> DownloadMover {
        DownloadMover::new(self.home.clone(), Some(self.store.clone()))
    }

    fn at(&self, rel: &str) -> String {
        self.home.join(rel).to_string_lossy().into_owned()
    }

    fn make(&self, rel: &str, body: &str) -> String {
        let path = self.home.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, body).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn event(&self, path: &str, body: &str) -> DownloadItem {
        self.next_id.set(self.next_id.get() + 1);
        DownloadItem {
            id: self.last_id(),
            path: path.to_owned(),
            state: "finished".into(),
            filename: last_component(path),
            sha256: Some(hex_sha(body.as_bytes())),
            received: body.len() as f64,
            ..DownloadItem::default()
        }
    }

    fn last_id(&self) -> String {
        format!("d{}", self.next_id.get())
    }

    fn finished(&self, m: &DownloadMover, name: &str, body: &str) -> String {
        self.finished_with(m, name, body, |_| {})
    }

    fn finished_with(
        &self,
        m: &DownloadMover,
        name: &str,
        body: &str,
        extra: impl FnOnce(&mut DownloadItem),
    ) -> String {
        let path = self.make(&format!("src/{name}"), body);
        let mut ev = self.event(&path, body);
        extra(&mut ev);
        m.note_download_event(ev);
        path
    }

    fn note(&self, m: &DownloadMover, id: &str, path: &str, state: &str) -> DownloadItem {
        m.note_download_event(DownloadItem {
            id: id.into(),
            path: path.into(),
            state: state.into(),
            ..DownloadItem::default()
        })
    }

    fn replay(&self, m: &DownloadMover, id: &str, path: &str) -> String {
        self.note(m, id, path, "").path
    }

    fn write_journal(
        &self,
        (id, src, name, body): (&str, &str, &str, &str),
        st: &Path,
        extra: &[(&str, &str)],
    ) {
        let mut e = json!({
            "source": self.at(src),
            "staging": st.to_string_lossy(),
            "name": name,
            "sha256": hex_sha(body.as_bytes()),
            "size": body.len(),
        });
        for &(k, v) in extra {
            e[k] = json!(v);
        }
        let payload = json!({ "moved": [], "journal": { id: e } }).to_string();
        fs::write(&self.store, payload).unwrap();
    }

    fn crash(&self, m: &Arc<DownloadMover>, f: &str, b: &str, at: &'static str) -> String {
        let path = self.finished(m, f, b);
        let (go, _) = pause_at(m, &path, "~/Downloads/Crash", at);
        std::mem::forget(go);
        path
    }

    fn open_recover(&self) -> (DownloadMover, Vec<(String, String)>) {
        let (m, j) = DownloadMover::open(self.home.clone(), Some(self.store.clone()));
        let moved = m.recover(j);
        (m, moved)
    }

    fn staging_dirs(&self) -> usize {
        let Ok(rd) = fs::read_dir(&self.source) else {
            return 0;
        };
        rd.flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(STAGING_PREFIX))
            .count()
    }

    fn journal_empty(&self) -> bool {
        read_store(&self.store).1.is_empty()
    }
}

fn hex_sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn exists(path: &str) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn text(path: &str) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn mv(m: &DownloadMover, path: &str, dir: &str) -> &'static str {
    m.move_download(path, dir).reason()
}

fn staged_of(r: &MoveResult) -> String {
    let MoveResult::Failed {
        staged_path: Some(p),
        ..
    } = r
    else {
        return String::new();
    };
    p.clone()
}

fn step_move(
    m: &DownloadMover,
    path: &str,
    dir: &str,
    at: &'static str,
    run: impl Fn(&str) + Send + Sync + 'static,
) -> MoveResult {
    m.set_step_hook(Some(Arc::new(move |step, st| {
        if step == at {
            run(st);
        }
    })));
    let res = m.move_download(path, dir);
    m.set_step_hook(None);
    res
}

fn make_staging(parent: &Path, suffix: &str, name: &str, body: &str) -> PathBuf {
    let dir = parent.join(format!("{STAGING_PREFIX}{suffix}"));
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(dir.join(name), body).unwrap();
    dir
}

fn tamper_and_block(st: &str, src: &Path, name: &str, extra: &[u8], blocker: &str) {
    let p = format!("{st}/{name}");
    let mut bytes = fs::read(&p).unwrap();
    bytes.extend_from_slice(extra);
    fs::write(&p, bytes).unwrap();
    fs::write(src.join(name), blocker).unwrap();
}

fn link_dir(from: &Path, to: &Path) {
    fs::create_dir_all(from).unwrap();
    symlink(from, to).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
fn moving_a_download_preserves_its_quarantine_attribute() {
    fn quarantine(path: &str, set: bool) -> bool {
        let c = std::ffi::CString::new(path).unwrap();
        let (k, v) = (c"com.apple.quarantine".as_ptr(), b"0083;00000000;Ardia;");
        unsafe {
            if set {
                libc::setxattr(c.as_ptr(), k, v.as_ptr().cast(), v.len(), 0, 0) == 0
            } else {
                libc::getxattr(c.as_ptr(), k, std::ptr::null_mut(), 0, 0, 0) > 0
            }
        }
    }

    let (f, m) = Fixture::start();
    let path = f.finished(&m, "report.pdf", "first");
    assert!(quarantine(&path, true));
    let moved = f.at("Downloads/Sorted/2026/report.pdf");
    let MoveResult::Moved { path: landed, .. } = m.move_download(&path, "~/Downloads/Sorted/2026")
    else {
        panic!("expected moved download");
    };
    assert_eq!(landed, moved);
    assert!(!exists(&path));
    assert!(quarantine(&landed, false));
}

fn pause_at(
    m: &Arc<DownloadMover>,
    path: &str,
    dir: &'static str,
    at: &'static str,
) -> (mpsc::Sender<()>, std::thread::JoinHandle<MoveResult>) {
    let ((hit, wait_hit), (go, wait_go)) = (mpsc::channel(), mpsc::channel());
    let (hit, wait_go) = (Mutex::new(hit), Mutex::new(wait_go));
    m.set_step_hook(Some(Arc::new(move |step, _| {
        if step == at {
            let _ = hit.lock().send(());
            let _ = wait_go.lock().recv();
        }
    })));
    let (worker, moving) = (Arc::clone(m), path.to_owned());
    let handle = std::thread::spawn(move || worker.move_download(&moving, dir));
    wait_hit.recv_timeout(WAIT).expect("reached step");
    (go, handle)
}

#[test]
fn refuses_unsafe_downloads_disallowed_folders_and_symlinks() {
    let (f, m) = Fixture::start();
    let stranger = f.make("src/stranger.txt", "not ours");
    let partial = f.make("src/partial.bin", "partial");
    f.note(&m, "partial", &partial, "downloading");
    let risky = f.finished_with(&m, "risky.dmg", "x", |e| e.dangerous = true);
    let hidden = f.finished_with(&m, "private.txt", "x", |e| e.off_the_record = true);
    let no_hash = f.finished_with(&m, "no-hash.txt", "webkit", |e| e.sha256 = None);
    for (p, dir, reason) in [
        (&stranger, "~/Downloads", "notADownload"),
        (&partial, "~/Downloads/Sorted", "notFinished"),
        (&risky, "~/Downloads/Sorted", "dangerous"),
        (&hidden, "~/Downloads/Sorted", "private"),
        (&no_hash, "~/Downloads", "noIdentity"),
    ] {
        assert!(mv(&m, p, dir) == reason && exists(p));
    }

    let rules = f.finished(&m, "rules.txt", "rules");
    let bad = "/tmp Downloads ~/ ~ ~/../Downloads ~/Downloads/../Documents \
               ~/Downloads/./x ~/Downloads//x ~/Documents ~root/Downloads";
    for dir in bad.split(' ') {
        assert_eq!(mv(&m, &rules, dir), "folderNotAllowed", "{dir}");
    }
    assert!(exists(&rules));

    let out = f.home.join("outside");
    link_dir(&out, &f.home.join("Downloads/link"));
    let linked = f.finished(&m, "linked.txt", "linked");
    for dir in ["~/Downloads/link/sub", "~/Downloads/link"] {
        assert_eq!(mv(&m, &linked, dir), "symlink");
    }
    assert!(exists(&linked) && !out.join("sub").exists() && !out.join("linked.txt").exists());
    f.make("Downloads/plain", "a file");
    assert_eq!(mv(&m, &linked, "~/Downloads/plain/sub"), "notAFolder");
}

#[test]
fn moves_collisions_approved_folders_relaunch_and_safe_names() {
    let (f, m) = Fixture::start();
    let path = f.finished(&m, "report.pdf", "first");
    let res = m.move_download(&path, "~/Downloads/Sorted/2026");
    let moved = f.at("Downloads/Sorted/2026/report.pdf");
    assert!(res.reason() == "ok" && res.landed() == Some(moved.as_str()));
    assert!(text(&moved) == "first" && !exists(&path));
    let MoveResult::Moved { event: Some(e), .. } = &res else {
        panic!("expected moved event");
    };
    assert!(e.path == moved && e.filename == "report.pdf");

    let second = f.finished(&m, "report.pdf", "second");
    let mid = f.last_id();
    let again = m.move_download(&second, "~/Downloads/Sorted/2026/");
    let col = f.at("Downloads/Sorted/2026/report (1).pdf");
    let ok = again.landed() == Some(col.as_str());
    assert!(ok && text(&moved) == "first" && text(&col) == "second");

    let t1 = f.finished(&m, "site.tar.gz", "one");
    m.move_download(&t1, "~/Downloads/Sorted");
    let t2 = f.finished(&m, "site.tar.gz", "two");
    let landed = m.move_download(&t2, "~/Downloads/Sorted");
    assert_eq!(last_component(landed.landed().unwrap()), "site (1).tar.gz");

    assert_eq!(f.replay(&m, "unknown", "/nowhere"), "/nowhere");
    assert_eq!(f.note(&m, &mid, &second, "finished").path, col);
    assert_eq!(f.note(&f.mover(), &mid, &second, "finished").path, col);
    assert_eq!(again.to_value(), json!({ "ok": true, "path": col }));

    let fin = f.finished(&m, "finance.csv", "numbers");
    assert_eq!(mv(&m, &fin, "~/Docs/Finance"), "folderNotAllowed");
    let approved = ["~/Docs/Finance", "/etc", "~/../escape", "Docs"].map(String::from);
    m.set_approved_folders(&approved);
    assert!(mv(&m, &fin, "~/Docs/Finance") == "folderMissing" && !f.home.join("Docs").exists());
    fs::create_dir_all(f.home.join("Docs")).unwrap();
    assert_eq!(mv(&m, &fin, "~/Docs/Finance/2026"), "ok");
    assert_eq!(text(&f.at("Docs/Finance/2026/finance.csv")), "numbers");
    let other = f.finished(&m, "other.csv", "x");
    for dir in ["~/Docs", "~/etc"] {
        assert_eq!(mv(&m, &other, dir), "folderNotAllowed");
    }
    m.set_approved_folders(&[]);
    assert_eq!(mv(&m, &other, "~/Docs/Finance"), "folderNotAllowed");

    for (raw, expected) in [
        (".hidden", "hidden"),
        ("a/b:c.txt", "a_b_c.txt"),
        ("in\u{202E}gnp.exe", "ingnp.exe"),
        ("tab\there\n.txt", "tabhere.txt"),
        (" .. ", "download"),
    ] {
        assert_eq!(safe_file_name(raw), expected);
    }
    let cut = safe_file_name(&format!("{}.pdf", "é".repeat(400)));
    assert!(cut.len() <= 255 && cut.ends_with(".pdf"));
    assert_eq!(name_with_suffix("site.tar.gz", " (1)"), "site (1).tar.gz");

    let from = f.finished_with(&m, "armed.bin", "armed bytes", |e| e.id = "armed".into());
    let placed = f.at("elsewhere/armed.bin");
    fs::create_dir_all(f.home.join("elsewhere")).unwrap();
    fs::rename(&from, &placed).unwrap();
    m.remember_move("armed", &from, &placed);
    let moved = m.move_download(&placed, "~/Downloads/Sorted");
    assert_eq!(moved.reason(), "ok");
    let replayed = f.note(&m, "armed", &from, "finished");
    assert!(Some(replayed.path.as_str()) == moved.landed() && replayed.filename == "armed.bin");
}

#[test]
fn swaps_missing_files_hard_links_strays_and_renamed_staging() {
    let (f, m) = Fixture::start();
    let bills = "~/Downloads/Bills";

    for (name, orig, swap, dir) in [
        ("swapped.txt", "original", "impostor", "~/Downloads"),
        ("before-claim.txt", "genuine", "swapped before", bills),
    ] {
        let p = f.finished(&m, name, orig);
        fs::remove_file(&p).unwrap();
        f.make(&format!("src/{name}"), swap);
        assert!(mv(&m, &p, dir) == "changed" && text(&p) == swap && f.staging_dirs() == 0);
    }

    let gone = f.finished(&m, "gone.txt", "x");
    fs::remove_file(&gone).unwrap();
    assert_eq!(mv(&m, &gone, "~/Downloads"), "missing");

    let inv = f.make("src/invoice.pdf", "impostor bytes");
    m.note_download_event(f.event(&inv, "downloaded bytes"));
    assert!(mv(&m, &inv, bills) == "changed" && text(&inv) == "impostor bytes");
    assert!(!exists(&f.at("Downloads/Bills/invoice.pdf")) && f.staging_dirs() == 0);

    fn swap(st: &str, name: &str, keep: &str, imp: &str) {
        let p = format!("{st}/{name}");
        fs::rename(&p, format!("{st}/{keep}")).unwrap();
        fs::write(&p, imp).unwrap();
    }

    let after = f.finished(&m, "after-check.txt", "genuine bytes");
    let res = step_move(&m, &after, bills, "verified", |st| {
        swap(st, "after-check.txt", "hidden-away", "swapped after");
    });
    let st = staged_of(&res);
    assert!(res.reason() == "changed" && !exists(&f.at("Downloads/Bills/after-check.txt")));
    assert!(!st.is_empty() && exists(&st));
    assert_eq!(text(&format!("{st}/hidden-away")), "genuine bytes");
    assert_eq!(text(&format!("{st}/not-after-check.txt")), "swapped after");
    fs::remove_dir_all(&st).unwrap();

    let blocked = f.finished(&m, "blocked.txt", "genuine");
    let src = f.source.clone();
    let res = step_move(&m, &blocked, bills, "claimed", move |st| {
        tamper_and_block(st, &src, "blocked.txt", b" and tampered", "new at old name");
    });
    let st = staged_of(&res);
    assert!(res.reason() == "changed" && text(&blocked) == "new at old name");
    assert!(last_component(&st) == "blocked.txt" && text(&st) == "genuine and tampered");
    assert!(!exists(&f.at("Downloads/Bills/blocked.txt")));
    let st_dir = Path::new(&st).parent().unwrap();
    let mode = fs::metadata(st_dir).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
    fs::remove_dir_all(st_dir).unwrap();

    let clean = f.finished(&m, "clean.txt", "clean");
    assert!(mv(&m, &clean, bills) == "ok" && f.staging_dirs() == 0);

    let before = f.finished(&m, "linked-before.txt", "two names");
    let other = f.at("elsewhere-link.txt");
    fs::hard_link(&before, &other).unwrap();
    assert!(mv(&m, &before, "~/Downloads/Linked") == "linked" && text(&before) == "two names");
    assert_eq!(f.staging_dirs(), 0);
    fs::remove_file(&other).unwrap();

    let after = f.finished(&m, "linked-after.txt", "linked later");
    let target = f.at("later-link.txt");
    let res = step_move(&m, &after, "~/Downloads/Linked", "verified", move |st| {
        fs::hard_link(format!("{st}/linked-after.txt"), &target).unwrap();
    });
    assert!(res.reason() == "linked" && text(&after) == "linked later");
    assert!(!exists(&f.at("Downloads/Linked/linked-after.txt")) && f.staging_dirs() == 0);

    let path = f.finished(&m, "stray.txt", "genuine stray");
    let res = step_move(&m, &path, "~/Downloads/Strays", "verified", |st| {
        swap(st, "stray.txt", "kept", "impostor");
        fs::write(format!("{st}/not-stray.txt"), "blocker").unwrap();
    });
    let (stray, st) = (f.at("Downloads/Strays/stray.txt"), staged_of(&res));
    assert!(res.reason() == "changed" && text(&stray) == "impostor");
    assert!(matches!(&res, MoveResult::Failed { stray_path: Some(p), .. } if p == &stray));
    assert_eq!(text(&format!("{st}/kept")), "genuine stray");
    let v = res.to_value();
    let (ok, sp, tp) = (&v["ok"], &v["strayPath"], &v["stagedPath"]);
    assert!(*ok == json!(false) && *sp == json!(stray) && *tp == json!(st));

    let path = f.finished(&m, "renamed.txt", "genuine");
    let renamed = f.source.join("renamed-staging");
    let (src, target) = (f.source.clone(), renamed.clone());
    let res = step_move(&m, &path, bills, "claimed", move |st| {
        tamper_and_block(st, &src, "renamed.txt", b"!", "blocker");
        fs::rename(st, &target).unwrap();
    });
    let expected = renamed.join("renamed.txt").to_string_lossy().into_owned();
    assert!(staged_of(&res) == expected && text(&expected) == "genuine!");
    assert_eq!(f.replay(&m, &f.last_id(), &path), expected);
}

#[test]
fn journal_recovery_rejects_tampered_linked_and_odd_entries() {
    let cf = &[("folder", "~/Downloads/Crash")];
    let f = Fixture::new();
    let st = make_staging(&f.source, "0000000000000001", "a.txt", "tampered");
    f.write_journal(("j1", "src/a.txt", "a.txt", "original"), &st, cf);
    let (m, src) = (f.mover(), f.at("src/a.txt"));
    assert!(!exists(&src) && f.replay(&m, "j1", &src) == src && f.journal_empty());

    let f = Fixture::new();
    let out = f.home.join("outside");
    link_dir(&out, &f.home.join("Downloads/Link"));
    fs::write(out.join("p.txt"), "landed").unwrap();
    fs::create_dir_all(&f.source).unwrap();
    let st2 = f.source.join(format!("{STAGING_PREFIX}0000000000000002"));
    let pdst = f.at("Downloads/Link/p.txt");
    let extra = [("folder", "~/Downloads/Link"), ("placed", &pdst)];
    f.write_journal(("j2", "src/p.txt", "p.txt", "landed"), &st2, &extra);
    let psrc = f.at("src/p.txt");
    assert_eq!(f.replay(&f.mover(), "j2", &psrc), psrc);

    let odd = f.home.join(format!("elsewhere/{STAGING_PREFIX}3"));
    fs::create_dir_all(&odd).unwrap();
    f.write_journal(("j3", "src/q.txt", "other.txt", "x"), &odd, &[]);
    let _m = f.mover();
    let (q, o) = (f.at("src/q.txt"), f.at("src/other.txt"));
    assert!(!exists(&q) && !exists(&o) && f.journal_empty());

    let f = Fixture::new();
    let real = f.home.join("real");
    let st = make_staging(&real, "00000000000000aa", "s.txt", "original");
    symlink(&real, &f.source).unwrap();
    let jst = f.source.join(format!("{STAGING_PREFIX}00000000000000aa"));
    f.write_journal(("j9", "src/s.txt", "s.txt", "original"), &jst, cf);
    let _m = f.mover();
    assert!(!exists(&real.join("s.txt").to_string_lossy()));
    assert!(text(&st.join("s.txt").to_string_lossy()) == "original" && f.journal_empty());
}

#[test]
fn crash_recovery_and_nonblocking_event_noting() {
    let (f, m) = Fixture::start_arc();
    let freed = f.crash(&m, "crash-free.txt", "put back", "claimed");
    let restarted = Arc::new(f.mover());
    assert!(text(&freed) == "put back" && f.staging_dirs() == 0 && f.journal_empty());

    let taken = f.crash(&restarted, "crash-taken.txt", "still mine", "claimed");
    let tid = f.last_id();
    f.make("src/crash-taken.txt", "someone else");
    let again = Arc::new(f.mover());
    let rep = f.replay(&again, &tid, &taken);
    let pfx = f.source.join(STAGING_PREFIX).to_string_lossy().into_owned();
    assert!(rep.starts_with(&pfx) && text(&rep) == "still mine");
    assert_eq!(text(&taken), "someone else");
    fs::remove_dir_all(Path::new(&rep).parent().unwrap()).unwrap();

    let placed = f.crash(&again, "crash-placed.txt", "landed", "placed");
    let landed = f.at("Downloads/Crash/crash-placed.txt");
    assert!(f.replay(&f.mover(), &f.last_id(), &placed) == landed && text(&landed) == "landed");
    assert_eq!(f.staging_dirs(), 0);

    let (f, m) = Fixture::start_arc();
    let earlier = f.make("Downloads/Crash/renamed.txt", "landed twice");
    let moving = f.crash(&m, "renamed.txt", "landed twice", "renamed");
    let (id, landed) = (f.last_id(), f.at("Downloads/Crash/renamed (1).txt"));
    assert!(text(&landed) == "landed twice" && !exists(&moving));
    m.remember_move("older", "/elsewhere/renamed.txt", &earlier);
    let (r, rel) = f.open_recover();
    assert_eq!(rel, vec![(id.clone(), landed.clone())]);
    assert!(f.replay(&r, &id, &moving) == landed && f.staging_dirs() == 0 && f.journal_empty());

    let (f, m) = Fixture::start_arc();
    let freed = f.crash(&m, "back.txt", "put back", "claimed");
    let placed = f.crash(&m, "kept.txt", "landed", "placed");
    let (_, rel) = f.open_recover();
    assert_eq!(rel, vec![(f.last_id(), f.at("Downloads/Crash/kept.txt"))]);
    assert!(text(&freed) == "put back" && !exists(&placed));

    let (f, m) = Fixture::start_arc();
    let body = "\x07".repeat(8 << 20);
    let path = f.finished_with(&m, "large.bin", &body, |e| e.id = "large".into());
    let (go, handle) = pause_at(&m, &path, "~/Downloads/Large", "claimed");
    let t0 = Instant::now();
    f.note(&m, "meanwhile", "/elsewhere", "downloading");
    let waited = t0.elapsed();
    go.send(()).unwrap();
    let res = handle.join().unwrap();
    m.set_step_hook(None);
    let limit = Duration::from_millis(50);
    assert!(waited < limit && res.reason() == "ok", "{waited:?}");
}
