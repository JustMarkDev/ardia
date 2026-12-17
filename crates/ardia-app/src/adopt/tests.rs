use super::backup::{clear_partials_within, reusable, reusable_within};
use super::files::Budget;
use super::manifest::{digest_regular, kept_sources, read_manifest, source_listing};
use super::*;
use crate::sync_engine::store::durable::{Durable, RealFs};
use serde_json::{Value, json};
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

struct Temp(tempfile::TempDir);

impl Temp {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }
}

impl std::ops::Deref for Temp {
    type Target = Path;
    fn deref(&self) -> &Path {
        self.0.path()
    }
}

impl AsRef<Path> for Temp {
    fn as_ref(&self) -> &Path {
        self
    }
}

fn put(path: impl AsRef<Path>, body: impl AsRef<[u8]>) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

fn text(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

fn folder_with(files: &[(&str, &str)]) -> Temp {
    let dir = Temp::new();
    for (name, body) in files {
        put(dir.join(name), body);
    }
    dir
}

fn react_native_folder() -> Temp {
    folder_with(&[
        ("session.json", "{\"version\":11}"),
        ("sync-state.nns", "state"),
        ("plugins.json", "{}"),
        ("Chromium/Local State", "{\"profile\":{}}"),
        ("Chromium/Default/Preferences", "{\"a\":1}"),
        ("Chromium/Default/Secure Preferences", "{\"protection\":{}}"),
        ("Chromium/Default/Cookies", "sqlite"),
        ("Chromium/Profile p-1/Preferences", "{\"b\":2}"),
        ("ardia.lock", ""),
    ])
}

fn adopt_now(dir: &Path) -> Result<Adopted, String> {
    match prepare(dir, true) {
        Prepared::Needed(adoption) => adoption.take(&RealFs, dir).map_err(|p| p.to_string()),
        other => Err(format!("{other:?}")),
    }
}

fn adopted_dir() -> (Temp, Adopted) {
    let dir = react_native_folder();
    let taken = adopt_now(&dir).unwrap();
    (dir, taken)
}

fn need(dir: &Path, cache: Option<&Path>) -> Adoption {
    let res = match cache {
        Some(c) => decide_with(
            dir,
            true,
            Startup {
                cache: Some(c.to_path_buf()),
            },
        ),
        None => decide(dir, true),
    };
    let Prepared::Needed(adoption) = res else {
        panic!("no adoption needed");
    };
    adoption
}

fn take_dir(dir: &Path) -> Result<Adopted, Refusal> {
    need(dir, None).take(&RealFs, dir)
}

fn adopt_at(dir: &Path, at: u128) -> Adopted {
    Adoption::at(at).take(&RealFs, dir).unwrap()
}

fn take_lim(dir: &Path, fs: &dyn Durable, document: u64, total: u64) -> Result<Adopted, Refusal> {
    need(dir, None).take_within(fs, dir, Limits { document, total })
}

fn too_large(path: PathBuf, size: u64, limit: u64, whole_copy: bool) -> Reason {
    Reason::TooLarge {
        path,
        size,
        limit,
        whole_copy,
    }
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn write_json(path: &Path, val: &Value) {
    fs::write(path, serde_json::to_vec(val).unwrap()).unwrap();
}

fn grow_sync_state(dir: &Path) {
    crate::sparse_files::grow(
        &fs::File::create(dir.join("sync-state.nns")).unwrap(),
        1 << 40,
    )
    .unwrap();
}

fn sorted_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn assert_clean(dir: &Path) {
    assert!(!dir.join(ADOPTED_FILE).exists() && !dir.join(BACKUPS_DIR).exists());
}

fn listing(dir: &Path) -> Vec<Listed> {
    source_listing(dir, &kept_sources(dir).unwrap(), LIMITS).unwrap()
}

#[cfg(unix)]
fn with_mode<R>(path: &Path, mode: u32, f: impl FnOnce() -> R) -> R {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    let out = f();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    out
}

#[derive(Default)]
struct FaultFs {
    grow_on_fsync: Option<(PathBuf, AtomicBool)>,
    fail_dir_sync: Option<PathBuf>,
}

impl Durable for FaultFs {
    fn read(&self, path: &Path) -> std::io::Result<Option<Vec<u8>>> {
        RealFs.read(path)
    }
    fn list(&self, dir: &Path) -> std::io::Result<Vec<String>> {
        RealFs.list(dir)
    }
    fn exists(&self, path: &Path) -> bool {
        RealFs.exists(path)
    }
    fn create_dir(&self, path: &Path) -> std::io::Result<()> {
        RealFs.create_dir(path)
    }
    fn write_tmp(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        RealFs.write_tmp(path, bytes)
    }
    fn fsync(&self, path: &Path) -> std::io::Result<()> {
        if let Some((target, done)) = &self.grow_on_fsync
            && !done.swap(true, Ordering::SeqCst)
        {
            use std::io::Write;
            fs::OpenOptions::new()
                .append(true)
                .open(target)?
                .write_all(&[b'x'; 64])?;
        }
        RealFs.fsync(path)
    }
    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        RealFs.rename(from, to)
    }
    fn fsync_dir(&self, dir: &Path) -> std::io::Result<()> {
        if self.fail_dir_sync.as_deref() == Some(dir) {
            return Err(std::io::Error::other("injected"));
        }
        RealFs.fsync_dir(dir)
    }
    fn remove(&self, path: &Path) -> std::io::Result<()> {
        RealFs.remove(path)
    }
    fn remove_dir_all(&self, path: &Path) -> std::io::Result<()> {
        RealFs.remove_dir_all(path)
    }
    fn lock(&self, path: &Path) -> std::io::Result<Box<dyn Send + Sync>> {
        RealFs.lock(path)
    }
    fn ubiquitous(&self, dir: &Path) -> bool {
        RealFs.ubiquitous(dir)
    }
}

fn walk(dir: &Path, skip_adoption: bool) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(at) = stack.pop() {
        for entry in fs::read_dir(&at).unwrap() {
            let path = entry.unwrap().path();
            let rel = path
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if skip_adoption && (rel == BACKUPS_DIR || rel == ADOPTED_FILE) {
                continue;
            }
            if path.is_dir() {
                stack.push(path.clone());
            }
            out.push((rel, path));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    walk(dir, true)
        .into_iter()
        .filter(|(_, p)| !p.is_dir())
        .map(|(rel, p)| {
            let size = fs::symlink_metadata(&p).unwrap().len();
            let body = if size > 1 << 20 {
                size.to_le_bytes().to_vec()
            } else {
                fs::read(&p).unwrap_or_default()
            };
            (rel, body)
        })
        .collect()
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[derive(Default)]
struct FakeHost {
    answers: Vec<Choice>,
    asked: Vec<Dialog>,
    copied: Vec<String>,
}

impl RefusalHost for FakeHost {
    fn ask(&mut self, dialog: &Dialog) -> Choice {
        self.asked.push(dialog.clone());
        if self.answers.is_empty() {
            Choice::Quit
        } else {
            self.answers.remove(0)
        }
    }

    fn copy(&mut self, text: &str) {
        self.copied.push(text.to_owned());
    }
}

fn write_telemetry(dir: &Path, epoch: &str, sharing: bool, watch: Option<(i64, i64)>) {
    let mut doc = json!({ "version": 2, "sharing": sharing, "epoch": epoch });
    let o = doc.as_object_mut().unwrap();
    if sharing {
        o.insert(
            "installId".into(),
            json!("11111111-2222-4333-8444-555555555555"),
        );
        o.insert("decidedAt".into(), json!(1));
        o.insert("askDoneAt".into(), json!(1));
    }
    if let Some((s, u)) = watch {
        for (k, v) in [
            ("watchReport", json!("FB-1")),
            ("watchStartedAt", json!(s)),
            ("watchUntil", json!(u)),
            ("sharingUntil", json!(u)),
            ("watchCountedMs", json!(0)),
            ("watchCheckedAt", json!(s)),
        ] {
            o.insert(k.into(), v);
        }
    }
    put(dir.join("telemetry.json"), doc.to_string());
}

fn oversized_folder() -> Temp {
    let dir = react_native_folder();
    grow_sync_state(&dir);
    write_telemetry(&dir, "e1", true, None);
    dir
}

fn refused_folder() -> (Temp, Refusal) {
    let dir = oversized_folder();
    let refusal = take_dir(&dir).unwrap_err();
    (dir, refusal)
}

fn start_with(
    dir: &Path,
    cache: &Path,
    host: Option<&mut dyn RefusalHost>,
) -> Result<Option<Adopted>, Refusal> {
    let pending = PendingCounts::under(cache, dir);
    take_or_ask(need(dir, Some(cache)), &RealFs, dir, host, pending.as_ref())
}

type Heard = std::rc::Rc<std::cell::RefCell<Vec<(Answer, bool)>>>;

fn ask_drawn(cx: &mut gpui::TestAppContext) -> (Heard, gpui::VisualTestContext) {
    let (_dir, refusal) = refused_folder();
    let heard: Heard = Default::default();
    let recorded = heard.clone();
    cx.update(|cx| {
        ask_in_window(cx, refusal, None, move |answer, _, cx| {
            let readable = cx
                .windows()
                .into_iter()
                .filter_map(|w| w.downcast::<ardia_ui::alert::AlertView>())
                .all(|w| w.read_with(cx, |v, _| v.answered()).is_ok());
            recorded.borrow_mut().push((answer, readable));
        })
    });
    cx.run_until_parked();
    let window = cx
        .update(|cx| cx.windows().into_iter().next())
        .expect("the dialog opened");
    (heard, gpui::VisualTestContext::from_window(window, cx))
}

fn quit_mode(cx: &mut gpui::TestAppContext) -> gpui::QuitMode {
    cx.update(|cx| cx.quit_mode())
}

fn expect_heard(heard: &Heard, visual: &mut gpui::VisualTestContext, answer: Answer) {
    visual.run_until_parked();
    assert_eq!(*heard.borrow(), vec![(answer, true)]);
}

#[test]
fn react_native_adoption_and_folder_state_decisions() {
    let (d, Adopted { backup, files, .. }) = adopted_dir();
    assert_eq!(
        (files, text(backup.join("session.json")).as_str()),
        (7, "{\"version\":11}")
    );
    for copied in [
        "sync-state.nns",
        "Chromium/Local State",
        "Chromium/Default/Secure Preferences",
        "Chromium/Profile p-1/Preferences",
    ] {
        assert!(backup.join(copied).is_file(), "{copied}");
    }
    for skipped in ["Chromium/Default/Cookies", "ardia.lock"] {
        assert!(!backup.join(skipped).exists(), "{skipped}");
    }
    let marker = read_json(&d.join(ADOPTED_FILE));
    assert_eq!(d.join(marker["backup"].as_str().unwrap()), backup);
    assert!(fs::symlink_metadata(d.join(ENGINE_LOCK)).is_err());
    assert_eq!(prepare(&d, true), Prepared::AlreadyAdopted);
    assert_eq!(fs::read_dir(d.join(BACKUPS_DIR)).unwrap().count(), 1);
    assert_eq!(text(d.join("session.json")), "{\"version\":11}");
    assert_eq!(text(d.join("Chromium/Default/Preferences")), "{\"a\":1}");
    assert_eq!(
        sorted_names(&d.join(ENGINE_DIR)),
        ["Default", "Local State", "Profile p-1"]
    );

    let scratch = folder_with(&[("session.json", "{}")]);
    assert_eq!(prepare(&scratch, false), Prepared::Scratch);
    assert!(!scratch.join(ADOPTED_FILE).exists());

    let f = folder_with(&[]);
    assert_eq!(prepare(&f, true), Prepared::Fresh);
    assert!(!f.join(BACKUPS_DIR).exists() && !f.join(ENGINE_DIR).exists());
    assert_eq!(decide(&f.join("absent"), true), Prepared::Fresh);

    let backups_only = folder_with(&[("session-backup-2.json", "{}"), ("plugins.json", "{}")]);
    assert!(matches!(
        adopt_now(&backups_only),
        Ok(Adopted { files: 2, .. })
    ));

    let b = folder_with(&[("session.json", "{}"), (BACKUPS_DIR, "a file")]);
    assert!(adopt_now(&b).is_err() && !b.join(ADOPTED_FILE).exists() && !adopted(&b));

    let l = folder_with(&[("plugins.json", "{}")]);
    assert_eq!(
        (other_app_holding(&l), decide(&l, true)),
        (None, Prepared::Fresh)
    );
    put(l.join("session.json"), "{\"version\":11}");
    assert!(matches!(decide(&l, true), Prepared::Needed(_)));

    let d = react_native_folder();
    let before = sorted_names(&d);
    let Prepared::Needed(adoption) = prepare(&d, true) else {
        panic!("no adoption needed");
    };
    assert_eq!(sorted_names(&d), before);
    assert!(!d.join(BACKUPS_DIR).exists());
    let taken = adoption.take(&RealFs, &d).unwrap();
    assert!(!taken.reused && adopted(&d) && prepare(&d, true) == Prepared::AlreadyAdopted);
}

#[test]
fn untrusted_markers_corrupted_partial_and_interrupted_backups() {
    let outside = folder_with(&[
        ("session.json", "{}"),
        (ADOPTED_FILE, "{\"backup\":\"../elsewhere\"}"),
    ]);
    assert!(!adopted(&outside));

    let (d, Adopted { backup, files, .. }) = adopted_dir();
    assert!(adopted(&d));
    let marker_path = d.join(ADOPTED_FILE);
    let marker = read_json(&marker_path);

    let mut fewer = marker.clone();
    fewer["files"] = json!(files - 1);
    write_json(&marker_path, &fewer);
    assert!(!adopted(&d));
    write_json(&marker_path, &marker);
    assert!(adopted(&d));

    let manifest = backup.join(MANIFEST_FILE);
    let mut listed = read_json(&manifest);
    let first = listed["files"][0].clone();
    let arr = listed["files"].as_array_mut().unwrap();
    arr.pop();
    arr.push(first);
    write_json(&manifest, &listed);
    assert!(!backup_is_whole(&backup) && !adopted(&d));

    let mut no_manifest = marker;
    no_manifest
        .as_object_mut()
        .unwrap()
        .remove("manifestSha256");
    write_json(&marker_path, &no_manifest);
    assert!(!adopted(&d));

    let (d, Adopted { backup, .. }) = adopted_dir();
    fs::remove_dir_all(&backup).unwrap();
    let _ = fs::remove_file(d.join(ENGINE_LOCK));
    assert!(!adopted(&d));
    let Adopted { backup, .. } = adopt_now(&d).unwrap();
    assert!(backup_is_whole(&backup));

    fs::remove_file(backup.join("session.json")).unwrap();
    assert!(!adopted(&d) && adopt_now(&d).is_ok());
    let newest = fs::read_dir(d.join(BACKUPS_DIR))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| backup_is_whole(p))
        .max()
        .expect("no whole backup");
    let prefs = newest.join("Chromium/Default/Preferences");
    put(&prefs, "{\"a\":2}");
    assert!(!backup_is_whole(&newest));
    put(&prefs, "{\"a\":1}");
    assert!(backup_is_whole(&newest));
    put(
        newest.join(MANIFEST_FILE),
        "{\"version\":2,\"files\":[{\"path\":\"../session.json\",\"size\":1,\"sha256\":\"x\"}]}",
    );
    assert!(!backup_is_whole(&newest));

    let d = react_native_folder();
    let leftover = d.join(BACKUPS_DIR).join(".partial-react-native-7");
    let older = d.join(BACKUPS_DIR).join(".partial-react-native-3");
    for half in [&leftover, &older] {
        put(half.join("session.json"), "half");
    }
    let taken = adopt_at(&d, 7);
    assert!(!taken.reused && !older.exists() && !leftover.exists() && adopted(&d));
    assert_eq!(text(taken.backup.join("session.json")), "{\"version\":11}");

    let d = react_native_folder();
    let first = adopt_at(&d, 5);
    fs::remove_file(d.join(ADOPTED_FILE)).unwrap();
    put(d.join("session.json"), "{\"version\":12}");
    let again = adopt_at(&d, 9);
    assert!(!again.reused && again.backup != first.backup);
    assert_eq!(text(again.backup.join("session.json")), "{\"version\":12}");

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let d = react_native_folder();
        let first = adopt_at(&d, 5);
        fs::remove_file(d.join(ADOPTED_FILE)).unwrap();
        let partial = d
            .join(BACKUPS_DIR)
            .join(format!("{PARTIAL_PREFIX}react-native-5"));
        fs::rename(&first.backup, &partial).unwrap();
        let inode = |p: &Path| fs::metadata(p.join("session.json")).unwrap().ino();
        let before = inode(&partial);
        let again = adopt_at(&d, 9);
        assert!(again.reused && again.backup == first.backup && inode(&again.backup) == before);
        assert!(adopted(&d));
        fs::remove_file(d.join(ADOPTED_FILE)).unwrap();
        let kept = adopt_at(&d, 11);
        assert!(kept.reused && kept.backup == first.backup);
    }
}

#[test]
fn lock_owner_executable_and_test_hook_predicates() {
    for (raw, expected) in [
        ("studio.local-4242", Some(("studio.local".into(), 4242))),
        ("host-0", None),
        ("-12", None),
        ("nohyphen", None),
    ] {
        assert_eq!(lock_owner(raw), expected, "{raw}");
    }
    for (path, expected) in [
        ("/Applications/Ardia.app/Contents/MacOS/Ardia", true),
        ("/tmp/x/Ardia.app/Contents/MacOS/ardia", true),
        ("/bin/sleep", false),
        ("/bin/zsh", false),
        ("/usr/lib/ardia/ardia", true),
        ("/usr/lib/ardia/chrome", false),
        ("/opt/google/chrome/chrome", false),
    ] {
        assert_eq!(is_app_executable(Path::new(path)), expected, "{path}");
    }

    let env = |k: &'static str, v: &'static str| move |n: &str| (n == k).then(|| v.to_owned());
    let gate = env(TEST_ENGINE_GATE_ENV, "/tmp/gate");
    assert_eq!(
        test_engine_gate(true, &gate),
        Some(PathBuf::from("/tmp/gate"))
    );
    assert_eq!(test_engine_gate(false, &gate), None);
    assert_eq!(test_engine_gate(true, &|_| None), None);
    assert_eq!(test_engine_gate(true, &|_| Some(String::new())), None);

    let a1 = env(TEST_ADOPT_ENV, "1");
    let a0 = env(TEST_ADOPT_ENV, "0");
    assert!(adopts(false, false, &|_| None) && !adopts(true, true, &|_| None));
    assert!(adopts(true, true, &a1) && !adopts(true, false, &a1) && !adopts(true, true, &a0));

    let cont = env(TEST_REFUSAL_ANSWER_ENV, "continue");
    for (val, expected) in [
        ("continue", Some(Choice::ContinueWithoutBackup)),
        ("quit", Some(Choice::Quit)),
        ("maybe", None),
    ] {
        assert_eq!(
            test_refusal_answer(true, &env(TEST_REFUSAL_ANSWER_ENV, val)),
            expected
        );
    }
    assert_eq!(test_refusal_answer(false, &cont), None);
    assert_eq!(test_refusal_answer(true, &|_| None), None);
    assert_eq!(test_refusal_answer_in(false, true, &cont), None);
    assert!(crate::cli::test_hooks_allowed_for(
        true,
        false,
        Some(crate::cli::DEV_BUNDLE_ID)
    ));
}

#[cfg(unix)]
#[test]
fn unix_permissions_locks_symlinks_and_fifos() {
    for sub in [ENGINE_DIR, "Chromium/Default"] {
        let d = react_native_folder();
        let taken = with_mode(&d.join(sub), 0o000, || adopt_now(&d));
        assert!(taken.is_err() && !d.join(ADOPTED_FILE).exists());
    }

    let host = platform::this_host().unwrap();
    let link_lock = |d: &Path, t: &str| symlink(t, d.join(ENGINE_LOCK)).unwrap();
    let replace_with_link = |target: &Path, link: &Path| {
        fs::remove_file(link).unwrap();
        symlink(target, link).unwrap();
    };
    let session_dir = || {
        let dir = folder_with(&[("session.json", "{}")]);
        fs::create_dir_all(dir.join(ENGINE_DIR)).unwrap();
        dir
    };

    let d = session_dir();
    let mut other = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    link_lock(&d, &format!("{host}-{}", other.id()));
    assert!(adopt_now(&d).is_ok());
    let _ = (other.kill(), other.wait());

    let d = session_dir();
    let fake = Temp::new();
    let exe = fake.join("Ardia");
    assert!(
        std::process::Command::new("cp")
            .args(["/bin/sleep", exe.to_str().unwrap()])
            .status()
            .unwrap()
            .success()
    );
    let mut ardia = crate::spawn::spawn(std::process::Command::new(&exe).arg("30")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !platform::executable_of(ardia.id()).is_some_and(|p| is_app_executable(&p)) {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    link_lock(&d, &format!("{host}-{}", ardia.id()));
    assert_eq!(
        prepare(&d, true),
        Prepared::OtherAppRunning { pid: ardia.id() }
    );
    assert_clean(&d);
    let _ = (ardia.kill(), ardia.wait());
    assert!(adopt_now(&d).is_ok());

    let d = session_dir();
    let engine = d.join(ENGINE_DIR);
    assert!(holds_engine_lock(&d, &engine).is_err());
    link_lock(&d, &format!("{host}-{}", std::process::id()));
    assert_eq!(holds_engine_lock(&d, &engine), Ok(()));
    let e = Temp::new();
    assert!(
        holds_engine_lock(&d, &e)
            .unwrap_err()
            .contains("the engine took")
    );
    fs::remove_file(d.join(ENGINE_LOCK)).unwrap();
    link_lock(&d, &format!("{host}-1"));
    assert!(holds_engine_lock(&d, &engine).is_err());

    let d = react_native_folder();
    let precious = e.join(".partial-react-native-1");
    put(precious.join("keep.txt"), "mine");
    symlink(&e, d.join(BACKUPS_DIR)).unwrap();
    assert!(adopt_now(&d).is_err() && precious.join("keep.txt").exists());
    assert_eq!(fs::read_dir(&e).unwrap().count(), 1);
    assert!(!d.join(ADOPTED_FILE).exists());

    let d = react_native_folder();
    let target = e.join("target");
    put(&target, "untouched");
    symlink(&target, d.join(format!(".{ADOPTED_FILE}.partial"))).unwrap();
    adopt_now(&d).unwrap();
    assert_eq!(text(&target), "untouched");
    assert!(adopted(&d));

    let (_d, Adopted { backup, .. }) = adopted_dir();
    let fifo = backup.join("session.json");
    fs::remove_file(&fifo).unwrap();
    let cpath = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(cpath.as_ptr(), 0o600) }, 0);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(backup_is_whole(&backup));
    });
    assert!(!rx.recv_timeout(Duration::from_secs(5)).expect("FIFO"));

    let (d, Adopted { backup, .. }) = adopted_dir();
    let prefs = backup.join("Chromium/Default/Preferences");
    let outside = e.join("Preferences");
    fs::copy(&prefs, &outside).unwrap();
    replace_with_link(&outside, &prefs);
    assert!(!backup_is_whole(&backup) && !adopted(&d));

    let (d, Adopted { backup, .. }) = adopted_dir();
    let moved = e.join("copy");
    fs::rename(&backup, &moved).unwrap();
    symlink(&moved, &backup).unwrap();
    assert!(!adopted(&d));
    fs::remove_file(&backup).unwrap();
    fs::create_dir(&backup).unwrap();
    symlink(moved.join("Chromium"), backup.join("Chromium")).unwrap();
    for name in [
        MANIFEST_FILE,
        "session.json",
        "sync-state.nns",
        "plugins.json",
    ] {
        fs::rename(moved.join(name), backup.join(name)).unwrap();
    }
    assert!(!backup_is_whole(&backup));

    let d = react_native_folder();
    let secret = e.join("secret");
    put(&secret, "not the profile's");
    replace_with_link(&secret, &d.join("Chromium/Profile p-1/Preferences"));
    let Adopted { backup, files, .. } = adopt_now(&d).unwrap();
    assert_eq!(files, 6);
    assert!(!backup.join("Chromium/Profile p-1/Preferences").exists());

    let not_a_folder = e.join("profile");
    put(&not_a_folder, "a file");
    let err = super::backup::Made::default()
        .undo(&RealFs, &not_a_folder)
        .unwrap_err();
    assert!(err.contains(&format!(
        "looking for {}",
        not_a_folder.join(BACKUPS_DIR).display()
    )));
}

