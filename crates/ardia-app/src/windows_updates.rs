use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Sender, SyncSender};
use std::time::Duration;

use ardia_crypto::RustCrypto;
use ardia_ui::host::UpdateChannel;
use ardia_update_core::{
    Channel, MAX_WINDOWS_BUILD, MAX_WINDOWS_MANIFEST_BYTES, PUBLIC_KEY_BYTES, SHA256_BYTES,
    SIGNATURE_BYTES, UpdateError, Version, WINDOWS_PUBLISHED_UNDER, WINDOWS_UPDATE_PUBLIC_KEY,
    WindowsCpu, is_valid_windows_published_under, is_valid_windows_version, verify_windows_update,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::desktop_update_worker::{SignedAsset, UpdateWorker, download_signed, prune_entries};
use crate::net::{NetError, Transport};

pub const RELEASE_FEED: &str = "https://github.com/ardia-browser/ardia/releases/latest/download/";
pub const STABLE_FEED: &str = "windows-update-stable.feed";
pub const NIGHTLY_FEED: &str = "windows-update-nightly.feed";
pub const ENVELOPE_MAGIC: &[u8] = b"ardia-windows-update 1\n";
pub const MAX_ENVELOPE_BYTES: usize =
    ENVELOPE_MAGIC.len() + SIGNATURE_BYTES + MAX_WINDOWS_MANIFEST_BYTES;
pub const RELEASE_HOSTS: [&str; 3] = [
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];
pub const MAX_REDIRECTS: usize = 5;
pub const BUILD_IDENTITY: &str = "Ardia.build.json";
pub const UNINSTALLER: &str = "unins000.exe";
pub const DOWNLOADS_FOLDER: &str = "Updates";
pub const PREFS_FILE: &str = "update-settings.json";
pub const INSTALLER_ARGS: [&str; 4] = [
    "/VERYSILENT",
    "/SUPPRESSMSGBOXES",
    "/NORESTART",
    "/relaunch=1",
];
pub const FEED_DEADLINE: Duration = Duration::from_secs(30);
pub const PREFS_FLUSH_AT_QUIT: Duration = Duration::from_secs(2);
pub const DOWNLOAD_DEADLINE: Duration = Duration::from_secs(30 * 60);
const PREFS_FLUSH_WAIT: Duration = Duration::from_secs(5);
const MAX_IDENTITY_BYTES: u64 = 4096;
const MAX_PREFS_BYTES: u64 = 64 * 1024;
const INSTALLER_PREFIX: &str = "Ardia-Setup-";
const PARTIAL_SUFFIX: &str = ".partial";
const HASH_CHUNK_BYTES: usize = 64 * 1024;

pub fn this_cpu() -> WindowsCpu {
    if cfg!(target_arch = "aarch64") {
        WindowsCpu::Arm64
    } else {
        WindowsCpu::X64
    }
}

pub fn feed_name(channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => STABLE_FEED,
        UpdateChannel::Nightly => NIGHTLY_FEED,
    }
}

