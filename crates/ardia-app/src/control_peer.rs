use crate::control_approvals::StoredApproval;

pub const TEST_ENV: &str = "ARDIA_TEST";
pub const DOORBELL_TEST_KEY: &str = "controlDoorbell";
pub const DOORBELL_SHOWN_IN_BACKGROUND: &str = "shown";
pub const HANDOFF_TEST_KEY: &str = "controlHandoff";
pub const HALF_HOUR_SECONDS: f64 = 30.0 * 60.0;
const NAME_LIMIT: usize = 64;
const DEVELOPER_LIMIT: usize = 80;
pub const PATH_LIMIT: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signer {
    Team(String),
    Apple,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlPeer {
    pub pid: i32,
    pub path: Option<String>,
    pub identifier: Option<String>,
    pub signer: Signer,
    pub developer: Option<String>,
    pub cdhash: Option<String>,
    pub hardened: bool,
    pub bundle_name: Option<String>,
}

impl ControlPeer {
    pub fn unknown(pid: i32) -> Self {
        Self {
            pid,
            path: None,
            identifier: None,
            signer: Signer::Other,
            developer: None,
            cdhash: None,
            hardened: false,
            bundle_name: None,
        }
    }

    pub fn acts_for_others(&self) -> bool {
        self.path.as_deref().is_some_and(acts_for_others)
            || self
                .identifier
                .as_deref()
                .and_then(|identifier| identifier.rsplit('.').next())
                .is_some_and(acts_for_others)
    }

    pub fn approval_key(&self) -> Option<String> {
        if self.acts_for_others() {
            return None;
        }
        let identifier = self.identifier.as_deref().filter(|id| !id.is_empty());
        match &self.signer {
            Signer::Team(team) => identifier.map(|id| format!("team:{team}:{id}")),
            Signer::Apple => identifier.map(|id| format!("apple:{id}")),
            Signer::Other => match (&self.path, &self.cdhash) {
                (Some(path), Some(cdhash)) => Some(format!("code:{cdhash}:{path}")),
                _ => None,
            },
        }
    }

    pub fn name(&self) -> String {
        if let Some(bundle) = self.bundle_name.as_deref().filter(|b| !b.is_empty()) {
            return plain(bundle, NAME_LIMIT);
        }
        if let Some(path) = &self.path {
            let last = path
                .rsplit('/')
                .find(|part| !part.is_empty())
                .unwrap_or(path);
            return plain(last, NAME_LIMIT);
        }
        if let Some(identifier) = &self.identifier {
            return plain(identifier, NAME_LIMIT);
        }
        "An unknown program".to_owned()
    }

    pub fn signed_by(&self) -> String {
        match &self.signer {
            Signer::Team(team) => match self.developer.as_deref().filter(|d| !d.is_empty()) {
                Some(developer) => {
                    format!("Signed by {} ({team})", plain(developer, DEVELOPER_LIMIT))
                }
                None => format!("Signed by developer team {team}"),
            },
            Signer::Apple => "Part of macOS, signed by Apple".to_owned(),
            Signer::Other => "Not signed by an identified developer".to_owned(),
        }
    }

    pub fn same_code_as(&self, other: &ControlPeer) -> bool {
        self.cdhash.is_some() && self.cdhash == other.cdhash && self.path == other.path
    }

    pub fn approval(&self, key: &str, added: f64, until: Option<f64>) -> StoredApproval {
        StoredApproval {
            key: key.to_owned(),
            name: self.name(),
            signed_by: self.signed_by(),
            path: self.path.as_deref().map(|path| plain(path, PATH_LIMIT)),
            added,
            until,
        }
    }
}

fn is_format(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{0600}'..='\u{0605}'
            | '\u{061C}'
            | '\u{06DD}'
            | '\u{070F}'
            | '\u{0890}'..='\u{0891}'
            | '\u{08E2}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{110BD}'
            | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0001}'
            | '\u{E0020}'..='\u{E007F}'
    )
}

fn is_noncharacter(c: char) -> bool {
    let code = u32::from(c);
    (0xFDD0..=0xFDEF).contains(&code) || code & 0xFFFE == 0xFFFE
}

pub fn plain(text: &str, limit: usize) -> String {
    let kept: Vec<char> = text
        .chars()
        .filter(|c| !c.is_control() && !is_format(*c) && !is_noncharacter(*c))
        .collect();
    if kept.len() > limit {
        let mut cut: String = kept[..limit.saturating_sub(1)].iter().collect();
        cut.push('…');
        cut
    } else {
        kept.into_iter().collect()
    }
}