#[test]
fn backup_manifest_scan_and_partial_limits_are_enforced() {
    let (d, Adopted { backup, .. }) = adopted_dir();
    let manifest = backup.join(MANIFEST_FILE);
    let mut listed = read_json(&manifest);
    let first = listed["files"][0].clone();
    listed["files"] = Value::Array((0..=MAX_ENTRIES).map(|_| first.clone()).collect());
    write_json(&manifest, &listed);
    assert!(!backup_is_whole(&backup));
    put(&manifest, vec![b' '; (MAX_SMALL_DOC + 10) as usize]);
    assert!(!backup_is_whole(&backup));
    let (size, _) = digest_regular(&d, "session.json", &mut Budget::new(LIMITS)).unwrap();
    assert_eq!(size, "{\"version\":11}".len() as u64);

    let d = react_native_folder();
    let backups = d.join(BACKUPS_DIR);
    for n in 0..(MAX_CANDIDATES + 5) {
        fs::create_dir_all(backups.join(format!("{PARTIAL_PREFIX}react-native-{n:04}"))).unwrap();
    }
    assert_eq!(reusable(&backups, &listing(&d)).unwrap(), None);

    let d = folder_with(&[
        ("a.json", "{}"),
        ("b.json", "{}"),
        ("c.json", "{}"),
        ("d.json", "{}"),
    ]);
    let seen: Vec<_> = scan_up_to(&d, 3).unwrap().collect();
    assert!(seen.len() == 4 && seen[3].is_err());
    assert_eq!(scan_up_to(&d, 10).unwrap().count(), 4);

    let d = Temp::new();
    for n in 0..4 {
        fs::create_dir(d.join(format!("{PARTIAL_PREFIX}react-native-{n}"))).unwrap();
    }
    let err = clear_partials_within(&d, 2).unwrap_err();
    assert!(err.contains("after 2 entries") && err.contains("weren't checked"));
    assert_eq!(fs::read_dir(&d).unwrap().count(), 2);

    let d = folder_with(&[("session.json", "{}")]);
    let long = "x".repeat(200);
    for n in 0..4000 {
        fs::write(d.join(format!("{long}-{n:04}.json")), "{}").unwrap();
    }
    assert!(
        adopt_now(&d)
            .unwrap_err()
            .contains("over what a start reads back")
    );
    assert!(!d.join(ADOPTED_FILE).exists() && !adopted(&d));

    let d = folder_with(&[("session.json", "{\"version\":11}")]);
    let mut made = 0;
    let at = loop {
        fs::write(d.join(format!("junk-{made:03}.txt")), "").unwrap();
        made += 1;
        let at = fs::read_dir(&d)
            .unwrap()
            .position(|e| e.unwrap().file_name() == "session.json")
            .unwrap();
        if at > 0 {
            break at;
        }
    };
    assert!(
        !scan_up_to(&d, at)
            .unwrap()
            .flatten()
            .any(|e| e.file_name() == "session.json")
    );
    assert!(holds_a_session_within(&d, at).unwrap());
    fs::rename(d.join("session.json"), d.join("session-backup-1.json")).unwrap();
    let err = holds_a_session_within(&d, 0).unwrap_err();
    assert!(matches!(reason_of(&err), Some(Reason::TooMany { .. })));

    let d = Temp::new();
    for n in 0..=MAX_SCAN {
        fs::File::create(d.join(format!("junk-{n:05}"))).unwrap();
    }
    assert_eq!(
        take_dir(&d).unwrap_err().reason,
        Reason::TooMany {
            folder: d.to_path_buf(),
            limit: MAX_SCAN
        }
    );
    assert_clean(&d);
    put(d.join("session.json"), "{\"version\":11}");
    assert!(matches!(
        take_dir(&d).unwrap_err().reason,
        Reason::TooMany { .. }
    ));
    assert!(!d.join(BACKUPS_DIR).exists() && !adopted(&d));
}