fn core_channel(channel: UpdateChannel) -> Channel {
    match channel {
        UpdateChannel::Stable => Channel::Stable,
        UpdateChannel::Nightly => Channel::Nightly,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Install {
    pub folder: PathBuf,
    pub version: String,
    pub build: u64,
    pub cpu: WindowsCpu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotInstalled {
    Portable,
    NoIdentity,
    BadIdentity,
    OtherCpu,
}

pub fn read_install(folder: &Path, cpu: WindowsCpu) -> Result<Install, NotInstalled> {
    if !folder.join(UNINSTALLER).is_file() {
        return Err(NotInstalled::Portable);
    }
    let identity = read_capped(&folder.join(BUILD_IDENTITY), MAX_IDENTITY_BYTES)
        .ok_or(NotInstalled::NoIdentity)?;
    let (version, build) = parse_identity(&identity, cpu)?;
    Ok(Install {
        folder: folder.to_path_buf(),
        version,
        build,
        cpu,
    })
}

pub fn parse_identity(bytes: &[u8], cpu: WindowsCpu) -> Result<(String, u64), NotInstalled> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| NotInstalled::BadIdentity)?;
    let version = value
        .get("version")
        .and_then(Value::as_str)
        .filter(|version| is_valid_windows_version(version) && Version::parse(version).is_ok())
        .ok_or(NotInstalled::BadIdentity)?;
    let build = value
        .get("build")
        .and_then(Value::as_u64)
        .filter(|build| (1..=MAX_WINDOWS_BUILD).contains(build))
        .ok_or(NotInstalled::BadIdentity)?;
    if value.get("shell").and_then(Value::as_str) != Some("gpui") {
        return Err(NotInstalled::BadIdentity);
    }
    match value.get("cpu").and_then(Value::as_str) {
        Some(name) if name == cpu.name() => Ok((version.to_owned(), build)),
        Some(_) => Err(NotInstalled::OtherCpu),
        None => Err(NotInstalled::BadIdentity),
    }
}

fn read_capped(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feed {
    pub base: String,
    pub published_under: String,
    pub key: [u8; PUBLIC_KEY_BYTES],
    pub follows_redirects: bool,
}

impl Feed {
    pub fn release(base_override: Option<String>) -> Feed {
        let base_override = base_override.filter(|base| is_valid_windows_published_under(base));
        Feed {
            follows_redirects: base_override.is_none(),
            base: base_override.unwrap_or_else(|| RELEASE_FEED.to_owned()),
            published_under: WINDOWS_PUBLISHED_UNDER.to_owned(),
            key: WINDOWS_UPDATE_PUBLIC_KEY,
        }
    }

    pub fn url(&self, channel: UpdateChannel) -> String {
        format!("{}{}", self.base, feed_name(channel))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub version: String,
    pub build: u64,
    pub url: String,
    pub sha256: [u8; SHA256_BYTES],
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checked {
    UpToDate,
    Offer(Offer),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Unreachable(String),
    Status(u16),
    Refused(UpdateError),
    Redirect(String),
    Download(String),
    Checksum,
    Launch(String),
}

impl Failure {
    pub fn downloading(&self) -> bool {
        matches!(self, Failure::Download(_) | Failure::Checksum)
    }

    pub fn describe(&self) -> String {
        match self {
            Failure::Unreachable(problem) => format!("the feed is unreachable ({problem})"),
            Failure::Status(status) => format!("the server answered {status}"),
            Failure::Refused(error) => format!("the feed was refused ({})", error.code()),
            Failure::Redirect(target) => format!("a redirect to {target} was refused"),
            Failure::Download(problem) => format!("the download failed ({problem})"),
            Failure::Checksum => {
                "the installer isn't a single plain file of the signed size and SHA-256".to_owned()
            }
            Failure::Launch(problem) => format!("the installer didn't start ({problem})"),
        }
    }
}

fn feed_unreachable(error: NetError) -> Failure {
    match error {
        NetError::Unreachable(problem) => Failure::Unreachable(problem),
        NetError::TimedOut => Failure::Unreachable("timed out".to_owned()),
    }
}

pub fn open_envelope(envelope: &[u8]) -> Result<(&[u8], &[u8]), Failure> {
    let rest = envelope
        .strip_prefix(ENVELOPE_MAGIC)
        .filter(|rest| rest.len() > SIGNATURE_BYTES)
        .ok_or(Failure::Refused(UpdateError::Manifest))?;
    let (signature, manifest) = rest.split_at(SIGNATURE_BYTES);
    Ok((manifest, signature))
}

pub fn verify_offer(
    feed: &Feed,
    manifest: &[u8],
    signature: &[u8],
    install: &Install,
    channel: UpdateChannel,
) -> Result<Checked, Failure> {
    let update = match verify_windows_update::<RustCrypto>(
        &feed.key,
        manifest,
        signature,
        &feed.published_under,
        install.cpu,
        install.build,
        core_channel(channel),
    ) {
        Ok(update) => update,
        Err(UpdateError::NotNewer) => return Ok(Checked::UpToDate),
        Err(error) => return Err(Failure::Refused(error)),
    };
    let offered = Version::parse(update.version).map_err(Failure::Refused)?;
    let installed = Version::parse(&install.version).map_err(Failure::Refused)?;
    if offered <= installed {
        return Err(Failure::Refused(UpdateError::NotNewer));
    }
    Ok(Checked::Offer(Offer {
        version: update.version.to_owned(),
        build: update.build,
        url: update.installer.url.to_owned(),
        sha256: update.installer.sha256,
        bytes: update.installer.bytes,
    }))
}

pub fn allowed_redirect(target: &url::Url) -> bool {
    target.scheme() == "https"
        && target.port().is_none()
        && target.username().is_empty()
        && target.password().is_none()
        && target
            .host_str()
            .is_some_and(|host| RELEASE_HOSTS.contains(&host))
}

pub fn fetch_following(
    transport: &dyn Transport,
    follows_redirects: bool,
    url: &str,
    deadline: Duration,
    sink: &mut dyn FnMut(&[u8]) -> std::io::Result<()>,
) -> Result<Result<u16, NetError>, Failure> {
    let mut current = url::Url::parse(url).map_err(|_| Failure::Redirect(url.to_owned()))?;
    let give_up_at = std::time::Instant::now() + deadline;
    for _ in 0..=MAX_REDIRECTS {
        let left = give_up_at.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Ok(Err(NetError::TimedOut));
        }
        let fetched = match transport.fetch_into(current.as_str(), left, sink) {
            Ok(fetched) => fetched,
            Err(error) => return Ok(Err(error)),
        };
        if !fetched.redirected() {
            return Ok(Ok(fetched.status));
        }
        let location = fetched.location.unwrap_or_default();
        current = current
            .join(&location)
            .ok()
            .filter(|target| follows_redirects && allowed_redirect(target))
            .ok_or(Failure::Redirect(location))?;
    }
    Err(Failure::Redirect("more than five redirects".to_owned()))
}

pub fn fetch_capped(
    transport: &dyn Transport,
    follows_redirects: bool,
    url: &str,
    limit: usize,
) -> Result<(u16, Vec<u8>), Failure> {
    let mut body = Vec::new();
    let mut over = false;
    let status = fetch_following(
        transport,
        follows_redirects,
        url,
        FEED_DEADLINE,
        &mut |chunk| {
            if body.len() + chunk.len() > limit {
                over = true;
                return Err(std::io::Error::other("over its size limit"));
            }
            body.extend_from_slice(chunk);
            Ok(())
        },
    )?;
    if over {
        return Err(Failure::Refused(UpdateError::TooLarge));
    }
    Ok((status.map_err(feed_unreachable)?, body))
}

pub fn check(
    transport: &dyn Transport,
    feed: &Feed,
    install: &Install,
    channel: UpdateChannel,
) -> Result<Checked, Failure> {
    let (status, envelope) = fetch_capped(
        transport,
        feed.follows_redirects,
        &feed.url(channel),
        MAX_ENVELOPE_BYTES,
    )?;
    if status == 404 {
        return Ok(Checked::UpToDate);
    }
    if !(200..300).contains(&status) {
        return Err(Failure::Status(status));
    }
    let (manifest, signature) = open_envelope(&envelope)?;
    verify_offer(feed, manifest, signature, install, channel)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ready {
    pub offer: Offer,
    pub path: PathBuf,
}

pub fn installer_path(folder: &Path, offer: &Offer) -> PathBuf {
    folder.join(format!("{INSTALLER_PREFIX}{}.exe", offer.build))
}

fn hash_matches(file: &mut File, offer: &Offer) -> bool {
    if file.metadata().map(|info| info.len()).ok() != Some(offer.bytes) {
        return false;
    }
    let mut hasher = Sha256::new();
    let mut chunk = vec![0u8; HASH_CHUNK_BYTES];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => hasher.update(&chunk[..read]),
            Err(_) => return false,
        }
    }
    hasher.finalize()[..] == offer.sha256
}

#[cfg(windows)]
fn open_held(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_READ,
        SYNCHRONIZE,
    };
    OpenOptions::new()
        .access_mode(FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

#[cfg(unix)]
fn open_held(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

#[cfg(windows)]
fn single_plain_file(file: &File) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        GetFileInformationByHandle,
    };
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let read = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0;
    read && info.nNumberOfLinks == 1
        && info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) == 0
}

#[cfg(unix)]
fn single_plain_file(file: &File) -> bool {
    use std::os::unix::fs::MetadataExt;
    file.metadata()
        .is_ok_and(|info| info.is_file() && info.nlink() == 1)
}

pub fn matches_offer(path: &Path, offer: &Offer) -> bool {
    open_held(path).is_ok_and(|mut file| single_plain_file(&file) && hash_matches(&mut file, offer))
}

#[cfg(windows)]
fn open_folder_held(folder: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY,
        FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, SYNCHRONIZE,
    };
    OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(folder)
}

#[cfg(unix)]
fn open_folder_held(folder: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(folder)
}

#[cfg(windows)]
fn plain_folder(folder: &File) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        GetFileInformationByHandle,
    };
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let read = unsafe { GetFileInformationByHandle(folder.as_raw_handle(), &mut info) } != 0;
    read && info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0
        && info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
}

#[cfg(unix)]
fn plain_folder(folder: &File) -> bool {
    folder.metadata().is_ok_and(|info| info.is_dir())
}

#[cfg(windows)]
fn final_path(handle: &File) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW, VOLUME_NAME_DOS,
    };
    let mut buffer = vec![0u16; 2048];
    let written = unsafe {
        GetFinalPathNameByHandleW(
            handle.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
        )
    } as usize;
    (written > 0 && written < buffer.len())
        .then(|| PathBuf::from(std::ffi::OsString::from_wide(&buffer[..written])))
}

#[cfg(windows)]
fn runnable_path(verbatim: &Path) -> PathBuf {
    let text = verbatim.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest)
            if rest.as_bytes().get(1) == Some(&b':') && rest.as_bytes().get(2) == Some(&b'\\') =>
        {
            PathBuf::from(rest)
        }
        _ => verbatim.to_path_buf(),
    }
}

#[cfg(windows)]
fn child_of(folder: &File, file: &File, _path: &Path) -> Option<PathBuf> {
    let folder_path = final_path(folder)?;
    let file_path = final_path(file)?;
    (file_path.parent() == Some(folder_path.as_path())).then(|| runnable_path(&file_path))
}

#[cfg(unix)]
fn child_of(folder: &File, file: &File, path: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let same = |held: &File, at: &Path| {
        let (Ok(held), Ok(at)) = (held.metadata(), std::fs::symlink_metadata(at)) else {
            return false;
        };
        held.dev() == at.dev() && held.ino() == at.ino()
    };
    let parent = std::fs::canonicalize(path.parent()?).ok()?;
    (same(folder, &parent) && same(file, path)).then(|| path.to_path_buf())
}

pub struct Held {
    folder: File,
    file: File,
    ready: Ready,
    channel: UpdateChannel,
    run_path: PathBuf,
}

impl Held {
    pub fn ready(&self) -> &Ready {
        &self.ready
    }

    pub fn channel(&self) -> UpdateChannel {
        self.channel
    }

    pub fn run(self) -> Result<(), Failure> {
        let started = spawn_installer(&self.run_path);
        drop(self.file);
        drop(self.folder);
        started.map_err(|error| Failure::Launch(error.to_string()))
    }
}