pub fn developer_name(summary: &str) -> String {
    let mut name = summary;
    if let Some((_, after)) = name.split_once(": ") {
        name = after;
    }
    if name.ends_with(')')
        && let Some(open) = name.rfind(" (")
    {
        name = &name[..open];
    }
    name.to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Ardia,
    SameUser,
    Approved(String),
    Ask(Option<String>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    pub own_team: Option<String>,
    pub own_code: Option<ControlPeer>,
    pub own_executable: Option<String>,
    pub same_user_is_enough: bool,
    pub shown_in_background: bool,
    pub handoff_in_background: bool,
}

impl Policy {
    pub fn for_launch(scratch: bool, test: Option<&str>) -> Self {
        let me = resolve_self();
        let test_instance = scratch && !signed_for_distribution();
        let doorbell_test = test
            .filter(|_| test_instance)
            .and_then(|text| test_value(text, DOORBELL_TEST_KEY));
        Self {
            own_team: match &me.signer {
                Signer::Team(team) => Some(team.clone()),
                _ => None,
            },
            own_code: Some(me),
            own_executable: own_executable(),
            same_user_is_enough: test_instance && !doorbell_test.as_deref().is_some_and(truthy),
            shown_in_background: doorbell_test.as_deref() == Some(DOORBELL_SHOWN_IN_BACKGROUND),
            handoff_in_background: test
                .filter(|_| test_instance)
                .and_then(|text| test_value(text, HANDOFF_TEST_KEY))
                .as_deref()
                == Some(DOORBELL_SHOWN_IN_BACKGROUND),
        }
    }

    pub fn verdict(
        &self,
        peer: &ControlPeer,
        approvals: &[StoredApproval],
        now_seconds: f64,
    ) -> Verdict {
        if self.same_user_is_enough {
            return Verdict::SameUser;
        }
        if let (Some(own), Signer::Team(team)) = (&self.own_team, &peer.signer)
            && team == own
            && peer.hardened
        {
            return Verdict::Ardia;
        }
        if self
            .own_code
            .as_ref()
            .is_some_and(|me| me.same_code_as(peer))
        {
            return Verdict::Ardia;
        }
        let key = peer.approval_key();
        if let Some(key) = &key
            && approvals
                .iter()
                .any(|a| &a.key == key && a.live(now_seconds))
        {
            return Verdict::Approved(key.clone());
        }
        Verdict::Ask(key)
    }
}

pub fn truthy(value: &str) -> bool {
    !matches!(value, "0" | "off" | "false")
}

pub fn test_value(text: &str, wanted: &str) -> Option<String> {
    text.split(',').find_map(|piece| {
        let (key, value) = match piece.split_once('=') {
            Some((key, value)) => (key.trim(), value.trim()),
            None => (piece.trim(), "1"),
        };
        (key == wanted).then(|| value.to_owned())
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerToken(pub [u32; 8]);

impl PeerToken {
    pub fn pid(&self) -> i32 {
        self.0[5] as i32
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn belongs_to_current_user(&self) -> bool {
        self.0[1] == unsafe { libc::geteuid() }
    }

    pub fn process(&self) -> String {
        format!("{}:{}", self.0[5], self.0[7])
    }
}

#[cfg(target_os = "macos")]
pub use mac::{alive, peer_token, resolve, resolve_self, signed_for_distribution};

#[cfg(target_os = "linux")]
pub use linux::{alive, peer_token, resolve, resolve_self};

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn alive(_: &PeerToken) -> bool {
    false
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn resolve(token: &PeerToken) -> ControlPeer {
    ControlPeer::unknown(token.pid())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn resolve_self() -> ControlPeer {
    ControlPeer::unknown(std::process::id() as i32)
}

pub const BROWSER_EXECUTABLES: &[&str] = &["ardia", "chrome"];

#[cfg(target_os = "linux")]
static OWN_EXECUTABLE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

#[cfg(target_os = "linux")]
pub fn remember_own_executable() {
    own_executable();
}

#[cfg(target_os = "linux")]
fn own_executable() -> Option<String> {
    OWN_EXECUTABLE
        .get_or_init(|| {
            std::fs::read_link("/proc/self/exe")
                .ok()?
                .into_os_string()
                .into_string()
                .ok()
        })
        .clone()
}

#[cfg(not(target_os = "linux"))]
fn own_executable() -> Option<String> {
    None
}

#[cfg(target_os = "linux")]
pub fn launched_from_own_install(own_executable: &str, peer: &str) -> bool {
    let own = std::path::Path::new(
        own_executable
            .strip_suffix(" (deleted)")
            .unwrap_or(own_executable),
    );
    let peer = std::path::Path::new(peer);
    if !own.is_absolute() || !peer.is_absolute() {
        return false;
    }
    peer == own
        || (peer.parent() == own.parent()
            && peer
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| BROWSER_EXECUTABLES.contains(&name)))
}

pub fn start_time_in_stat(stat: &str) -> Option<u64> {
    let after_name = &stat[stat.rfind(')')? + 1..];
    after_name.split_whitespace().nth(19)?.parse().ok()
}

pub fn token_for(uid: u32, gid: u32, pid: i32, started: u64) -> Option<PeerToken> {
    (pid > 0).then_some(PeerToken([
        0,
        uid,
        gid,
        0,
        0,
        pid as u32,
        (started >> 32) as u32,
        started as u32,
    ]))
}

pub fn started_of(token: &PeerToken) -> u64 {
    (u64::from(token.0[6]) << 32) | u64::from(token.0[7])
}

#[cfg(target_os = "linux")]
const EXECUTABLE_HASH_LIMIT: u64 = 512 * 1024 * 1024;

const SHELLS: &[&str] = &[
    "sh", "ash", "bash", "dash", "zsh", "ksh", "mksh", "fish", "tcsh", "csh", "busybox", "toybox",
    "env",
];

const INTERPRETERS: &[&str] = &[
    "python",
    "pypy",
    "node",
    "nodejs",
    "bun",
    "deno",
    "perl",
    "ruby",
    "jruby",
    "php",
    "php-cgi",
    "php-fpm",
    "lua",
    "luajit",
    "tclsh",
    "wish",
    "expect",
    "java",
    "mono",
    "dotnet",
    "pwsh",
    "rscript",
    "julia",
    "qjs",
    "gjs",
    "guile",
    "racket",
    "escript",
    "erl",
    "elixir",
    "osascript",
    "swift",
    "swift-frontend",
];

const CODE_HOSTS: &[&str] = &[
    "valgrind",
    "gdb",
    "gdb-multiarch",
    "lldb",
    "electron",
    "box64",
    "box86",
    "fex",
    "fexinterpreter",
    "fexloader",
    "fexbash",
    "rosetta",
    "wine",
    "wine-preloader",
    "wine64-preloader",
];

const RELAYS: &[&str] = &[
    "socat",
    "nc",
    "ncat",
    "netcat",
    "websocat",
    "curl",
    "ssh",
    "sshd",
    "sshd-session",
    "sshd-auth",
    "dropbear",
    "dbclient",
    "systemd-socket-proxyd",
];

const LOADER_AND_EMULATOR_PREFIXES: &[&str] = &["ld-", "ld.so", "qemu-"];

const ABI_LETTERS: &[char] = &['t', 'd', 'm', 'u'];

fn is_version_suffix(rest: &str) -> bool {
    let rest = rest.strip_suffix("-dbg").unwrap_or(rest);
    if rest.is_empty() {
        return true;
    }
    let numbered = rest.strip_prefix(['-', '_']).unwrap_or(rest);
    let unsuffixed = numbered.trim_end_matches(ABI_LETTERS);
    numbered.len() - unsuffixed.len() <= 2
        && unsuffixed.starts_with(|c: char| c.is_ascii_digit())
        && unsuffixed.ends_with(|c: char| c.is_ascii_digit())
        && unsuffixed
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '-' | '_'))
}

pub fn acts_for_others(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    if LOADER_AND_EMULATOR_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
    {
        return true;
    }
    let stem = name.split('.').next().unwrap_or(&name);
    [SHELLS, INTERPRETERS, CODE_HOSTS, RELAYS]
        .iter()
        .flat_map(|names| names.iter())
        .any(|root| stem.strip_prefix(root).is_some_and(is_version_suffix))
}

#[cfg(target_os = "linux")]
mod linux {
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use sha2::{Digest, Sha256};

    use super::{
        ControlPeer, EXECUTABLE_HASH_LIMIT, PeerToken, start_time_in_stat, started_of, token_for,
    };

    const UNHASHED_PEERS: &str = "control_linux_peer_unhashed";
    const READ_CHUNK: usize = 64 * 1024;

    pub(super) fn start_time(pid: i32) -> Option<u64> {
        let stat = crate::posix::read_lossy(format!("/proc/{pid}/stat"))?;
        start_time_in_stat(&stat)
    }

    pub fn peer_token(fd: std::os::fd::RawFd) -> Option<PeerToken> {
        let mut credentials = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        let got = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut credentials as *mut libc::ucred).cast(),
                &mut length,
            )
        };
        if got != 0 || length as usize != std::mem::size_of::<libc::ucred>() {
            ardia_telemetry::counts::count("cli_socket_peer_lookup_failures");
            return None;
        }
        let started = start_time(credentials.pid)?;
        token_for(credentials.uid, credentials.gid, credentials.pid, started)
    }

    pub fn alive(token: &PeerToken) -> bool {
        start_time(token.pid()).is_some_and(|started| started == started_of(token))
    }

    fn named_path(link: &str) -> Option<String> {
        std::fs::read_link(link)
            .ok()
            .and_then(|path| path.to_str().map(str::to_owned))
            .filter(|path| path.starts_with('/') && !path.ends_with(" (deleted)"))
    }

    #[derive(PartialEq, Eq)]
    struct FileVersion {
        device: u64,
        inode: u64,
        size: u64,
        modified: (i64, i64),
        changed: (i64, i64),
    }

    impl FileVersion {
        fn of(meta: &std::fs::Metadata) -> Self {
            Self {
                device: meta.dev(),
                inode: meta.ino(),
                size: meta.size(),
                modified: (meta.mtime(), meta.mtime_nsec()),
                changed: (meta.ctime(), meta.ctime_nsec()),
            }
        }
    }

    pub(super) fn executable_digest(file: &mut std::fs::File, limit: u64) -> Option<String> {
        let before = file.metadata().ok()?;
        if !before.file_type().is_file() || before.nlink() == 0 || before.len() > limit {
            return None;
        }
        let mut hasher = Sha256::new();
        let mut chunk = vec![0u8; READ_CHUNK];
        let mut read = 0u64;
        loop {
            let got = match file.read(&mut chunk) {
                Ok(0) => break,
                Ok(got) => got,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return None,
            };
            read += got as u64;
            if read > before.len() {
                return None;
            }
            hasher.update(&chunk[..got]);
        }
        let after = file.metadata().ok()?;
        (read == before.len()
            && after.nlink() > 0
            && FileVersion::of(&after) == FileVersion::of(&before))
        .then(|| format!("{:x}", hasher.finalize()))
    }

    fn same_file(running: &std::fs::File, path: &str) -> bool {
        match (running.metadata(), std::fs::metadata(path)) {
            (Ok(running), Ok(named)) => {
                running.dev() == named.dev() && running.ino() == named.ino()
            }
            _ => false,
        }
    }

    fn keyed_by_its_file(path: &str) -> bool {
        !super::acts_for_others(path)
            && !super::own_executable()
                .is_some_and(|own| super::launched_from_own_install(&own, path))
    }

    const RUNNER_FOLDERS: &[&str] = &[
        "/usr/local/sbin",
        "/usr/local/bin",
        "/usr/sbin",
        "/usr/bin",
        "/sbin",
        "/bin",
    ];

    fn runner_folders() -> Vec<std::path::PathBuf> {
        let searched = std::env::var_os("PATH")
            .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
            .unwrap_or_default();
        let mut folders: Vec<std::path::PathBuf> = Vec::new();
        for folder in RUNNER_FOLDERS
            .iter()
            .map(std::path::PathBuf::from)
            .chain(searched)
            .filter(|folder| folder.is_absolute())
            .filter_map(|folder| std::fs::canonicalize(folder).ok())
        {
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        folders
    }

    struct RunningFile {
        device: u64,
        inode: u64,
        size: u64,
    }

    impl RunningFile {
        fn of(meta: &std::fs::Metadata) -> Self {
            Self {
                device: meta.dev(),
                inode: meta.ino(),
                size: meta.len(),
            }
        }
    }

    pub(super) fn copies_a_runner(
        folders: &[std::path::PathBuf],
        running: &std::fs::Metadata,
        digest: &str,
    ) -> bool {
        let running = RunningFile::of(running);
        folders.iter().any(|folder| {
            let Ok(entries) = std::fs::read_dir(folder) else {
                return false;
            };
            entries.flatten().any(|entry| {
                let path = entry.path();
                let Some(candidate) = path
                    .to_str()
                    .filter(|candidate| super::acts_for_others(candidate))
                else {
                    return false;
                };
                let Ok(runner) = std::fs::metadata(candidate) else {
                    return false;
                };
                if !runner.is_file() || runner.len() != running.size {
                    return false;
                }
                (runner.dev(), runner.ino()) == (running.device, running.inode)
                    || std::fs::File::open(candidate)
                        .ok()
                        .and_then(|mut file| executable_digest(&mut file, EXECUTABLE_HASH_LIMIT))
                        .is_some_and(|runner| runner == digest)
            })
        })
    }

    static RUNNER_SCANS: AtomicUsize = AtomicUsize::new(0);
    const RUNNER_SCAN_LIMIT: usize = 16;
    const RUNNER_SCAN_DEADLINE: Duration = Duration::from_secs(2);

    struct ScanSlot(&'static AtomicUsize);

    impl Drop for ScanSlot {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::AcqRel);
        }
    }

    pub(super) fn within<T: Send + 'static>(
        running: &'static AtomicUsize,
        limit: usize,
        deadline: Duration,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let taken = running.fetch_add(1, Ordering::AcqRel);
        let slot = ScanSlot(running);
        if taken >= limit {
            return None;
        }
        let (sender, finished) = std::sync::mpsc::sync_channel(1);
        let carried = crate::counted::carried();
        std::thread::Builder::new()
            .name("ardia-runner-scan".into())
            .spawn(move || {
                let _counting = carried.enter();
                let found = work();
                drop(slot);
                let _ = sender.send(found);
            })
            .ok()?;
        finished.recv_timeout(deadline).ok()
    }

    fn copies_a_runner_in_time(running: &std::fs::Metadata, digest: &str) -> Option<bool> {
        let running = running.clone();
        let digest = digest.to_owned();
        within(
            &RUNNER_SCANS,
            RUNNER_SCAN_LIMIT,
            RUNNER_SCAN_DEADLINE,
            move || copies_a_runner(&runner_folders(), &running, &digest),
        )
    }

    pub(super) type RunnerCheck = dyn Fn(&std::fs::Metadata, &str) -> Option<bool>;

    #[derive(Debug, PartialEq, Eq)]
    enum Identity {
        Hashed(String),
        NeverRemembered,
        Unverified,
    }

    fn fingerprint(link: &str, path: &str, runner_check: &RunnerCheck) -> Identity {
        let Ok(mut running) = std::fs::File::open(link) else {
            return Identity::Unverified;
        };
        let Some(digest) = executable_digest(&mut running, EXECUTABLE_HASH_LIMIT) else {
            return Identity::Unverified;
        };
        if named_path(link).as_deref() != Some(path) || !same_file(&running, path) {
            return Identity::Unverified;
        }
        let Ok(meta) = running.metadata() else {
            return Identity::Unverified;
        };
        match runner_check(&meta, &digest) {
            Some(false) => Identity::Hashed(digest),
            Some(true) => Identity::NeverRemembered,
            None => Identity::Unverified,
        }
    }

    pub fn resolve(token: &PeerToken) -> ControlPeer {
        resolve_checking(token, &copies_a_runner_in_time)
    }

    pub(super) fn resolve_checking(token: &PeerToken, runner_check: &RunnerCheck) -> ControlPeer {
        let pid = token.pid();
        let link = format!("/proc/{pid}/exe");
        let path = named_path(&link);
        let identity = match path.as_deref() {
            None => Identity::Unverified,
            Some(path) if !keyed_by_its_file(path) => Identity::NeverRemembered,
            Some(path) => fingerprint(&link, path, runner_check),
        };
        if !alive(token) {
            return ControlPeer::unknown(pid);
        }
        let cdhash = match identity {
            Identity::Hashed(digest) => Some(digest),
            Identity::NeverRemembered => None,
            Identity::Unverified => {
                ardia_telemetry::counts::count(UNHASHED_PEERS);
                None
            }
        };
        ControlPeer {
            path,
            cdhash,
            ..ControlPeer::unknown(pid)
        }
    }

    pub fn resolve_self() -> ControlPeer {
        ControlPeer {
            path: named_path("/proc/self/exe"),
            ..ControlPeer::unknown(std::process::id() as i32)
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn signed_for_distribution() -> bool {
    false
}

#[cfg(target_os = "macos")]
mod mac {
    mod own_code;

    use std::ffi::c_void;

    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_foundation::{NSData, NSNumber, NSString, NSURL};

    use super::{ControlPeer, PeerToken, Signer, developer_name};
    pub use own_code::{resolve_self, signed_for_distribution};

    type OSStatus = i32;
    type CFTypeRef = *const c_void;

    const SOL_LOCAL: libc::c_int = 0;
    const LOCAL_PEERTOKEN: libc::c_int = 6;
    const SIGNING_INFORMATION: u32 = 1 << 1;
    const DYNAMIC_INFORMATION: u32 = 1 << 3;
    const CODE_SIGNING_RUNTIME: u32 = 0x10000;

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        static kSecGuestAttributeAudit: CFTypeRef;
        static kSecCodeInfoMainExecutable: CFTypeRef;
        static kSecCodeInfoIdentifier: CFTypeRef;
        static kSecCodeInfoUnique: CFTypeRef;
        static kSecCodeInfoFlags: CFTypeRef;
        static kSecCodeInfoTeamIdentifier: CFTypeRef;
        static kSecCodeInfoPList: CFTypeRef;
        static kSecCodeInfoCertificates: CFTypeRef;
        fn SecCodeCopyGuestWithAttributes(
            host: CFTypeRef,
            attributes: CFTypeRef,
            flags: u32,
            guest: *mut CFTypeRef,
        ) -> OSStatus;
        fn SecCodeCopySelf(flags: u32, code: *mut CFTypeRef) -> OSStatus;
        fn SecCodeCopyStaticCode(code: CFTypeRef, flags: u32, out: *mut CFTypeRef) -> OSStatus;
        fn SecCodeCopySigningInformation(
            code: CFTypeRef,
            flags: u32,
            information: *mut CFTypeRef,
        ) -> OSStatus;
        fn SecCodeCopyPath(code: CFTypeRef, flags: u32, path: *mut CFTypeRef) -> OSStatus;
        fn SecRequirementCreateWithString(
            text: CFTypeRef,
            flags: u32,
            requirement: *mut CFTypeRef,
        ) -> OSStatus;
        fn SecCodeCheckValidity(code: CFTypeRef, flags: u32, requirement: CFTypeRef) -> OSStatus;
        fn SecCertificateCopySubjectSummary(certificate: CFTypeRef) -> CFTypeRef;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(object: CFTypeRef);
    }

    struct Owned(CFTypeRef);

    impl Owned {
        fn take(status: OSStatus, object: CFTypeRef) -> Option<Self> {
            if status == 0 && !object.is_null() {
                return Some(Self(object));
            }
            ardia_telemetry::counts::count("cli_socket_peer_lookup_failures");
            None
        }
    }

    #[cfg(test)]
    static NULL_RELEASES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    impl Drop for Owned {
        fn drop(&mut self) {
            if self.0.is_null() {
                #[cfg(test)]
                NULL_RELEASES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                return;
            }
            unsafe { CFRelease(self.0) };
        }
    }

    #[cfg(test)]
    #[test]
    fn a_failed_lookup_with_a_null_pointer_is_an_unknown_peer_and_releases_nothing() {
        use std::sync::atomic::Ordering;
        let before = NULL_RELEASES.load(Ordering::Relaxed);
        assert!(Owned::take(-67_068, std::ptr::null()).is_none());
        assert!(Owned::take(0, std::ptr::null()).is_none());
        assert_eq!(
            NULL_RELEASES.load(Ordering::Relaxed),
            before,
            "no wrapper is ever made for a null pointer"
        );
        let unknown = super::ControlPeer::unknown(42);
        assert_eq!(unknown.name(), "An unknown program");
    }

    pub fn peer_token(fd: std::os::fd::RawFd) -> Option<PeerToken> {
        let mut token = [0u32; 8];
        let mut length = std::mem::size_of_val(&token) as libc::socklen_t;
        let got = unsafe {
            libc::getsockopt(
                fd,
                SOL_LOCAL,
                LOCAL_PEERTOKEN,
                token.as_mut_ptr().cast(),
                &mut length,
            )
        };
        (got == 0 && length as usize == std::mem::size_of_val(&token)).then_some(PeerToken(token))
    }

    fn guest(token: &PeerToken) -> Option<Owned> {
        let bytes: Vec<u8> = token.0.iter().flat_map(|v| v.to_ne_bytes()).collect();
        let data = NSData::with_bytes(&bytes);
        let attributes: Retained<AnyObject> = unsafe {
            let key = kSecGuestAttributeAudit as *const AnyObject;
            msg_send![objc2::class!(NSDictionary), dictionaryWithObject: &*data, forKey: key]
        };
        let mut code: CFTypeRef = std::ptr::null();
        let status = unsafe {
            SecCodeCopyGuestWithAttributes(
                std::ptr::null(),
                Retained::as_ptr(&attributes).cast(),
                0,
                &mut code,
            )
        };
        Owned::take(status, code)
    }

    pub fn alive(token: &PeerToken) -> bool {
        guest(token).is_some()
    }

    pub fn resolve(token: &PeerToken) -> ControlPeer {
        match guest(token) {
            Some(code) => resolve_code(&code, token.pid()),
            None => ControlPeer::unknown(token.pid()),
        }
    }

    fn requirement(text: &str) -> Option<Owned> {
        let text = NSString::from_str(text);
        let mut requirement: CFTypeRef = std::ptr::null();
        let status = unsafe {
            SecRequirementCreateWithString(Retained::as_ptr(&text).cast(), 0, &mut requirement)
        };
        Owned::take(status, requirement)
    }

    fn satisfies(code: &Owned, text: &str) -> bool {
        requirement(text).is_some_and(|req| unsafe { SecCodeCheckValidity(code.0, 0, req.0) == 0 })
    }

    fn value(dict: &AnyObject, key: CFTypeRef) -> Option<&AnyObject> {
        unsafe {
            let found: *mut AnyObject = msg_send![dict, objectForKey: key as *const AnyObject];
            found.as_ref()
        }
    }

    fn text_value(dict: &AnyObject, key: CFTypeRef) -> Option<String> {
        value(dict, key)?
            .downcast_ref::<NSString>()
            .map(|s| s.to_string())
    }

    fn named(dict: &AnyObject, key: &str) -> Option<String> {
        let key = NSString::from_str(key);
        text_value(dict, Retained::as_ptr(&key).cast())
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn static_path(code: &Owned) -> Option<String> {
        let mut url: CFTypeRef = std::ptr::null();
        let status = unsafe { SecCodeCopyPath(code.0, 0, &mut url) };
        let url = Owned::take(status, url)?;
        let url = unsafe { &*(url.0 as *const NSURL) };
        url.path().map(|p| p.to_string())
    }

    fn resolve_code(code: &Owned, pid: i32) -> ControlPeer {
        let mut fixed: CFTypeRef = std::ptr::null();
        let status = unsafe { SecCodeCopyStaticCode(code.0, 0, &mut fixed) };
        let Some(fixed) = Owned::take(status, fixed) else {
            return ControlPeer::unknown(pid);
        };
        let mut info: CFTypeRef = std::ptr::null();
        let status = unsafe {
            SecCodeCopySigningInformation(
                fixed.0,
                SIGNING_INFORMATION | DYNAMIC_INFORMATION,
                &mut info,
            )
        };
        let info = Owned::take(status, info);
        let dict = info
            .as_ref()
            .and_then(|info| unsafe { (info.0 as *const AnyObject).as_ref() });
        let path = dict
            .and_then(|d| value(d, unsafe { kSecCodeInfoMainExecutable }))
            .and_then(|v| v.downcast_ref::<NSURL>())
            .and_then(|url| url.path())
            .map(|p| p.to_string())
            .or_else(|| static_path(&fixed));
        let identifier = dict.and_then(|d| text_value(d, unsafe { kSecCodeInfoIdentifier }));
        let declared_hash = dict
            .and_then(|d| value(d, unsafe { kSecCodeInfoUnique }))
            .and_then(|v| v.downcast_ref::<NSData>())
            .map(|data| hex(&data.to_vec()));
        let flags = dict
            .and_then(|d| value(d, unsafe { kSecCodeInfoFlags }))
            .and_then(|v| v.downcast_ref::<NSNumber>())
            .map_or(0, |n| n.as_u32());
        let team = dict.and_then(|d| text_value(d, unsafe { kSecCodeInfoTeamIdentifier }));
        let plist = dict.and_then(|d| value(d, unsafe { kSecCodeInfoPList }));
        let bundle_name = path
            .as_deref()
            .filter(|p| p.contains(".app/Contents/MacOS/"))
            .and(plist)
            .and_then(|plist| {
                named(plist, "CFBundleDisplayName").or_else(|| named(plist, "CFBundleName"))
            });
        let signer = match team.as_deref().filter(|t| !t.is_empty()) {
            Some(team)
                if satisfies(
                    code,
                    &format!("anchor apple generic and certificate leaf[subject.OU] = \"{team}\""),
                ) =>
            {
                Signer::Team(team.to_owned())
            }
            _ if satisfies(code, "anchor apple") => Signer::Apple,
            _ => Signer::Other,
        };
        let cdhash = declared_hash.filter(|hash| satisfies(code, &format!("cdhash H\"{hash}\"")));
        let developer = match signer {
            Signer::Team(_) => dict
                .and_then(|d| value(d, unsafe { kSecCodeInfoCertificates }))
                .and_then(|list| unsafe {
                    let first: *mut AnyObject = msg_send![list, firstObject];
                    first.as_ref()
                })
                .and_then(|leaf| unsafe {
                    let summary =
                        SecCertificateCopySubjectSummary((leaf as *const AnyObject).cast());
                    Retained::from_raw(summary as *mut NSString)
                })
                .map(|summary| developer_name(&summary.to_string())),
            _ => None,
        };
        ControlPeer {
            pid,
            path,
            identifier,
            signer,
            developer,
            cdhash,
            hardened: flags & CODE_SIGNING_RUNTIME != 0,
            bundle_name,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "linux")]
    fn the_install_folder_is_the_one_the_app_started_from_not_where_an_update_moved_it() {
        remember_own_executable();
        let started = own_executable().expect("own executable");
        assert_eq!(
            Policy::for_launch(false, None).own_executable.as_deref(),
            Some(started.as_str())
        );
        assert!(!launched_from_own_install(
            "/usr/lib/ardia.old-4242/ardia (deleted)",
            "/usr/lib/ardia/ardia"
        ));
        assert!(launched_from_own_install(
            "/usr/lib/ardia/ardia",
            "/usr/lib/ardia/ardia"
        ));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_launch_from_the_browsers_own_install_folder_is_its_own_code_across_an_update() {
        let ours = [
            ("/usr/lib/ardia/chrome (deleted)", "/usr/lib/ardia/ardia"),
            ("/usr/lib/ardia/chrome (deleted)", "/usr/lib/ardia/chrome"),
            ("/usr/lib/ardia/chrome", "/usr/lib/ardia/ardia"),
            ("/usr/lib/ardia/ardia (deleted)", "/usr/lib/ardia/ardia"),
            ("/opt/ardia/lib/ardia/ardia", "/opt/ardia/lib/ardia/chrome"),
            (
                "/home/a/build/ardia_app-1f2e",
                "/home/a/build/ardia_app-1f2e",
            ),
        ];
        for (own, peer) in ours {
            assert!(launched_from_own_install(own, peer), "{own} {peer}");
        }
        let strangers = [
            ("/usr/lib/ardia/ardia", "/usr/lib/ardia/chrome-sandbox"),
            (
                "/usr/lib/ardia/ardia",
                "/usr/lib/ardia/chrome_crashpad_handler",
            ),
            ("/usr/lib/ardia/ardia", "/usr/lib/chromium/chrome"),
            ("/usr/lib/ardia/ardia", "/tmp/ardia"),
            ("/usr/lib/ardia/ardia", "/usr/lib/ardia/sub/ardia"),
            ("/usr/lib/ardia/ardia", "ardia"),
            ("ardia (deleted)", "ardia"),
            (
                "/home/a/build/ardia_app-1f2e",
                "/home/a/build/ardia_app-9c8d",
            ),
        ];
        for (own, peer) in strangers {
            assert!(!launched_from_own_install(own, peer), "{own} {peer}");
        }
    }

    #[test]
    fn a_linux_peer_token_carries_its_start_time_so_a_reused_pid_isnt_the_same_peer() {
        let stat =
            "1234 (odd ) name (x)) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 987654321 99";
        assert_eq!(start_time_in_stat(stat), Some(987_654_321));
        assert_eq!(start_time_in_stat("1234 no parens"), None);
        assert_eq!(start_time_in_stat("1 (a) S 1"), None);
        let token = token_for(1000, 1000, 1234, 0x1_0000_0002).unwrap();
        assert_eq!(token.pid(), 1234);
        assert_eq!(started_of(&token), 0x1_0000_0002);
        assert_ne!(token, token_for(1000, 1000, 1234, 3).unwrap());
        assert_eq!(token_for(1000, 1000, 0, 1), None);
        assert_eq!(token_for(1000, 1000, -1, 1), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_names_its_own_executable_by_path_without_reading_it() {
        let me = resolve_self();
        assert_eq!(me.pid, std::process::id() as i32);
        assert_eq!(
            me.path.as_deref(),
            std::env::current_exe()
                .ok()
                .as_deref()
                .and_then(|p| p.to_str())
        );
        assert_eq!(me.cdhash, None);
        assert_eq!(me.approval_key(), None);
        let (one, two) = std::os::unix::net::UnixStream::pair().unwrap();
        use std::os::fd::AsRawFd;
        let token = peer_token(one.as_raw_fd()).expect("SO_PEERCRED answers");
        assert_eq!(token.pid(), std::process::id() as i32);
        assert!(alive(&token));
        let connected = resolve(&token);
        assert_eq!(connected.path, me.path);
        assert_eq!(
            connected.cdhash, None,
            "the app's own install is never hashed"
        );
        let policy = Policy {
            own_code: Some(me),
            ..Policy::default()
        };
        assert_eq!(policy.verdict(&connected, &[], 0.0), Verdict::Ask(None));
        drop(two);
    }

    #[cfg(target_os = "linux")]
    pub(crate) mod programs {
        use std::path::{Path, PathBuf};
        use std::process::{Child, Command};
        use std::time::{Duration, Instant};

        use sha2::{Digest, Sha256};

        use super::super::{PeerToken, linux, token_for};

        pub(crate) struct Program {
            child: Child,
            pub(crate) token: PeerToken,
        }

        impl Drop for Program {
            fn drop(&mut self) {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }

        fn system_sleep() -> &'static str {
            ["/usr/bin/sleep", "/bin/sleep"]
                .into_iter()
                .find(|path| Path::new(path).is_file())
                .expect("a sleep binary")
        }

        fn shell(script: &str, source: &str, path: &Path) {
            let status = Command::new("sh")
                .arg("-c")
                .arg(script)
                .arg("sh")
                .arg(source)
                .arg(path)
                .status()
                .expect("sh");
            assert!(status.success(), "{script}");
        }

        pub(crate) fn install(folder: &Path) -> PathBuf {
            install_as(folder, "sleep")
        }

        pub(crate) fn install_as(folder: &Path, name: &str) -> PathBuf {
            copy_as(system_sleep(), folder, name)
        }

        pub(crate) fn copy_as(source: &str, folder: &Path, name: &str) -> PathBuf {
            std::fs::create_dir_all(folder).expect("folder");
            let path = folder.join(name);
            shell(r#"cp "$1" "$2" && chmod 755 "$2""#, source, &path);
            std::fs::canonicalize(path).expect("canonical")
        }

        pub(crate) fn change(path: &Path) {
            shell(r#"printf '\n' >> "$2""#, system_sleep(), path);
        }

        pub(crate) fn hash_of(path: &Path) -> String {
            format!("{:x}", Sha256::digest(std::fs::read(path).expect("read")))
        }

        pub(crate) fn run_script(interpreter: &Path, script: &Path) -> Program {
            let child = Command::new(interpreter)
                .arg(script)
                .stdin(std::process::Stdio::piped())
                .spawn()
                .expect("spawn");
            program(child)
        }

        fn wait_until_it_runs_its_own_program(pid: i32) {
            let link = format!("/proc/{pid}/exe");
            let ours = std::fs::read_link("/proc/self/exe").expect("this program");
            let deadline = Instant::now() + Duration::from_secs(30);
            while std::fs::read_link(&link).is_ok_and(|shown| shown == ours) {
                assert!(
                    Instant::now() < deadline,
                    "process {pid} never replaced the test's own program"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        fn program(child: Child) -> Program {
            let pid = child.id() as i32;
            wait_until_it_runs_its_own_program(pid);
            let started = linux::start_time(pid).expect("start time");
            let token = token_for(
                unsafe { libc::geteuid() },
                unsafe { libc::getegid() },
                pid,
                started,
            )
            .expect("token");
            Program { child, token }
        }

        pub(crate) fn run(path: &Path) -> Program {
            use std::os::unix::process::CommandExt;
            let child = Command::new(path)
                .arg0("sleep")
                .arg("60")
                .spawn()
                .expect("spawn");
            program(child)
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_linux_program_is_keyed_by_the_hash_of_the_file_it_runs() {
        let dir = tempfile::tempdir().expect("dir");
        let path = programs::install(dir.path());
        let program = programs::run(&path);
        let peer = resolve(&program.token);
        let hash = programs::hash_of(&path);
        let shown = path.to_str().expect("utf-8").to_owned();
        assert_eq!(peer.path.as_deref(), Some(shown.as_str()));
        assert_eq!(peer.cdhash.as_deref(), Some(hash.as_str()));
        assert_eq!(hash.len(), 64);
        let key = format!("code:{hash}:{shown}");
        assert_eq!(peer.approval_key().as_deref(), Some(key.as_str()));
        assert_eq!(
            resolve(&program.token),
            peer,
            "the same file gives the same key"
        );
        assert_eq!(
            Policy::default().verdict(&peer, &[stored(&key, None)], 0.0),
            Verdict::Approved(key)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_changed_linux_program_is_not_let_in_by_the_old_programs_approval() {
        let dir = tempfile::tempdir().expect("dir");
        let path = programs::install(dir.path());
        let first = programs::run(&path);
        let old = resolve(&first.token).approval_key().expect("a key");
        drop(first);
        programs::change(&path);
        let second = programs::run(&path);
        let changed = resolve(&second.token);
        let new = changed.approval_key().expect("a key");
        assert_ne!(new, old);
        assert_eq!(
            Policy::default().verdict(&changed, &[stored(&old, None)], 0.0),
            Verdict::Ask(Some(new))
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_linux_program_whose_file_is_gone_or_replaced_can_only_be_allowed_once() {
        let dir = tempfile::tempdir().expect("dir");
        let deleted = programs::install(&dir.path().join("deleted"));
        let running = programs::run(&deleted);
        std::fs::remove_file(&deleted).expect("remove");
        let peer = resolve(&running.token);
        assert_eq!((peer.path.as_deref(), peer.cdhash.as_deref()), (None, None));
        assert_eq!(peer.approval_key(), None);
        let replaced = programs::install(&dir.path().join("replaced"));
        let running = programs::run(&replaced);
        let other = programs::install(&dir.path().join("other"));
        programs::change(&other);
        std::fs::rename(&other, &replaced).expect("rename");
        let peer = resolve(&running.token);
        assert_eq!(peer.cdhash, None);
        assert_eq!(peer.approval_key(), None);
    }

    #[test]
    fn a_program_that_acts_for_others_is_named_whatever_its_version_suffix_or_case() {
        for path in [
            "/usr/bin/python3.12",
            "/usr/bin/python3",
            "/usr/bin/node",
            "/usr/bin/bun",
            "/usr/bin/perl5.38.2",
            "/usr/bin/bash",
            "/usr/bin/java",
            "/lib64/ld-linux-x86-64.so.2",
            "/lib/ld-musl-x86_64.so.1",
            "/usr/bin/qemu-aarch64",
            "/usr/bin/python3.13t",
            "/usr/bin/python3t",
            "/usr/bin/python3.13td",
            "/usr/bin/python3.12m",
            "/usr/bin/python3.12-dbg",
            "/usr/bin/pypy3.10",
            "/bin/ash",
            "/usr/bin/ruby3.3",
            "/usr/bin/php-cgi8.3",
            "/usr/bin/zsh-5.9",
            "/usr/bin/lua5.4",
            "/usr/bin/node20",
            "/usr/bin/gdb",
            "/usr/bin/gdb-multiarch",
            "/usr/bin/lldb",
            "/usr/bin/lldb-18",
            "/usr/lib/llvm-18/bin/lldb",
            "/usr/bin/socat",
            "/usr/bin/socat1",
            "/bin/nc",
            "/bin/nc.openbsd",
            "/bin/nc.traditional",
            "/usr/bin/nc6",
            "/usr/bin/ncat",
            "/usr/bin/netcat",
            "/usr/local/bin/websocat",
            "/usr/bin/curl",
            "/usr/bin/ssh",
            "/usr/sbin/sshd",
            "/usr/lib/openssh/sshd-session",
            "/usr/libexec/sshd-session",
            "/usr/lib/openssh/sshd-auth",
            "/usr/sbin/dropbear",
            "/usr/bin/dbclient",
            "/usr/lib/systemd/systemd-socket-proxyd",
            "/opt/app/electron",
            "/Applications/Electron.app/Contents/MacOS/Electron",
            "/usr/bin/toybox",
            "/bin/busybox",
            "/usr/local/bin/box64",
            "/usr/local/bin/box86",
            "/usr/bin/FEXInterpreter",
            "/usr/bin/FEXLoader",
            "/usr/bin/FEX",
            "/usr/bin/FEXBash",
            "/mnt/rosetta/rosetta",
            "/usr/bin/wine",
            "/usr/bin/wine64",
            "/usr/lib/wine/wine64-preloader",
            "/usr/lib/wine/wine-preloader",
            "/usr/bin/mono",
            "/usr/bin/dotnet",
            "/usr/bin/expect",
            "/usr/bin/osascript",
            "/usr/bin/swift-frontend",
            "/usr/bin/BASH",
            "/usr/bin/SoCat",
            "/Library/Frameworks/Python.framework/Versions/3.12/Resources/Python.app/Contents/MacOS/Python",
            "/usr/local/bin/box64-dbg",
            "/usr/local/bin/box64-1.0",
            "/usr/local/bin/box64_2",
            "/usr/local/bin/box86-dbg",
            "/usr/local/bin/box86-0.3.8",
            "/usr/lib/wine/wine64-1.0",
            "/usr/lib/wine/wine64-preloader-dbg",
            "/usr/bin/FEXInterpreter-2503",
            "/usr/bin/socat-dbg",
            "/usr/bin/python3-dbg",
            "/usr/bin/python3_12",
        ] {
            assert!(acts_for_others(path), "{path}");
        }
        for path in [
            "/home/a/.local/share/ardia/cli/bin/ardia-core",
            "/usr/bin/sleep",
            "/usr/local/bin/agent",
            "/usr/bin/ldconfig",
            "/usr/bin/shellcheck",
            "/opt/nodetool",
            "/usr/bin/mutt",
            "/usr/bin/umount",
            "/usr/bin/x264",
            "/usr/bin/bashd",
            "/usr/bin/ssh-agent",
            "/usr/bin/ssh-keygen",
            "/usr/bin/ncdu",
            "/usr/bin/curl-config",
            "/usr/bin/box",
            "/usr/bin/boxes",
            "/usr/bin/fexpr",
            "/usr/bin/wineserver",
            "/usr/bin/electron-builder",
            "/usr/bin/swiftlint",
            "/usr/local/bin/socatx",
            "/Applications/Claude.app/Contents/MacOS/Claude",
            "/usr/bin/box-dbg",
            "/usr/bin/box-1.0",
            "/usr/bin/box2",
            "/usr/bin/box64x",
            "/usr/bin/nc-",
            "/usr/bin/python3x",
            "/usr/bin/python3tdm",
            "/usr/bin/wine64-preloaderx",
        ] {
            assert!(!acts_for_others(path), "{path}");
        }
    }

    fn signed(signer: Signer, path: &str, identifier: &str) -> ControlPeer {
        ControlPeer {
            path: Some(path.into()),
            identifier: Some(identifier.into()),
            cdhash: Some("c0ffee".into()),
            ..peer(signer)
        }
    }

    #[test]
    fn a_macos_relay_or_code_host_is_never_remembered_by_identifier_team_or_cdhash() {
        let refused = [
            signed(Signer::Apple, "/usr/bin/ssh", "com.apple.ssh"),
            signed(Signer::Apple, "/usr/sbin/sshd", "com.apple.sshd"),
            signed(
                Signer::Apple,
                "/usr/libexec/sshd-session",
                "com.apple.sshd-session",
            ),
            signed(Signer::Apple, "/usr/bin/nc", "com.apple.nc"),
            signed(Signer::Apple, "/usr/bin/curl", "com.apple.curl"),
            signed(Signer::Apple, "/bin/zsh", "com.apple.zsh"),
            signed(Signer::Apple, "/usr/bin/perl5.34", "com.apple.perl5"),
            signed(Signer::Apple, "/usr/bin/osascript", "com.apple.osascript"),
            signed(Signer::Apple, "/Users/a/bin/agent", "com.apple.ssh"),
            signed(Signer::Apple, "/Users/a/bin/agent", "com.apple.bash"),
            signed(
                Signer::Team("59GAB85EFG".into()),
                "/Library/Developer/CommandLineTools/Library/Frameworks/Python3.framework/Versions/3.9/Resources/Python.app/Contents/MacOS/Python",
                "com.apple.python3",
            ),
            signed(Signer::Team("TEAM2".into()), "/usr/local/bin/node", "node"),
            signed(
                Signer::Team("TEAM1".into()),
                "/Applications/Electron.app/Contents/MacOS/Electron",
                "com.github.Electron",
            ),
            signed(
                Signer::Team("TEAM3".into()),
                "/Applications/Visual Studio Code.app/Contents/MacOS/Electron",
                "com.microsoft.VSCode",
            ),
            signed(
                Signer::Other,
                "/opt/homebrew/Cellar/socat/1.8.0.3/bin/socat",
                "socat",
            ),
            signed(
                Signer::Other,
                "/opt/homebrew/Cellar/websocat/1.14.0/bin/websocat",
                "websocat-55554944",
            ),
            signed(
                Signer::Other,
                "/opt/homebrew/Cellar/node/25.2.1/bin/node",
                "node-555549441a98308d58cf3829b0d78c7dfa24a12d",
            ),
        ];
        let policy = Policy::default();
        for program in refused {
            assert!(program.acts_for_others(), "{program:?}");
            assert_eq!(program.approval_key(), None, "{program:?}");
            let old_key = match &program.signer {
                Signer::Team(team) => format!(
                    "team:{team}:{}",
                    program.identifier.as_deref().unwrap_or("")
                ),
                Signer::Apple => format!("apple:{}", program.identifier.as_deref().unwrap_or("")),
                Signer::Other => format!("code:c0ffee:{}", program.path.as_deref().unwrap_or("")),
            };
            assert_eq!(
                policy.verdict(&program, &[stored(&old_key, None)], 0.0),
                Verdict::Ask(None),
                "an Always Allow saved before still asks {program:?}"
            );
        }
        let remembered = [
            signed(Signer::Apple, "/usr/bin/sqlite3", "com.apple.sqlite3"),
            signed(
                Signer::Team("TEAM1".into()),
                "/Applications/Claude.app/Contents/MacOS/Claude",
                "com.anthropic.claudefordesktop",
            ),
            signed(Signer::Other, "/usr/local/bin/agent", "agent-1f2e"),
        ];
        for program in remembered {
            let key = program.approval_key();
            assert!(key.is_some(), "{program:?}");
            assert_eq!(policy.verdict(&program, &[], 0.0), Verdict::Ask(key));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_linux_program_that_acts_for_others_is_never_remembered() {
        let dir = tempfile::tempdir().expect("dir");
        for name in [
            "python3",
            "nc.openbsd",
            "socat",
            "sshd",
            "sshd-session",
            "systemd-socket-proxyd",
            "gdb",
            "electron",
            "toybox",
            "box64",
            "FEXInterpreter",
            "wine64-preloader",
        ] {
            let path = programs::install_as(&dir.path().join(name), name);
            let running = programs::run(&path);
            let peer = resolve(&running.token);
            assert_eq!(peer.path.as_deref(), path.to_str(), "{name}");
            assert_eq!(peer.cdhash, None, "{name}");
            assert_eq!(peer.approval_key(), None, "{name}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn scripts_run_by_a_renamed_copy_of_an_installed_shell_never_share_an_approval() {
        let dir = tempfile::tempdir().expect("dir");
        let agent = programs::copy_as("/bin/sh", dir.path(), "agent");
        let shown = agent.to_str().expect("utf-8").to_owned();
        assert!(!acts_for_others(&shown));
        for name in ["a.sh", "b.sh"] {
            let script = dir.path().join(name);
            std::fs::write(&script, "read line\n").expect("script");
            let running = programs::run_script(&agent, &script);
            let peer = resolve(&running.token);
            assert_eq!(peer.path.as_deref(), Some(shown.as_str()), "{name}");
            assert_eq!(peer.cdhash, None, "{name}");
            assert_eq!(peer.approval_key(), None, "{name}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_live_peer_whose_file_is_gone_is_counted_but_a_runner_left_unkeyed_on_purpose_is_not() {
        let _started = crate::telemetry::test_client::start_isolated(true);
        let unhashed = || {
            ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
                .get("control_linux_peer_unhashed")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        };
        let _ = unhashed();
        let dir = tempfile::tempdir().expect("dir");
        let deleted = programs::install(&dir.path().join("deleted"));
        let running = programs::run(&deleted);
        std::fs::remove_file(&deleted).expect("remove");
        assert_eq!(resolve(&running.token).cdhash, None);
        assert_eq!(unhashed(), 1, "a deleted executable is counted");
        let python = programs::install_as(&dir.path().join("python"), "python3");
        let running = programs::run(&python);
        assert_eq!(resolve(&running.token).cdhash, None);
        assert_eq!(unhashed(), 0, "an interpreter is left unkeyed on purpose");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_debugger_run_directly_or_as_a_renamed_copy_is_never_remembered() {
        let runners = tempfile::tempdir().expect("runners");
        let gdb = programs::install_as(runners.path(), "gdb");
        let running = programs::run(&gdb);
        let direct = resolve(&running.token);
        assert_eq!(direct.path.as_deref(), gdb.to_str());
        assert_eq!(direct.approval_key(), None);
        drop(running);
        let dir = tempfile::tempdir().expect("dir");
        let agent = programs::install_as(dir.path(), "agent");
        let shown = agent.to_str().expect("utf-8").to_owned();
        assert!(!acts_for_others(&shown));
        let running = programs::run(&agent);
        let folders = vec![runners.path().canonicalize().expect("canonical")];
        let renamed = linux::resolve_checking(&running.token, &move |meta, digest| {
            Some(linux::copies_a_runner(&folders, meta, digest))
        });
        assert_eq!(renamed.path.as_deref(), Some(shown.as_str()));
        assert_eq!(renamed.cdhash, None);
        assert_eq!(renamed.approval_key(), None);
        let unrelated = vec![dir.path().canonicalize().expect("canonical")];
        let keyed = linux::resolve_checking(&running.token, &move |meta, digest| {
            Some(linux::copies_a_runner(&unrelated, meta, digest))
        });
        assert_eq!(
            keyed.cdhash.as_deref(),
            Some(programs::hash_of(&agent).as_str())
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_runner_scan_answers_whether_a_program_is_keyed() {
        let dir = tempfile::tempdir().expect("dir");
        let path = programs::install(dir.path());
        let running = programs::run(&path);
        let hashed = linux::resolve_checking(&running.token, &|_, _| Some(false));
        assert_eq!(
            hashed.cdhash.as_deref(),
            Some(programs::hash_of(&path).as_str())
        );
        let copied = linux::resolve_checking(&running.token, &|_, _| Some(true));
        assert_eq!(copied.cdhash, None);
        assert_eq!(copied.path, hashed.path);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_runner_scan_that_hangs_runs_out_of_time_and_leaves_the_peer_unkeyed() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};
        static SCANS: AtomicUsize = AtomicUsize::new(0);
        let (release, held) = std::sync::mpsc::channel::<()>();
        let held = std::sync::Arc::new(parking_lot::Mutex::new(held));
        let hung = move |_: &std::fs::Metadata, _: &str| {
            let held = held.clone();
            linux::within(&SCANS, 1, Duration::from_millis(100), move || {
                let _ = held.lock().recv();
                false
            })
        };
        let dir = tempfile::tempdir().expect("dir");
        let path = programs::install(dir.path());
        let running = programs::run(&path);
        let started = Instant::now();
        let peer = linux::resolve_checking(&running.token, &hung);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
        assert!(peer.path.is_some());
        assert_eq!(peer.cdhash, None);
        assert_eq!(peer.approval_key(), None);
        let started = Instant::now();
        assert_eq!(
            linux::within(&SCANS, 1, Duration::from_secs(30), || true),
            None,
            "a scan still stuck holds its slot, so no new thread is started"
        );
        assert!(started.elapsed() < Duration::from_secs(1));
        release.send(()).expect("release");
        let deadline = Instant::now() + Duration::from_secs(10);
        while SCANS.load(Ordering::Acquire) != 0 {
            assert!(Instant::now() < deadline, "the released scan ends");
            std::thread::yield_now();
        }
        assert_eq!(
            linux::within(&SCANS, 1, Duration::from_secs(10), || true),
            Some(true)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_unreadable_linux_program_can_only_be_allowed_once() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("dir");
        let path = programs::install(dir.path());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o111)).expect("mode");
        let running = programs::run(&path);
        let peer = resolve(&running.token);
        let root = unsafe { libc::geteuid() } == 0;
        assert_eq!(peer.approval_key().is_some(), root);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_reused_linux_pid_is_never_keyed_as_the_new_process() {
        let dir = tempfile::tempdir().expect("dir");
        let path = programs::install(dir.path());
        let running = programs::run(&path);
        let reused = token_for(
            unsafe { libc::geteuid() },
            unsafe { libc::getegid() },
            running.token.pid(),
            started_of(&running.token) + 1,
        )
        .expect("token");
        assert_eq!(resolve(&reused), ControlPeer::unknown(running.token.pid()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn hashing_refuses_special_unlinked_and_oversized_files() {
        use std::io::Write;
        assert_eq!(
            linux::executable_digest(
                &mut std::fs::File::open("/dev/null").expect("null"),
                1 << 20
            ),
            None
        );
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("program");
        let mut file = std::fs::File::create(&path).expect("create");
        file.write_all(b"abc").expect("write");
        drop(file);
        let digest =
            |limit| linux::executable_digest(&mut std::fs::File::open(&path).expect("open"), limit);
        assert_eq!(
            digest(3).as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert_eq!(digest(2), None);
        let sparse = std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("open");
        sparse.set_len(4 << 20).expect("grow");
        drop(sparse);
        assert_eq!(digest(1 << 20), None);
        let mut unlinked = std::fs::File::open(&path).expect("open");
        std::fs::remove_file(&path).expect("remove");
        assert_eq!(linux::executable_digest(&mut unlinked, 8 << 20), None);
    }

    fn peer(signer: Signer) -> ControlPeer {
        ControlPeer {
            pid: 42,
            path: Some("/usr/local/bin/agent".into()),
            identifier: Some("com.example.agent".into()),
            signer,
            developer: Some("Example Corp".into()),
            cdhash: Some("abc123".into()),
            hardened: true,
            bundle_name: None,
        }
    }

    fn stored(key: &str, until: Option<f64>) -> StoredApproval {
        StoredApproval {
            key: key.into(),
            name: "agent".into(),
            signed_by: "x".into(),
            path: None,
            added: 0.0,
            until,
        }
    }

    #[test]
    fn keys_names_and_signers_match_the_old_peer() {
        let team = peer(Signer::Team("TEAM1".into()));
        assert_eq!(
            team.approval_key().as_deref(),
            Some("team:TEAM1:com.example.agent")
        );
        assert_eq!(team.signed_by(), "Signed by Example Corp (TEAM1)");
        assert_eq!(team.name(), "agent");
        let apple = peer(Signer::Apple);
        assert_eq!(
            apple.approval_key().as_deref(),
            Some("apple:com.example.agent")
        );
        assert_eq!(apple.signed_by(), "Part of macOS, signed by Apple");
        let other = peer(Signer::Other);
        assert_eq!(
            other.approval_key().as_deref(),
            Some("code:abc123:/usr/local/bin/agent")
        );
        assert_eq!(other.signed_by(), "Not signed by an identified developer");
        let unhashed = ControlPeer {
            cdhash: None,
            ..other
        };
        assert_eq!(unhashed.approval_key(), None);
        let nameless = ControlPeer {
            developer: None,
            ..peer(Signer::Team("T".into()))
        };
        assert_eq!(nameless.signed_by(), "Signed by developer team T");
        let bundled = ControlPeer {
            bundle_name: Some("Claude".into()),
            ..peer(Signer::Other)
        };
        assert_eq!(bundled.name(), "Claude");
        assert_eq!(ControlPeer::unknown(1).name(), "An unknown program");
    }

    #[test]
    fn plain_text_drops_controls_and_cuts_with_an_ellipsis() {
        assert_eq!(plain("a\u{0007}b\u{200B}c\u{202E}d", 10), "abcd");
        assert_eq!(plain("abcdef", 4), "abc…");
        assert_eq!(plain("abcd", 4), "abcd");
        assert_eq!(
            developer_name("Developer ID Application: Example Corp (TEAM1)"),
            "Example Corp"
        );
        assert_eq!(developer_name("Plain"), "Plain");
    }

    #[test]
    fn verdicts_follow_the_old_policy() {
        let now = 1_000.0;
        let other = peer(Signer::Other);
        let key = other.approval_key().expect("key");
        let policy = Policy::default();
        assert_eq!(
            policy.verdict(&other, &[], now),
            Verdict::Ask(Some(key.clone()))
        );
        assert_eq!(
            policy.verdict(&other, &[stored(&key, None)], now),
            Verdict::Approved(key.clone())
        );
        assert_eq!(
            policy.verdict(&other, &[stored(&key, Some(now + 1.0))], now),
            Verdict::Approved(key.clone())
        );
        assert_eq!(
            policy.verdict(&other, &[stored(&key, Some(now))], now),
            Verdict::Ask(Some(key.clone()))
        );
        assert_eq!(
            policy.verdict(&other, &[stored("code:other:/x", None)], now),
            Verdict::Ask(Some(key))
        );
        let bypass = Policy {
            same_user_is_enough: true,
            ..Policy::default()
        };
        assert_eq!(bypass.verdict(&other, &[], now), Verdict::SameUser);
        let ours = Policy {
            own_team: Some("TEAM1".into()),
            ..Policy::default()
        };
        let sibling = peer(Signer::Team("TEAM1".into()));
        assert_eq!(ours.verdict(&sibling, &[], now), Verdict::Ardia);
        let soft = ControlPeer {
            hardened: false,
            ..sibling
        };
        assert!(matches!(
            ours.verdict(&soft, &[], now),
            Verdict::Ask(Some(_))
        ));
        let same_binary = Policy {
            own_code: Some(other.clone()),
            ..Policy::default()
        };
        assert_eq!(same_binary.verdict(&other, &[], now), Verdict::Ardia);
        let unkeyed = ControlPeer::unknown(9);
        assert_eq!(policy.verdict(&unkeyed, &[], now), Verdict::Ask(None));
    }

    #[test]
    fn the_test_variable_reads_like_launch_config() {
        assert_eq!(
            test_value("onboarding,controlDoorbell", DOORBELL_TEST_KEY).as_deref(),
            Some("1")
        );
        assert_eq!(
            test_value("controlDoorbell = shown", DOORBELL_TEST_KEY).as_deref(),
            Some("shown")
        );
        assert_eq!(test_value("onboarding=1", DOORBELL_TEST_KEY), None);
        assert!(truthy("1") && truthy("shown"));
        assert!(!truthy("0") && !truthy("off") && !truthy("false"));
        let token = PeerToken([0, 0, 0, 0, 0, 77, 0, 3]);
        assert_eq!(token.pid(), 77);
        assert_eq!(token.process(), "77:3");
    }

    #[test]
    fn half_hour_approvals_carry_the_old_expiry() {
        let approval = peer(Signer::Other).approval("k", 100.0, Some(100.0 + HALF_HOUR_SECONDS));
        assert_eq!(approval.until, Some(1_900.0));
        assert_eq!(approval.name, "agent");
        assert_eq!(approval.path.as_deref(), Some("/usr/local/bin/agent"));
    }
}