#[test]
fn size_growth_dir_sync_and_candidate_budgets() {
    let lim = |document, total| Limits { document, total };
    let run_grow = |dir: &Path| {
        let fs_fault = FaultFs {
            grow_on_fsync: Some((dir.join("sync-state.nns"), AtomicBool::new(false))),
            fail_dir_sync: None,
        };
        take_lim(dir, &fs_fault, 32, 4096)
    };

    let d = react_native_folder();
    grow_sync_state(&d);
    let started = Instant::now();
    assert_eq!(
        take_dir(&d).unwrap_err().reason,
        too_large(d.join("sync-state.nns"), 1 << 40, MAX_DOCUMENT, false)
    );
    assert!(started.elapsed() < Duration::from_secs(30));
    assert_eq!(
        fs::read_dir(d.join(BACKUPS_DIR)).map_or(0, |e| e.count()),
        0
    );
    assert!(!d.join(ADOPTED_FILE).exists());

    let d = react_native_folder();
    let err = take_lim(&d, &RealFs, 1024, 40).unwrap_err();
    assert!(matches!(
        err.reason,
        Reason::TooLarge {
            whole_copy: true,
            limit: 40,
            ..
        }
    ));
    assert_clean(&d);
    assert!(
        Adoption::at(3)
            .take_within(&RealFs, &d, lim(1024, 4096))
            .is_ok()
    );

    let d = react_native_folder();
    let err = run_grow(&d).unwrap_err();
    assert_eq!(
        err.reason,
        too_large(d.join("sync-state.nns"), 69, 32, false)
    );
    assert!(err.cleanup.is_none());
    assert_clean(&d);

    let d = react_native_folder();
    let older = d.join(BACKUPS_DIR).join("react-native-1");
    put(older.join("note.txt"), "an older copy");
    assert!(run_grow(&d).is_err());
    assert_eq!(sorted_names(&d.join(BACKUPS_DIR)), ["react-native-1"]);
    assert_eq!(text(older.join("note.txt")), "an older copy");

    use std::io::Write;
    let d = folder_with(&[("sync-state.nns", "state")]);
    let target = d.join("sync-state.nns");
    let (file, declared) = open_regular(&d, "sync-state.nns").unwrap();
    assert_eq!(declared, 5);
    fs::OpenOptions::new()
        .append(true)
        .open(&target)
        .unwrap()
        .write_all(&[b'x'; 100])
        .unwrap();
    let mut budget = Budget::new(lim(16, 1024));
    let mut sink = Vec::new();
    let err = budget
        .stream_open(file, declared, &target, &mut sink)
        .unwrap_err();
    assert_eq!(
        reason_of(&err),
        Some(Reason::Grew {
            path: target,
            limit: 16
        })
    );
    assert_eq!((sink.len(), budget.used, budget.allowance()), (16, 17, 16));

    for fail_root in [true, false] {
        let d = react_native_folder();
        let before = snapshot(&d);
        let fs_fault = FaultFs {
            fail_dir_sync: Some(if fail_root {
                d.to_path_buf()
            } else {
                d.join(BACKUPS_DIR)
            }),
            ..FaultFs::default()
        };
        let refusal = need(&d, None).take(&fs_fault, &d).unwrap_err();
        if fail_root {
            assert!(matches!(refusal.reason, Reason::NotSaved { .. }));
            assert!(
                refusal
                    .cleanup
                    .as_deref()
                    .is_some_and(|c| c.contains("syncing"))
            );
            assert!(matches!(decide(&d, true), Prepared::Needed(_)));
        } else {
            assert!(refusal.cleanup.is_none());
        }
        assert_clean(&d);
        assert_eq!(snapshot(&d), before);
    }

    for mutate_copy in [false, true] {
        let d = react_native_folder();
        let first = adopt_at(&d, 5);
        fs::remove_file(d.join(ADOPTED_FILE)).unwrap();
        let backups = d.join(BACKUPS_DIR);
        for n in 0..MAX_CANDIDATES {
            let cand = backups.join(format!("{PARTIAL_PREFIX}react-native-9{n}"));
            copy_tree(&first.backup, &cand);
            if mutate_copy {
                put(cand.join("sync-state.nns"), "STATE");
            }
        }
        let one_copy: u64 = read_manifest(&first.backup)
            .unwrap()
            .0
            .iter()
            .map(|f| f.size)
            .sum();
        let mut budget = if mutate_copy {
            put(first.backup.join("sync-state.nns"), "STATE");
            Budget::new(lim(1024, one_copy * 2))
        } else {
            put(d.join("session.json"), "{\"version\":12}");
            Budget::new(LIMITS)
        };
        assert_eq!(
            reusable_within(&backups, &listing(&d), &mut budget).unwrap(),
            None
        );
        assert!(if mutate_copy {
            budget.used > 0 && budget.used <= one_copy * 2
        } else {
            budget.used == 0
        });
    }
}