pub fn hold(ready: &Ready, channel: UpdateChannel) -> Result<Held, Failure> {
    let parent = ready.path.parent().ok_or(Failure::Checksum)?;
    let folder = open_folder_held(parent).map_err(|_| Failure::Checksum)?;
    if !plain_folder(&folder) {
        return Err(Failure::Checksum);
    }
    let mut file = open_held(&ready.path).map_err(|_| Failure::Checksum)?;
    if !single_plain_file(&file) || !hash_matches(&mut file, &ready.offer) {
        return Err(Failure::Checksum);
    }
    let run_path = child_of(&folder, &file, &ready.path).ok_or(Failure::Checksum)?;
    Ok(Held {
        folder,
        file,
        ready: ready.clone(),
        channel,
        run_path,
    })
}

pub fn start_held(held: Held) -> Result<(), Failure> {
    let build = held.ready().offer.build;
    let started = held.run();
    match &started {
        Ok(()) => {
            ardia_telemetry::counts::count("windows_update_installs");
            log::info!("[updater] started the installer for build {build} as Ardia quits");
        }
        Err(failure) => {
            ardia_telemetry::counts::count("windows_update_install_failures");
            log::warn!(
                "[updater] the installer for build {build} didn't start: {}",
                failure.describe()
            );
            crate::updater::remember_install_failure(build);
        }
    }
    started
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuitInstall {
    NothingHeld,
    Started,
    Refused,
    SessionEnding,
}

pub fn install_at_quit(
    app: &crate::coordinator::AppCoordinator,
    session_ending: impl FnOnce() -> bool,
    channel: UpdateChannel,
) -> QuitInstall {
    if session_ending() {
        if app.disarm_held_update("Windows is ending the session") {
            log::info!("[updater] the held update waits for the next quit");
        }
        return QuitInstall::SessionEnding;
    }
    match app.take_update_for_committed_quit(channel).map(start_held) {
        Some(Ok(())) => QuitInstall::Started,
        Some(Err(_)) => QuitInstall::Refused,
        None => QuitInstall::NothingHeld,
    }
}

pub fn reopens_after(install: QuitInstall, session_ending: impl FnOnce() -> bool) -> bool {
    install == QuitInstall::Refused && !session_ending()
}

pub fn reopen_after_refused_install(install: QuitInstall, session_ending: impl FnOnce() -> bool) {
    if !reopens_after(install, session_ending) {
        return;
    }
    match reopen_after_exit() {
        Ok(()) => {
            ardia_telemetry::counts::count("windows_update_refused_reopens");
            log::info!(
                "[updater] Ardia reopens once it has quit, since the installer didn't start"
            );
        }
        Err(problem) => {
            ardia_telemetry::counts::count("windows_update_refused_reopen_failures");
            log::warn!("[updater] Ardia won't reopen after the installer didn't start: {problem}");
        }
    }
}

pub const REOPEN_AFTER_ENV: &str = "ARDIA_REOPEN_AFTER_HANDLE";
pub const REOPEN_PROGRAM_ENV: &str = "ARDIA_REOPEN_PROGRAM";
pub const REOPEN_SCRIPT: &str = concat!(
    "$ErrorActionPreference = 'Stop'; ",
    "$exited = New-Object System.Threading.ManualResetEvent $false; ",
    "$exited.SafeWaitHandle = New-Object Microsoft.Win32.SafeHandles.SafeWaitHandle ([IntPtr][long]$env:ARDIA_REOPEN_AFTER_HANDLE), $true; ",
    "$program = $env:ARDIA_REOPEN_PROGRAM; ",
    "Remove-Item Env:ARDIA_REOPEN_AFTER_HANDLE, Env:ARDIA_REOPEN_PROGRAM; ",
    "try { [void]$exited.WaitOne() } finally { $exited.Dispose() }; ",
    "Add-Type -Namespace ArdiaReopen -Name Session -MemberDefinition '[DllImport(\"user32.dll\")] public static extern int GetSystemMetrics(int index);'; ",
    "if ([ArdiaReopen.Session]::GetSystemMetrics(0x2000) -ne 0) { exit 3 }; ",
    "$start = New-Object System.Diagnostics.ProcessStartInfo; ",
    "$start.FileName = $program; ",
    "$start.UseShellExecute = $false; ",
    "$start.WorkingDirectory = [System.IO.Path]::GetDirectoryName($program); ",
    "[void][System.Diagnostics.Process]::Start($start)",
);

pub fn reopen_waiter(system_root: &Path, exited: u64, program: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(
        system_root
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe"),
    );
    command
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            REOPEN_SCRIPT,
        ])
        .env(REOPEN_AFTER_ENV, exited.to_string())
        .env(REOPEN_PROGRAM_ENV, program)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command
}

#[cfg(windows)]
fn inheritable_exit_handle(
    process: std::os::windows::io::BorrowedHandle<'_>,
) -> std::io::Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Win32::Foundation::DuplicateHandle;
    use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut duplicate = std::ptr::null_mut();
    let copied = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            process.as_raw_handle(),
            GetCurrentProcess(),
            &mut duplicate,
            SYNCHRONIZE,
            1,
            0,
        )
    } != 0;
    if !copied {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(duplicate) })
}

#[cfg(windows)]
fn reopen_after_exit() -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::{
        CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, GetCurrentProcess,
    };
    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no SystemRoot"))?;
    let program = std::env::current_exe()?;
    let exited = inheritable_exit_handle(unsafe {
        std::os::windows::io::BorrowedHandle::borrow_raw(GetCurrentProcess())
    })?;
    let start = |flags: u32| {
        let mut waiter = reopen_waiter(&system_root, exited.as_raw_handle() as u64, &program);
        waiter.creation_flags(flags);
        crate::spawn::spawn(&mut waiter)
    };
    start(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB)
        .or_else(|_| start(CREATE_NO_WINDOW))
        .map(drop)
}

#[cfg(not(windows))]
fn reopen_after_exit() -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "Ardia reopens itself after a refused installer only on Windows",
    ))
}

pub fn install_failure_notice() -> String {
    "Ardia couldn't start the update installer, so it didn't update. Choose Update to try again."
        .to_owned()
}

#[cfg(windows)]
pub fn session_ending() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}

#[cfg(not(windows))]
pub fn session_ending() -> bool {
    false
}

fn prune_installers(folder: &Path, keep: &Path) {
    prune_entries(folder, Some(keep), false, |name| {
        name.starts_with(INSTALLER_PREFIX)
    });
}

pub fn download(
    transport: &dyn Transport,
    feed: &Feed,
    offer: &Offer,
    folder: &Path,
) -> Result<Ready, Failure> {
    download_with_progress(transport, feed, offer, folder, &mut |_, _| {})
}