#[gpui::test]
fn the_drawn_dialog_quits_after_as_many_copies_as_the_mac_asks(cx: &mut gpui::TestAppContext) {
    let (heard, mut visual) = ask_drawn(cx);
    visual.simulate_keystrokes("tab tab");
    for _ in 0..MAX_ASKS - 1 {
        visual.simulate_keystrokes("space");
    }
    visual.run_until_parked();
    assert!(heard.borrow().is_empty());
    visual.simulate_keystrokes("space");
    expect_heard(&heard, &mut visual, Answer::Quit);
}

#[gpui::test]
fn the_drawn_dialog_continues_and_closes(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.set_quit_mode(gpui::QuitMode::LastWindowClosed));
    let (heard, mut visual) = ask_drawn(cx);
    assert_eq!(quit_mode(cx), gpui::QuitMode::Explicit);
    visual.simulate_keystrokes("tab space");
    expect_heard(&heard, &mut visual, Answer::ContinueWithoutBackup);
    assert!(cx.update(|cx| cx.windows().is_empty()));
    assert_eq!(quit_mode(cx), gpui::QuitMode::LastWindowClosed);
}

#[gpui::test]
fn the_quit_mode_holds_until_a_closed_dialog_is_gone(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.set_quit_mode(gpui::QuitMode::LastWindowClosed));
    let (heard, mut visual) = ask_drawn(cx);
    assert!(visual.simulate_close());
    expect_heard(&heard, &mut visual, Answer::Quit);
    assert_eq!(quit_mode(cx), gpui::QuitMode::Explicit);
    visual.update(|window, _| window.remove_window());
    visual.run_until_parked();
    assert_eq!(quit_mode(cx), gpui::QuitMode::LastWindowClosed);
}

#[gpui::test]
fn a_dialog_removed_without_an_answer_quits(cx: &mut gpui::TestAppContext) {
    let (heard, mut visual) = ask_drawn(cx);
    visual.update(|window, _| window.remove_window());
    expect_heard(&heard, &mut visual, Answer::Quit);
}

#[test]
fn dialog_copy_refusal_choices_early_partial_cleanup_and_hidden_start() {
    use ardia_ui::primitives::controls::ButtonKind;
    let (dir, refusal) = refused_folder();
    let dialog = refusal_dialog(&refusal);
    let spec = refusal_alert(&dialog);
    let p = spec.paragraphs();
    let paras: Vec<&str> = p.iter().map(AsRef::as_ref).collect();
    assert_eq!(dialog.title, SKIP_TITLE);
    assert_eq!(spec.title.as_ref(), SKIP_TITLE);
    assert_eq!(spec.detail.as_ref(), dialog.detail);
    assert_eq!(
        paras,
        [refusal.reason.plain().as_str(), SKIP_DETAIL, SKIP_WARNING]
    );
    let buttons: Vec<_> = spec
        .buttons
        .iter()
        .map(|b| (b.label.as_ref(), b.kind))
        .collect();
    assert_eq!(
        buttons,
        [
            (QUIT_BUTTON, ButtonKind::Primary),
            (CONTINUE_BUTTON, ButtonKind::Destructive),
            (COPY_BUTTON, ButtonKind::Plain),
        ]
    );
    assert_eq!((spec.default, spec.cancel), (0, 0));
    assert_eq!(
        start_failure_line(SKIP_TITLE, SKIP_DETAIL),
        format!("{SKIP_TITLE}\n\n{SKIP_DETAIL}")
    );
    assert!(dialog.detail.starts_with(&format!(
        "\u{201C}{}\u{201D} is 1099.5 GB, larger than the 250 MB Ardia can copy from one file.",
        dir.join("sync-state.nns").display()
    )));
    assert!(dialog.detail.ends_with(SKIP_WARNING) && !dialog.detail.to_lowercase().contains("mac"));
    assert_eq!(
        dialog.buttons,
        [
            (QUIT_BUTTON, Choice::Quit),
            (CONTINUE_BUTTON, Choice::ContinueWithoutBackup),
            (COPY_BUTTON, Choice::CopyDetails),
        ]
    );
    let reasons = [
        (
            Reason::TooMany {
                folder: "/x/Chromium".into(),
                limit: MAX_SCAN,
            },
            "\u{201C}/x/Chromium\u{201D} holds more than 16384 items, too many for Ardia to look through.",
        ),
        (
            Reason::Unreadable {
                path: "/x/session.json".into(),
                problem: "Permission denied".into(),
            },
            "Ardia couldn't read \u{201C}/x/session.json\u{201D}: Permission denied.",
        ),
        (
            too_large("/x/a.json".into(), 5, MAX_BACKUP, true),
            "Your tabs and settings take up more than the 1 GB Ardia can copy. It reached that limit at \u{201C}/x/a.json\u{201D}.",
        ),
    ];
    for (reason, expected) in reasons {
        assert_eq!(reason.plain(), expected);
    }

    let run_host = |answers: &[Choice]| {
        let (d, c) = (oversized_folder(), Temp::new());
        let mut host = FakeHost {
            answers: answers.to_vec(),
            ..FakeHost::default()
        };
        let before = (snapshot(&d), walk(&d, false));
        let res = start_with(&d, &c, Some(&mut host));
        (d, c, host, before, res)
    };

    let (d, c, host, (before, _), res) = run_host(&[Choice::Quit]);
    assert_eq!(
        (refuse_without_backup(&res.unwrap_err()), host.asked.len()),
        (4, 1)
    );
    assert_clean(&d);
    assert_eq!(snapshot(&d), before);
    let counts = take_pending(&pending_path(&c, &d), Some("e1"));
    assert!(counts[ADOPTION_FAILURES] == 1 && counts[INCOMPLETE_READS] == 1);
    assert!(counts.get(SKIPPED_BACKUPS).is_none());

    let (d, c, _, before, res) = run_host(&[Choice::ContinueWithoutBackup]);
    assert!(matches!(res, Ok(None)));
    assert_eq!((snapshot(&d), walk(&d, false)), before);
    let pending = pending_path(&c, &d);
    let cache_files: Vec<_> = walk(&c, false).into_iter().map(|(r, _)| r).collect();
    assert_eq!(
        cache_files,
        [pending.file_name().unwrap().to_string_lossy().into_owned()]
    );
    assert_eq!(take_pending(&pending, Some("e1"))[SKIPPED_BACKUPS], 1);
    assert!(matches!(decide(&d, true), Prepared::Needed(_)));
    let mut next = FakeHost::default();
    assert!(start_with(&d, &c, Some(&mut next)).is_err() && next.asked.len() == 1);

    let (d, _, host, _, res) = run_host(&[Choice::CopyDetails, Choice::Quit]);
    assert!(res.is_err() && host.asked.len() == 2 && host.copied.len() == 1);
    let copied = &host.copied[0];
    assert!(
        copied.contains("Kind: document_too_large")
            && copied.contains(&format!("Data folder: {}", d.display()))
            && copied.contains("sync-state.nns")
            && !d.join(ADOPTED_FILE).exists()
    );

    let (d, c) = (oversized_folder(), Temp::new());
    assert!(start_with(&d, &c, None).is_err() && !d.join(ADOPTED_FILE).exists());
    fs::remove_file(d.join("telemetry.json")).unwrap();
    let crate::cli::CliOutcome::Run(config) = crate::cli::parse(
        [
            "ardia".into(),
            "--data-dir".into(),
            d.as_os_str().to_owned(),
            "--background".into(),
        ],
        &|_| None,
    ) else {
        panic!("no launch config");
    };
    let err = crate::boot::take_adoption(need(&d, None), &config).unwrap_err();
    assert_eq!(
        (err.data_dir.as_path(), err.reason.kind()),
        (d.0.path(), "document_too_large")
    );

    let d = react_native_folder();
    let backups = d.join(BACKUPS_DIR);
    let stuck = backups.join(format!("{PARTIAL_PREFIX}react-native-1"));
    let loose = backups.join(format!("{PARTIAL_PREFIX}react-native-2"));
    let kept = backups.join("react-native-0");
    for folder in [&stuck, &loose, &kept] {
        put(folder.join("session.json"), "half");
    }
    grow_sync_state(&d);
    #[cfg(unix)]
    let refusal = with_mode(&stuck, 0o500, || take_dir(&d)).unwrap_err();
    #[cfg(not(unix))]
    let refusal = take_dir(&d).unwrap_err();
    assert!(matches!(refusal.reason, Reason::TooLarge { .. }) && !loose.exists() && kept.exists());
    #[cfg(unix)]
    assert!(
        refusal
            .cleanup
            .as_deref()
            .is_some_and(|c| c.contains("react-native-1"))
    );
}