pub fn download_with_progress(
    transport: &dyn Transport,
    feed: &Feed,
    offer: &Offer,
    folder: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Ready, Failure> {
    let io = |error: std::io::Error| Failure::Download(error.to_string());
    std::fs::create_dir_all(folder).map_err(io)?;
    let path = installer_path(folder, offer);
    if matches_offer(&path, offer) {
        prune_installers(folder, &path);
        let offer = offer.clone();
        return Ok(Ready { offer, path });
    }
    let stem = format!("{INSTALLER_PREFIX}{}-", offer.build);
    prune_entries(folder, None, false, |name| {
        name.starts_with(&stem) && name.ends_with(PARTIAL_SUFFIX)
    });
    let partial = folder.join(format!(
        "{stem}{}.exe{PARTIAL_SUFFIX}",
        uuid::Uuid::new_v4().simple()
    ));
    let asset = SignedAsset::new(
        &offer.url,
        offer.bytes,
        &offer.sha256,
        feed.follows_redirects,
    );
    download_signed(transport, &asset, &partial, &path, progress)?;
    prune_installers(folder, &path);
    let offer = offer.clone();
    Ok(Ready { offer, path })
}

pub fn fetch_signed_file(
    transport: &dyn Transport,
    follows_redirects: bool,
    url: &str,
    bytes: u64,
    sha256: &[u8; SHA256_BYTES],
    file: &mut File,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), Failure> {
    let mut hasher = Sha256::new();
    let mut written: u64 = 0;
    let mut over = false;
    let status = fetch_following(
        transport,
        follows_redirects,
        url,
        DOWNLOAD_DEADLINE,
        &mut |chunk| {
            written += chunk.len() as u64;
            if written > bytes {
                over = true;
                return Err(std::io::Error::other("larger than the signed size"));
            }
            hasher.update(chunk);
            file.write_all(chunk)?;
            progress(written, bytes);
            Ok(())
        },
    );
    match status {
        _ if over => Err(Failure::Checksum),
        Err(failure) => Err(failure),
        Ok(Ok(status)) if (200..300).contains(&status) => Ok(()),
        Ok(Ok(status)) => Err(Failure::Download(format!("status {status}"))),
        Ok(Err(error)) => Err(Failure::Download(describe_net(&error))),
    }
    .and_then(|()| {
        (written == bytes && hasher.finalize()[..] == *sha256)
            .then_some(())
            .ok_or(Failure::Checksum)
    })
    .and_then(|()| {
        file.sync_all()
            .map_err(|error| Failure::Download(error.to_string()))
    })
}

fn describe_net(error: &NetError) -> String {
    match error {
        NetError::Unreachable(problem) => problem.clone(),
        NetError::TimedOut => "timed out".to_owned(),
    }
}

#[cfg(windows)]
fn spawn_installer(path: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use windows_sys::Win32::System::Threading::CREATE_BREAKAWAY_FROM_JOB;
    let start = |flags: u32| {
        Command::new(path)
            .args(INSTALLER_ARGS)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(flags)
            .spawn()
    };
    start(CREATE_BREAKAWAY_FROM_JOB)
        .or_else(|_| start(0))
        .map(drop)
}

#[cfg(not(windows))]
fn spawn_installer(_path: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "the Windows installer runs only on Windows",
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Session {
    UpToDate,
    Found(Offer),
    Ready(Ready),
    Failed(Failure),
}

pub fn run_session(
    transport: &dyn Transport,
    feed: &Feed,
    install: &Install,
    downloads: &Path,
    channel: UpdateChannel,
    fetch_installer: bool,
) -> Session {
    run_session_with_progress(
        transport,
        feed,
        install,
        downloads,
        channel,
        fetch_installer,
        &mut |_, _, _| {},
    )
}

pub fn run_session_with_progress(
    transport: &dyn Transport,
    feed: &Feed,
    install: &Install,
    downloads: &Path,
    channel: UpdateChannel,
    fetch_installer: bool,
    progress: &mut dyn FnMut(&Offer, u64, u64),
) -> Session {
    match check(transport, feed, install, channel) {
        Err(failure) => Session::Failed(failure),
        Ok(Checked::UpToDate) => Session::UpToDate,
        Ok(Checked::Offer(offer)) if !fetch_installer => Session::Found(offer),
        Ok(Checked::Offer(offer)) => {
            progress(&offer, 0, offer.bytes);
            match download_with_progress(
                transport,
                feed,
                &offer,
                downloads,
                &mut |received, total| progress(&offer, received, total),
            ) {
                Ok(ready) => Session::Ready(ready),
                Err(failure) => Session::Failed(failure),
            }
        }
    }
}

#[derive(Clone)]
pub struct Backend {
    install: Install,
    feed: Feed,
    downloads: PathBuf,
    transport: Arc<dyn Transport>,
    worker: UpdateWorker<Ready>,
}

impl Backend {
    pub fn new(
        install: Install,
        feed: Feed,
        downloads: PathBuf,
        transport: Arc<dyn Transport>,
    ) -> Backend {
        Backend {
            install,
            feed,
            downloads,
            transport,
            worker: UpdateWorker::default(),
        }
    }

    pub fn busy(&self) -> bool {
        self.worker.busy()
    }

    pub fn active_session(&self) -> Option<u64> {
        self.worker.active_session()
    }

    pub fn current_session(&self) -> u64 {
        self.worker.current_session()
    }

    pub fn ready(&self, channel: UpdateChannel) -> Option<Ready> {
        self.worker.ready(channel)
    }

    pub fn forget_ready_of(&self, channel: UpdateChannel, build: u64) {
        self.worker
            .forget_ready(|from, ready| from == channel && ready.offer.build == build);
    }

    pub fn feed_url(&self, channel: UpdateChannel) -> String {
        self.feed.url(channel)
    }

    pub fn begin(
        &self,
        channel: UpdateChannel,
        fetch_installer: bool,
        finish: impl FnOnce(Session) + Send + 'static,
    ) -> bool {
        let done = move |_, session| finish(session);
        self.begin_with_progress(channel, fetch_installer, |_, _, _| {}, done)
            .is_some()
    }

    pub fn begin_with_progress(
        &self,
        channel: UpdateChannel,
        fetch_installer: bool,
        mut progress: impl FnMut(&Offer, u64, u64) + Send + 'static,
        finish: impl FnOnce(u64, Session) + Send + 'static,
    ) -> Option<u64> {
        let me = self.clone();
        self.worker.begin(
            "windows-update",
            "couldn't start the Windows update check",
            move || {
                run_session_with_progress(
                    &*me.transport,
                    &me.feed,
                    &me.install,
                    &me.downloads,
                    channel,
                    fetch_installer,
                    &mut progress,
                )
            },
            move |session, slot| match session {
                Session::Ready(ready) => *slot = Some((channel, ready.clone())),
                Session::UpToDate => *slot = None,
                Session::Found(offer) => {
                    slot.take_if(|(from, ready)| {
                        *from != channel || ready.offer.build != offer.build
                    });
                }
                Session::Failed(_) => {}
            },
            finish,
        )
    }
}

enum PrefWrite {
    Save(String),
    Flush(SyncSender<()>),
}

pub struct Prefs {
    values: serde_json::Map<String, Value>,
    writer: Option<Sender<PrefWrite>>,
}

impl Prefs {
    pub fn open(path: Option<PathBuf>) -> Prefs {
        let values = path
            .as_deref()
            .and_then(|path| read_capped(path, MAX_PREFS_BYTES))
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|value| match value {
                Value::Object(values) => Some(values),
                _ => None,
            })
            .unwrap_or_default();
        Prefs {
            values,
            writer: path.and_then(start_writer),
        }
    }

    pub fn string(&self, key: &str) -> Option<String> {
        match self.values.get(key)? {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        }
    }

    pub fn flag(&self, key: &str) -> Option<bool> {
        self.values.get(key)?.as_bool()
    }

    pub fn set(&mut self, key: &str, value: Value) {
        if self.values.get(key) == Some(&value) {
            return;
        }
        self.values.insert(key.to_owned(), value);
        if let Some(writer) = &self.writer {
            let text = Value::Object(self.values.clone()).to_string();
            writer.send(PrefWrite::Save(text)).ok();
        }
    }

    pub fn flush(&self) -> bool {
        self.flush_within(PREFS_FLUSH_WAIT)
    }

    pub fn flush_within(&self, wait_at_most: Duration) -> bool {
        let Some(writer) = &self.writer else {
            return true;
        };
        let (done, wait) = std::sync::mpsc::sync_channel(1);
        writer.send(PrefWrite::Flush(done)).is_ok() && wait.recv_timeout(wait_at_most).is_ok()
    }
}

fn start_writer(path: PathBuf) -> Option<Sender<PrefWrite>> {
    spawn_writer(move |text| save_atomically(&path, text))
}

fn spawn_writer(mut save: impl FnMut(&str) + Send + 'static) -> Option<Sender<PrefWrite>> {
    let (writer, writes) = std::sync::mpsc::channel::<PrefWrite>();
    let started =
        crate::counted::thread_under("update-settings", crate::counted::token(), move || {
            while let Ok(first) = writes.recv() {
                let mut newest = None;
                let mut flushes = Vec::new();
                for write in std::iter::once(first).chain(writes.try_iter()) {
                    match write {
                        PrefWrite::Save(text) => newest = Some(text),
                        PrefWrite::Flush(done) => flushes.push(done),
                    }
                }
                if let Some(text) = newest {
                    save(&text);
                }
                for done in flushes {
                    done.send(()).ok();
                }
            }
        });
    match started {
        Ok(()) => Some(writer),
        Err(problem) => {
            log::warn!("[updater] the update settings can't be saved: {problem}");
            None
        }
    }
}

fn save_atomically(path: &Path, text: &str) {
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let staged = path.with_file_name(format!("{name}.{}.tmp", uuid::Uuid::new_v4().simple()));
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&staged)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&staged, path));
    if let Err(problem) = written {
        std::fs::remove_file(&staged).ok();
        log::warn!("[updater] couldn't save the update settings: {problem}");
    }
}