#[test]
fn start_counts_and_sharing_consent_rules() {
    let pair = |ep: Option<&str>| {
        let (d, c) = (react_native_folder(), Temp::new());
        if let Some(ep) = ep {
            write_telemetry(&d, ep, true, None);
        }
        (d, c)
    };

    let (d, c) = pair(Some("period-a"));
    assert!(need(&d, Some(&c)).take(&RealFs, &d).is_ok());
    let counts = take_pending(&pending_path(&c, &d), Some("period-a"));
    assert!(counts[ADOPTIONS] == 1 && counts.get(REUSES).is_none());

    let (d, c) = pair(Some("e1"));
    let pending = PendingCounts::under(&c, &d).unwrap();
    let take = |ep| take_pending(&pending.path, ep);
    assert!(pending.path.starts_with(&c) && pending.path != pending_path(&c, &d.join("other")));
    assert!(pending.record(INCOMPLETE_READS).unwrap() && pending.record(INCOMPLETE_READS).unwrap());
    assert!(pending.record(ADOPTION_FAILURES).unwrap() && pending.record("made_up_field").is_err());
    assert!(take(None).is_empty() && pending.path.exists());
    let counts = take(Some("e1"));
    assert!(counts[INCOMPLETE_READS] == 2 && counts[ADOPTION_FAILURES] == 1);
    assert!(!pending.path.exists() && take(Some("e1")).is_empty());

    assert!(pending.record(INCOMPLETE_READS).unwrap());
    assert!(take(Some("e2")).is_empty() && !pending.path.exists());

    assert!(pending.record(INCOMPLETE_READS).unwrap());
    write_telemetry(&d, "e2", true, None);
    assert!(
        PendingCounts::under(&c, &d)
            .unwrap()
            .record(ADOPTION_FAILURES)
            .unwrap()
    );
    let counts = take(Some("e2"));
    assert!(counts.len() == 1 && counts[ADOPTION_FAILURES] == 1);

    for (ver, expected) in [
        (PENDING_VERSION + 1, None),
        (PENDING_VERSION, Some(MAX_PENDING)),
    ] {
        write_json(
            &pending.path,
            &json!({ "version": ver, "epoch": "e1", "counts": { INCOMPLETE_READS: 1u64 << 40, "page_url": 3 } }),
        );
        let counts = take(Some("e1"));
        assert_eq!(
            (
                counts.get(INCOMPLETE_READS).and_then(Value::as_u64),
                counts.len(),
            ),
            (expected, usize::from(expected.is_some()))
        );
    }

    let (d, c) = pair(None);
    assert_eq!(sharing_epoch(&d), None);
    write_telemetry(&d, "e1", true, None);
    let before = snapshot(&d);
    assert_eq!(sharing_epoch(&d).as_deref(), Some("e1"));
    assert_eq!(snapshot(&d), before);
    let pending = PendingCounts::under(&c, &d).unwrap();

    let now = now_ms() as i64;
    for (epoch, on, watch, ep_out) in [
        ("e1", false, None, None),
        ("e2", true, None, Some("e2")),
        ("e1", true, Some((now - 2_000, now - 1)), None),
        ("period-w", true, Some((1_000, 2_000)), None),
        (
            "period-w",
            true,
            Some((now - 1_000, now + 86_400_000)),
            Some("period-w"),
        ),
    ] {
        write_telemetry(&d, epoch, on, watch);
        assert!(!pending.record(ADOPTION_FAILURES).unwrap());
        assert_eq!(sharing_epoch(&d).as_deref(), ep_out);
    }
    assert!(!pending.path.exists());
    write_telemetry(&d, "e1", true, None);
    assert!(pending.record(ADOPTION_FAILURES).unwrap());
}