#[cfg(windows)]
pub(crate) fn read_current_install() -> Option<Install> {
    let exe = std::env::current_exe().ok()?;
    match read_install(exe.parent()?, this_cpu()) {
        Ok(install) => Some(install),
        Err(reason) => {
            log::info!("[updater] this Windows build doesn't update itself ({reason:?})");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Reply;
    use crate::net::stub::StubTransport;
    use ed25519_dalek::{Signer, SigningKey};
    use parking_lot::Mutex;

    const SEED: [u8; 32] = [7; 32];
    const ASSET_HOST: &str = "https://release-assets.githubusercontent.com/asset/";

    fn signer() -> SigningKey {
        SigningKey::from_bytes(&SEED)
    }

    fn test_feed() -> Feed {
        Feed {
            base: "https://github.com/ardia-browser/ardia/releases/latest/download/".to_owned(),
            published_under: WINDOWS_PUBLISHED_UNDER.to_owned(),
            key: signer().verifying_key().to_bytes(),
            follows_redirects: true,
        }
    }

    fn installed_at(version: &str, build: u64) -> Install {
        Install {
            folder: PathBuf::from("C:/Ardia"),
            version: version.to_owned(),
            build,
            cpu: WindowsCpu::X64,
        }
    }

    fn installed(build: u64) -> Install {
        installed_at("0.2.51-nightly.3", build)
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn installer_url(version: &str) -> String {
        format!("{WINDOWS_PUBLISHED_UNDER}v{version}/Ardia-{version}-windows-x64-setup.exe")
    }

    fn manifest(version: &str, build: u64, installer: &[u8]) -> Vec<u8> {
        format!(
            r#"{{"version":"{version}","build":{build},"x64":{{"url":"{}","sha256":"{}","bytes":{}}}}}"#,
            installer_url(version),
            hex(&Sha256::digest(installer)),
            installer.len()
        )
        .into_bytes()
    }

    fn signed(bytes: &[u8]) -> Vec<u8> {
        signer().sign(bytes).to_bytes().to_vec()
    }

    fn envelope(manifest: &[u8]) -> Vec<u8> {
        [ENVELOPE_MAGIC, &signed(manifest)[..], manifest].concat()
    }

    fn reply(status: u16, body: &[u8]) -> Reply {
        Reply {
            status,
            body: body.to_vec(),
            ..Reply::default()
        }
    }

    fn moved(to: &str) -> Reply {
        let mut reply = reply(302, b"");
        reply.headers.insert("location".to_owned(), to.to_owned());
        reply
    }

    fn serving(files: Vec<(String, Reply)>) -> Arc<StubTransport> {
        StubTransport::new(Box::new(move |_, url, _| {
            files
                .iter()
                .find(|(path, _)| path == url)
                .map_or_else(|| reply(404, b""), |(_, reply)| reply.clone())
        }))
    }

    fn release(version: &str, build: u64, installer: &[u8]) -> Vec<(String, Reply)> {
        let asset = format!("{ASSET_HOST}{build}");
        vec![
            (
                test_feed().url(UpdateChannel::Nightly),
                reply(200, &envelope(&manifest(version, build, installer))),
            ),
            (installer_url(version), moved(&asset)),
            (asset, reply(200, installer)),
        ]
    }

    #[test]
    fn only_an_installed_gpui_build_for_this_cpu_updates_itself() {
        let folder = tempfile::tempdir().unwrap();
        let identity = |cpu: &str| {
            format!(r#"{{"version":"0.2.51-nightly.3","build":7300,"cpu":"{cpu}","shell":"gpui"}}"#)
        };
        std::fs::write(folder.path().join(BUILD_IDENTITY), identity("x64")).unwrap();
        assert_eq!(
            read_install(folder.path(), WindowsCpu::X64),
            Err(NotInstalled::Portable)
        );
        std::fs::write(folder.path().join(UNINSTALLER), b"MZ").unwrap();
        assert_eq!(
            read_install(folder.path(), WindowsCpu::X64),
            Ok(Install {
                folder: folder.path().to_path_buf(),
                version: "0.2.51-nightly.3".to_owned(),
                build: 7300,
                cpu: WindowsCpu::X64,
            })
        );
        assert_eq!(
            read_install(folder.path(), WindowsCpu::Arm64),
            Err(NotInstalled::OtherCpu)
        );
        for broken in [
            r#"{"version":"0.2.51","build":0,"cpu":"x64","shell":"gpui"}"#,
            r#"{"version":"0.2.51","build":7300,"cpu":"x64","shell":"webui"}"#,
            r#"{"version":"../x","build":7300,"cpu":"x64","shell":"gpui"}"#,
            r#"{"version":"0.2.51-beta","build":7300,"cpu":"x64","shell":"gpui"}"#,
            r#"{"version":"0.2.51","build":7300,"shell":"gpui"}"#,
            "not json",
        ] {
            std::fs::write(folder.path().join(BUILD_IDENTITY), broken).unwrap();
            assert_eq!(
                read_install(folder.path(), WindowsCpu::X64),
                Err(NotInstalled::BadIdentity),
                "{broken}"
            );
        }
        std::fs::remove_file(folder.path().join(BUILD_IDENTITY)).unwrap();
        assert_eq!(
            read_install(folder.path(), WindowsCpu::X64),
            Err(NotInstalled::NoIdentity)
        );
    }

    #[test]
    fn a_signed_feed_offers_only_a_newer_build_on_the_chosen_channel() {
        let feed = test_feed();
        let nightly = manifest("0.2.51-nightly.4", 7400, b"installer");
        let stable = manifest("0.2.52", 7500, b"installer");
        assert_eq!(
            verify_offer(
                &feed,
                &nightly,
                &signed(&nightly),
                &installed(7300),
                UpdateChannel::Nightly
            ),
            Ok(Checked::Offer(Offer {
                version: "0.2.51-nightly.4".to_owned(),
                build: 7400,
                url: installer_url("0.2.51-nightly.4"),
                sha256: Sha256::digest(b"installer").into(),
                bytes: 9,
            }))
        );
        assert_eq!(
            verify_offer(
                &feed,
                &nightly,
                &signed(&nightly),
                &installed(7400),
                UpdateChannel::Nightly
            ),
            Ok(Checked::UpToDate)
        );
        assert_eq!(
            verify_offer(
                &feed,
                &nightly,
                &signed(&nightly),
                &installed(7300),
                UpdateChannel::Stable
            ),
            Err(Failure::Refused(UpdateError::Channel))
        );
        assert!(matches!(
            verify_offer(
                &feed,
                &stable,
                &signed(&stable),
                &installed(7300),
                UpdateChannel::Stable
            ),
            Ok(Checked::Offer(Offer { build: 7500, .. }))
        ));
        let mut tampered = nightly.clone();
        let at = tampered.iter().position(|byte| *byte == b'4').unwrap();
        tampered[at] = b'5';
        assert_eq!(
            verify_offer(
                &feed,
                &tampered,
                &signed(&nightly),
                &installed(7300),
                UpdateChannel::Nightly
            ),
            Err(Failure::Refused(UpdateError::Signature))
        );
        let released = Feed::release(None);
        assert_eq!(
            verify_offer(
                &released,
                &nightly,
                &signed(&nightly),
                &installed(7300),
                UpdateChannel::Nightly
            ),
            Err(Failure::Refused(UpdateError::Signature)),
            "the shipped key refuses a manifest signed with any other key"
        );
    }

    #[test]
    fn an_offer_needs_both_a_newer_build_and_a_newer_version() {
        let feed = test_feed();
        let offered = |version: &str, build: u64, from: &Install| {
            let manifest = manifest(version, build, b"installer");
            verify_offer(
                &feed,
                &manifest,
                &signed(&manifest),
                from,
                UpdateChannel::Nightly,
            )
        };
        let nightly_3 = installed_at("0.2.51-nightly.3", 7300);
        let nightly_4 = installed_at("0.2.51-nightly.4", 7400);
        assert!(matches!(
            offered("0.2.51-nightly.4", 7400, &nightly_3),
            Ok(Checked::Offer(Offer { build: 7400, .. }))
        ));
        assert!(matches!(
            offered("0.2.51", 7500, &nightly_4),
            Ok(Checked::Offer(Offer { build: 7500, .. }))
        ));
        assert_eq!(
            offered("0.2.51-nightly.2", 7500, &nightly_4),
            Err(Failure::Refused(UpdateError::NotNewer)),
            "a lower version is refused whatever its build"
        );
        assert_eq!(
            offered("0.2.51-nightly.4", 7500, &nightly_4),
            Err(Failure::Refused(UpdateError::NotNewer)),
            "the same version under a higher build is refused"
        );
        assert_eq!(
            offered("0.2.52", 7300, &nightly_4),
            Ok(Checked::UpToDate),
            "a newer version under a build that isn't newer is never offered"
        );
    }

    #[test]
    fn a_check_reads_one_signed_envelope_for_its_channel() {
        let transport = serving(release("0.2.51-nightly.4", 7400, b"installer"));
        let feed = test_feed();
        let checked = check(&*transport, &feed, &installed(7300), UpdateChannel::Nightly);
        assert!(matches!(
            checked,
            Ok(Checked::Offer(Offer { build: 7400, .. }))
        ));
        let asked: Vec<String> = transport
            .calls
            .lock()
            .iter()
            .map(|call| call.1.clone())
            .collect();
        assert_eq!(
            asked,
            vec![
                "https://github.com/ardia-browser/ardia/releases/latest/download/windows-update-nightly.feed"
                    .to_owned()
            ]
        );
        assert_eq!(
            check(&*transport, &feed, &installed(7300), UpdateChannel::Stable),
            Ok(Checked::UpToDate),
            "a channel with no Windows feed yet is up to date"
        );
        let failing = StubTransport::new(Box::new(|_, _, _| reply(503, b"")));
        assert_eq!(
            check(&*failing, &feed, &installed(7300), UpdateChannel::Nightly),
            Err(Failure::Status(503))
        );
        let huge = StubTransport::new(Box::new(|_, _, _| {
            reply(200, &vec![b' '; MAX_ENVELOPE_BYTES + 1])
        }));
        assert_eq!(
            check(&*huge, &feed, &installed(7300), UpdateChannel::Nightly),
            Err(Failure::Refused(UpdateError::TooLarge))
        );
        let manifest = manifest("0.2.51-nightly.4", 7400, b"installer");
        for broken in [
            manifest.clone(),
            [ENVELOPE_MAGIC, &manifest[..]].concat(),
            [ENVELOPE_MAGIC, &signed(&manifest)[..]].concat(),
            [
                &b"ardia-windows-update 2\n"[..],
                &signed(&manifest)[..],
                &manifest[..],
            ]
            .concat(),
        ] {
            let served = StubTransport::new(Box::new(move |_, _, _| reply(200, &broken)));
            assert!(
                matches!(
                    check(&*served, &feed, &installed(7300), UpdateChannel::Nightly),
                    Err(Failure::Refused(_))
                ),
                "a feed that isn't one whole signed envelope is refused"
            );
        }
    }

    #[test]
    fn redirects_are_followed_only_over_https_to_github_release_hosts() {
        let feed = test_feed();
        let body = envelope(&manifest("0.2.51-nightly.4", 7400, b"installer"));
        let hop = format!("{ASSET_HOST}feed");
        let followed = serving(vec![
            (feed.url(UpdateChannel::Nightly), moved(&hop)),
            (hop.clone(), reply(200, &body)),
        ]);
        assert!(matches!(
            check(&*followed, &feed, &installed(7300), UpdateChannel::Nightly),
            Ok(Checked::Offer(_))
        ));
        for target in [
            "https://evil.test/feed",
            "http://release-assets.githubusercontent.com/feed",
            "https://release-assets.githubusercontent.com:8443/feed",
            "https://user@github.com/feed",
            "//evil.test/feed",
        ] {
            let away = serving(vec![
                (feed.url(UpdateChannel::Nightly), moved(target)),
                ("https://evil.test/feed".to_owned(), reply(200, &body)),
            ]);
            assert!(
                matches!(
                    check(&*away, &feed, &installed(7300), UpdateChannel::Nightly),
                    Err(Failure::Redirect(_))
                ),
                "{target}"
            );
        }
        let looping = StubTransport::new(Box::new(|_, url, _| moved(url)));
        assert!(matches!(
            check(&*looping, &feed, &installed(7300), UpdateChannel::Nightly),
            Err(Failure::Redirect(_))
        ));
        let test_feed_override = Feed {
            follows_redirects: false,
            ..feed
        };
        assert!(matches!(
            check(
                &*followed,
                &test_feed_override,
                &installed(7300),
                UpdateChannel::Nightly
            ),
            Err(Failure::Redirect(_))
        ));
        assert!(!Feed::release(Some("http://127.0.0.1:8080/".to_owned())).follows_redirects);
        assert!(Feed::release(None).follows_redirects);
    }

    #[test]
    fn a_redirect_chain_shares_one_deadline() {
        let slow = StubTransport::new(Box::new(|_, url, _| {
            std::thread::sleep(Duration::from_millis(60));
            moved(&format!("{url}x"))
        }));
        let started = test_feed().url(UpdateChannel::Nightly);
        let mut sink = |_: &[u8]| -> std::io::Result<()> { Ok(()) };
        assert_eq!(
            fetch_following(
                &*slow,
                test_feed().follows_redirects,
                &started,
                Duration::from_millis(100),
                &mut sink
            ),
            Ok(Err(NetError::TimedOut)),
            "two 60 ms hops overrun a 100 ms budget instead of each getting the whole of it"
        );
        assert_eq!(
            fetch_following(
                &*slow,
                test_feed().follows_redirects,
                &started,
                Duration::ZERO,
                &mut sink
            ),
            Ok(Err(NetError::TimedOut))
        );
    }

    #[test]
    fn the_feed_names_are_the_ones_the_release_publishes() {
        let publish = include_str!("../../../scripts/release/windows-feeds.sh");
        for name in [STABLE_FEED, NIGHTLY_FEED] {
            assert!(
                publish.contains(name),
                "scripts/release/windows-feeds.sh publishes {name}"
            );
        }
        let signer_script = include_str!("../../../scripts/windows/sign-update.mjs");
        assert!(signer_script.contains(&format!(
            "{:?}",
            std::str::from_utf8(ENVELOPE_MAGIC).unwrap()
        )));
        assert_eq!(
            Feed::release(None).url(UpdateChannel::Nightly),
            "https://github.com/ardia-browser/ardia/releases/latest/download/windows-update-nightly.feed"
        );
        assert_eq!(
            Feed::release(Some("ftp://elsewhere/".to_owned())).base,
            RELEASE_FEED
        );
        assert_eq!(
            Feed::release(Some("http://127.0.0.1:8080/".to_owned())).base,
            "http://127.0.0.1:8080/"
        );
    }

    #[test]
    fn a_download_is_ready_only_at_the_signed_size_and_sha256() {
        let folder = tempfile::tempdir().unwrap();
        let installer = b"the real installer".to_vec();
        let feed = test_feed();
        let transport = serving(release("0.2.51-nightly.4", 7400, &installer));
        let Ok(Checked::Offer(offer)) =
            check(&*transport, &feed, &installed(7300), UpdateChannel::Nightly)
        else {
            panic!("the feed offers 7400");
        };
        std::fs::write(folder.path().join("Ardia-Setup-7000.exe"), b"old").unwrap();
        std::fs::write(folder.path().join("keep.txt"), b"not ours").unwrap();
        let ready = download(&*transport, &feed, &offer, folder.path()).unwrap();
        assert_eq!(ready.path, folder.path().join("Ardia-Setup-7400.exe"));
        assert_eq!(std::fs::read(&ready.path).unwrap(), installer);
        assert!(!folder.path().join("Ardia-Setup-7000.exe").exists());
        assert!(folder.path().join("keep.txt").exists());

        let swapped = serving(vec![(offer.url.clone(), reply(200, b"the fake installer"))]);
        std::fs::remove_file(&ready.path).unwrap();
        let abandoned = folder
            .path()
            .join("Ardia-Setup-7400-0123456789abcdef.exe.partial");
        std::fs::write(&abandoned, b"half an installer").unwrap();
        assert_eq!(
            download(&*swapped, &feed, &offer, folder.path()),
            Err(Failure::Checksum)
        );
        assert!(
            !abandoned.exists(),
            "a partial an interrupted download left is reclaimed before the retry"
        );
        let longer = serving(vec![(
            offer.url.clone(),
            reply(200, b"the real installer, and more"),
        )]);
        assert_eq!(
            download(&*longer, &feed, &offer, folder.path()),
            Err(Failure::Checksum)
        );
        let gone = serving(Vec::new());
        assert_eq!(
            download(&*gone, &feed, &offer, folder.path()),
            Err(Failure::Download("status 404".to_owned()))
        );
        let elsewhere = serving(vec![(offer.url.clone(), moved("https://evil.test/x.exe"))]);
        assert!(matches!(
            download(&*elsewhere, &feed, &offer, folder.path()),
            Err(Failure::Redirect(_))
        ));
        let left: Vec<_> = std::fs::read_dir(folder.path())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(left, vec![std::ffi::OsString::from("keep.txt")]);

        std::fs::write(installer_path(folder.path(), &offer), &installer).unwrap();
        let offline = StubTransport::new(Box::new(|_, _, _| {
            panic!("a verified copy isn't fetched again")
        }));
        assert!(download(&*offline, &feed, &offer, folder.path()).is_ok());
    }

    fn ready_in(folder: &Path) -> Ready {
        let transport = serving(release("0.2.51-nightly.4", 7400, b"installer"));
        let Session::Ready(ready) = run_session(
            &*transport,
            &test_feed(),
            &installed(7300),
            folder,
            UpdateChannel::Nightly,
            true,
        ) else {
            panic!("the session downloads the offer");
        };
        ready
    }

    #[test]
    fn only_the_verified_installer_itself_is_held_for_install() {
        let folder = tempfile::tempdir().unwrap();
        let ready = ready_in(folder.path());
        let held = hold(&ready, UpdateChannel::Nightly).unwrap();
        assert_eq!(held.ready(), &ready);
        assert_eq!(held.channel(), UpdateChannel::Nightly);
        drop(held);

        let linked = folder.path().join("linked.exe");
        std::fs::hard_link(&ready.path, &linked).unwrap();
        assert!(
            hold(&ready, UpdateChannel::Nightly).is_err(),
            "a file with a second link can change under another name"
        );
        std::fs::remove_file(&linked).unwrap();
        assert!(hold(&ready, UpdateChannel::Nightly).is_ok());

        std::fs::write(&ready.path, b"INSTALLER").unwrap();
        assert_eq!(
            hold(&ready, UpdateChannel::Nightly).err(),
            Some(Failure::Checksum)
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_the_installer_is_never_held() {
        let folder = tempfile::tempdir().unwrap();
        let ready = ready_in(folder.path());
        let real = folder.path().join("real.exe");
        std::fs::rename(&ready.path, &real).unwrap();
        std::os::unix::fs::symlink(&real, &ready.path).unwrap();
        assert_eq!(
            hold(&ready, UpdateChannel::Nightly).err(),
            Some(Failure::Checksum)
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_held_installer_cant_be_changed_or_removed_until_it_runs() {
        let folder = tempfile::tempdir().unwrap();
        let ready = ready_in(folder.path());
        let held = hold(&ready, UpdateChannel::Nightly).unwrap();
        assert!(
            std::fs::rename(folder.path(), folder.path().with_extension("moved")).is_err(),
            "the Updates folder it sits in can't be renamed away either"
        );
        assert!(OpenOptions::new().write(true).open(&ready.path).is_err());
        assert!(std::fs::remove_file(&ready.path).is_err());
        assert!(std::fs::rename(&ready.path, folder.path().join("moved.exe")).is_err());
        assert!(File::open(&ready.path).is_ok(), "reading it stays possible");
        drop(held);
        assert!(OpenOptions::new().write(true).open(&ready.path).is_ok());
    }

    #[test]
    fn a_session_without_downloads_only_reports_the_offer() {
        let folder = tempfile::tempdir().unwrap();
        let transport = serving(release("0.2.51-nightly.4", 7400, b"installer"));
        let session = run_session(
            &*transport,
            &test_feed(),
            &installed(7300),
            folder.path(),
            UpdateChannel::Nightly,
            false,
        );
        assert!(matches!(session, Session::Found(Offer { build: 7400, .. })));
        assert_eq!(transport.calls.lock().len(), 1);
        assert!(std::fs::read_dir(folder.path()).unwrap().next().is_none());
    }

    #[test]
    fn one_session_runs_at_a_time_and_keeps_its_download() {
        let folder = tempfile::tempdir().unwrap();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let files = release("0.2.51-nightly.4", 7400, b"installer");
        let transport = StubTransport::new(Box::new(move |_, url, _| {
            if url.ends_with(".feed") {
                release_rx.lock().recv().ok();
            }
            files
                .iter()
                .find(|(path, _)| path == url)
                .map_or_else(|| reply(404, b""), |(_, reply)| reply.clone())
        }));
        let backend = Backend::new(
            installed(7300),
            test_feed(),
            folder.path().to_path_buf(),
            transport,
        );
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let first = done_tx.clone();
        assert!(backend.begin(UpdateChannel::Nightly, true, move |session| {
            first.send(session).ok();
        }));
        assert!(backend.busy());
        assert!(
            !backend.begin(UpdateChannel::Nightly, true, move |session| {
                done_tx.send(session).ok();
            })
        );
        release_tx.send(()).unwrap();
        let session = done_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(session, Session::Ready(_)));
        assert!(!backend.busy());
        assert_eq!(
            backend
                .ready(UpdateChannel::Nightly)
                .map(|ready| ready.offer.build),
            Some(7400)
        );
        assert_eq!(
            backend.ready(UpdateChannel::Stable),
            None,
            "a nightly download is never offered on Stable"
        );
        backend.forget_ready_of(UpdateChannel::Nightly, 7300);
        backend.forget_ready_of(UpdateChannel::Stable, 7400);
        assert_eq!(
            backend
                .ready(UpdateChannel::Nightly)
                .map(|ready| ready.offer.build),
            Some(7400),
            "a failure for another build or channel keeps the newer download"
        );
        backend.forget_ready_of(UpdateChannel::Nightly, 7400);
        assert_eq!(backend.ready(UpdateChannel::Nightly), None);
    }

    #[test]
    fn the_reopen_waiter_hands_its_inputs_over_in_its_own_environment() {
        let program = r#"C:\Program Files\Ardia [x64]'s "quoted" $(folder)\ardia.exe"#;
        let waiter = reopen_waiter(Path::new(r"C:\Windows"), 4242, Path::new(program));
        assert_eq!(
            Path::new(waiter.get_program()),
            Path::new(r"C:\Windows")
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe")
        );
        assert_eq!(waiter.get_args().last(), Some(REOPEN_SCRIPT.as_ref()));
        assert!(
            !REOPEN_SCRIPT.contains("ardia.exe") && !REOPEN_SCRIPT.contains("4242"),
            "the program and the process handle never become script text"
        );
        assert!(
            !REOPEN_SCRIPT.contains("Start-Process") && !REOPEN_SCRIPT.contains("Wait-Process"),
            "it waits on the inherited handle, not a reusable process id, and starts the program by its literal path"
        );
        let cleared = REOPEN_SCRIPT.find("Remove-Item Env:").unwrap();
        let wait = REOPEN_SCRIPT.find("WaitOne").unwrap();
        assert!(
            cleared < wait,
            "the waiter's inputs are gone from its environment before anything it starts could inherit them"
        );
        let closed = REOPEN_SCRIPT.find("$exited.Dispose()").unwrap();
        let shutdown = REOPEN_SCRIPT.find("GetSystemMetrics(0x2000)").unwrap();
        let launch = REOPEN_SCRIPT.find("Process]::Start").unwrap();
        assert!(
            wait < closed && closed < shutdown && shutdown < launch,
            "the inherited handle is closed after the wait, so the reopened app never inherits it, and Windows ending the session is checked right before the launch"
        );
        let envs: Vec<_> = waiter.get_envs().collect();
        assert!(envs.contains(&(REOPEN_AFTER_ENV.as_ref(), Some("4242".as_ref()))));
        assert!(envs.contains(&(REOPEN_PROGRAM_ENV.as_ref(), Some(program.as_ref()))));
    }

    #[cfg(windows)]
    #[test]
    fn the_reopen_waiter_starts_a_bracketed_program_once_the_process_it_holds_is_gone() {
        use std::os::windows::io::{AsHandle, AsRawHandle};
        let system_root = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let folder = tempfile::tempdir().unwrap();
        let bracketed = folder.path().join("Ardia [x64]");
        std::fs::create_dir(&bracketed).unwrap();
        let program = bracketed.join("ardia.exe");
        std::fs::copy(system_root.join("System32").join("where.exe"), &program).unwrap();
        let mut gone = std::process::Command::new("cmd.exe")
            .args(["/c", "exit"])
            .spawn()
            .unwrap();
        gone.wait().unwrap();
        let exited = inheritable_exit_handle(gone.as_handle()).unwrap();
        let mut waiter = reopen_waiter(&system_root, exited.as_raw_handle() as u64, &program)
            .spawn()
            .unwrap();
        drop(exited);
        assert!(
            waiter.wait().unwrap().success(),
            "the waiter stops on any error, so it exits cleanly only once it started the program by its literal bracketed path"
        );
        let still_gone = inheritable_exit_handle(gone.as_handle()).unwrap();
        let mut missing = reopen_waiter(
            &system_root,
            still_gone.as_raw_handle() as u64,
            &bracketed.join("missing.exe"),
        );
        assert!(
            !missing.status().unwrap().success(),
            "a program that won't start fails the waiter"
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_reopen_waiter_holds_the_launch_until_the_process_it_inherited_exits() {
        use std::io::Write;
        use std::os::windows::io::{AsHandle, AsRawHandle};
        let system_root = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("ardia.exe");
        std::fs::copy(system_root.join("System32").join("where.exe"), &program).unwrap();
        let mut alive = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "set /p line="])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let exited = inheritable_exit_handle(alive.as_handle()).unwrap();
        let mut waiter = reopen_waiter(&system_root, exited.as_raw_handle() as u64, &program)
            .spawn()
            .unwrap();
        drop(exited);
        let held_until = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < held_until {
            assert!(
                waiter.try_wait().unwrap().is_none(),
                "the waiter blocks on the inherited handle while that process lives, instead of failing on a handle it never got"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        let mut input = alive.stdin.take().unwrap();
        input.write_all(b"done\r\n").unwrap();
        drop(input);
        alive.wait().unwrap();
        assert!(
            waiter.wait().unwrap().success(),
            "once that process exits the waiter starts the program and exits cleanly"
        );
    }

    #[test]
    fn update_settings_are_written_off_the_caller_in_order() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(PREFS_FILE);
        let mut prefs = Prefs::open(Some(path.clone()));
        assert_eq!(prefs.string("ACUpdateChannel"), None);
        for step in 0..50 {
            prefs.set("ACUpdateLastCheckMs", Value::from(step));
        }
        prefs.set("ACUpdateChannel", Value::from("nightly"));
        prefs.set("SUEnableAutomaticChecks", Value::from(false));
        assert!(
            prefs.flush(),
            "every queued setting is saved before the flush returns"
        );
        let reopened = Prefs::open(Some(path.clone()));
        assert_eq!(
            reopened.string("ACUpdateChannel").as_deref(),
            Some("nightly")
        );
        assert_eq!(reopened.flag("SUEnableAutomaticChecks"), Some(false));
        assert_eq!(
            reopened.string("ACUpdateLastCheckMs").as_deref(),
            Some("49"),
            "the last write wins"
        );
        let left: Vec<_> = std::fs::read_dir(folder.path())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(
            left,
            vec![std::ffi::OsString::from(PREFS_FILE)],
            "no staging file is left behind"
        );
        std::fs::write(&path, b"[1, 2]").unwrap();
        assert_eq!(Prefs::open(Some(path)).string("ACUpdateChannel"), None);
    }

    #[test]
    fn a_backlog_of_update_settings_is_saved_once_as_its_newest_snapshot() {
        let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let saved = Arc::new(Mutex::new(Vec::<Value>::new()));
        let seen = saved.clone();
        let mut prefs = Prefs {
            values: serde_json::Map::new(),
            writer: spawn_writer(move |text| {
                seen.lock().push(serde_json::from_str(text).unwrap());
                entered_tx.send(()).ok();
                release_rx.recv().ok();
            }),
        };
        prefs.set("ACUpdateLastCheckMs", Value::from(0));
        entered_rx.recv().unwrap();
        for step in 1..50 {
            prefs.set("ACUpdateLastCheckMs", Value::from(step));
        }
        prefs.set("ACUpdateChannel", Value::from("nightly"));
        release_tx.send(()).unwrap();
        release_tx.send(()).unwrap();
        assert!(prefs.flush_within(Duration::from_secs(60)));
        let saved = saved.lock();
        assert_eq!(
            saved.len(),
            2,
            "the writes queued behind a slow save collapse into one"
        );
        assert_eq!(
            saved[1],
            serde_json::json!({"ACUpdateLastCheckMs": 49, "ACUpdateChannel": "nightly"}),
            "only the newest snapshot is written"
        );
    }
}
