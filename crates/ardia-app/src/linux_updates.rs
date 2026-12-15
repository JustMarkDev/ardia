use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use ardia_crypto::RustCrypto;
use ardia_ui::host::UpdateChannel;
use ardia_update_core::{
    Channel, LINUX_UPDATE_PUBLIC_KEY, MAX_MANIFEST_BYTES, PUBLIC_KEY_BYTES, Package, PackageKind,
    SIGNATURE_BYTES, UpdateError, Version, verify_linux_manifest,
};
use sha2::{Digest, Sha256};

use crate::desktop_update_worker::{SignedAsset, UpdateWorker, download_signed, prune_entries};
pub use crate::linux_update_kind::manifest_name;
use crate::linux_update_kind::{
    self as kind, CPU, HELPER_NAME, InstallKind, MARKER_NAME, MAX_MARKER_BYTES, PackageManager,
    RpmRepositories,
};
use crate::net::Transport;
use crate::windows_updates::{Failure, RELEASE_FEED, fetch_capped};

pub const APPCAST: &str = "appcast.xml";
pub const RELEASE_DOWNLOADS: &str = "https://github.com/ardia-browser/ardia/releases/download/";
pub const DOWNLOADS_FOLDER: &str = "Updates";
pub const PREFS_FILE: &str = "update-settings.json";
pub const LAUNCHER: &str = "ardia-launch";
pub const LOCAL_FEED_PREFIX: &str = "http://127.0.0.1:";
pub const VERSIONS_TRIED: usize = 10;
pub const DNF_COMMANDS: [&str; 1] = ["/usr/bin/dnf"];
pub const ZYPPER_COMMANDS: [&str; 1] = ["/usr/bin/zypper"];
pub const KIND_DEADLINE: Duration = Duration::from_secs(10);
pub const INSTALL_DEADLINE: Duration = Duration::from_secs(10 * 60);
pub const PKEXEC_PATHS: [&str; 2] = ["/usr/bin/pkexec", "/bin/pkexec"];
pub const HELPER_PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";
pub const HELPER_REASONS: [&str; 10] = [
    "usage",
    "missing",
    "manifest",
    "signature",
    "notNewer",
    "kind",
    "checksum",
    "install",
    "busy",
    "timeout",
];
const DISCARDING_REASONS: [&str; 4] = ["signature", "checksum", "manifest", "notNewer"];
const MAX_HELPER_OUTPUT: u64 = 4096;
const MAX_REPOSITORY_FILE_BYTES: u64 = 64 * 1024;
const PARTIAL_SUFFIX: &str = ".partial";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feed {
    appcast: String,
    downloads: String,
    follows_redirects: bool,
    key: [u8; PUBLIC_KEY_BYTES],
}

impl Feed {
    pub fn release() -> Feed {
        Feed {
            appcast: format!("{RELEASE_FEED}{APPCAST}"),
            downloads: RELEASE_DOWNLOADS.to_owned(),
            follows_redirects: true,
            key: LINUX_UPDATE_PUBLIC_KEY,
        }
    }

    pub fn local(base: &str) -> Option<Feed> {
        let port = base.strip_prefix(LOCAL_FEED_PREFIX)?.strip_suffix('/')?;
        let valid = !port.is_empty()
            && port.len() <= 5
            && !port.starts_with('0')
            && port.bytes().all(|b| b.is_ascii_digit())
            && port.parse::<u32>().is_ok_and(|port| port <= 65535);
        valid.then(|| Feed {
            appcast: format!("{base}{APPCAST}"),
            downloads: base.to_owned(),
            follows_redirects: false,
            key: LINUX_UPDATE_PUBLIC_KEY,
        })
    }

    #[cfg(test)]
    pub fn signed_by(self, key: [u8; PUBLIC_KEY_BYTES]) -> Feed {
        Feed { key, ..self }
    }

    pub fn appcast_url(&self) -> &str {
        &self.appcast
    }

    pub fn asset_url(&self, version: &str, name: &str) -> String {
        format!("{}v{version}/{name}", self.downloads)
    }
}

pub fn signature_name(version: &str) -> String {
    format!("{}.sig", manifest_name(version))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Install {
    pub kind: InstallKind,
    pub manager: PackageManager,
    pub repositories: RpmRepositories,
}

impl Install {
    pub fn package_kind(&self) -> Option<PackageKind> {
        match self.kind {
            InstallKind::Deb => Some(PackageKind::Deb),
            InstallKind::Tarball => Some(PackageKind::Tarball),
            InstallKind::AppImage => Some(PackageKind::AppImage),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub version: String,
    pub manifest: Vec<u8>,
    pub signature: Vec<u8>,
    pub package: Option<Package>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checked {
    UpToDate { newer_than_latest: bool },
    Offer(Offer),
}

fn channel_names(channel: UpdateChannel) -> &'static [&'static str] {
    match channel {
        UpdateChannel::Stable => &[],
        UpdateChannel::Nightly => &["nightly"],
    }
}

pub fn listed_versions(xml: &str, channel: UpdateChannel) -> Vec<(Version, String)> {
    let mut listed: Vec<(Version, String)> =
        crate::update_cadence::feed_versions(xml, channel_names(channel))
            .into_iter()
            .filter_map(|text| Some((Version::parse(&text).ok()?, text)))
            .filter(|(version, _)| {
                channel == UpdateChannel::Nightly || version.channel() == Channel::Stable
            })
            .collect();
    listed.sort_by_key(|(version, _)| std::cmp::Reverse(*version));
    listed.dedup_by(|a, b| a.0 == b.0);
    listed
}

fn fetch_asset(
    transport: &dyn Transport,
    feed: &Feed,
    version: &str,
    name: &str,
    limit: usize,
) -> Result<Option<Vec<u8>>, Failure> {
    let (status, body) = fetch_capped(
        transport,
        feed.follows_redirects,
        &feed.asset_url(version, name),
        limit,
    )?;
    match status {
        404 => Ok(None),
        200..=299 => Ok(Some(body)),
        _ => Err(Failure::Status(status)),
    }
}

pub fn check(
    transport: &dyn Transport,
    feed: &Feed,
    installed: &str,
    channel: UpdateChannel,
    wanted: Option<PackageKind>,
) -> Result<Checked, Failure> {
    let installed = Version::parse(installed).map_err(Failure::Refused)?;
    let (status, body) = fetch_capped(
        transport,
        feed.follows_redirects,
        feed.appcast_url(),
        crate::update_cadence::FEED_LIMIT,
    )?;
    if !(200..300).contains(&status) {
        return Err(Failure::Status(status));
    }
    let xml = std::str::from_utf8(&body)
        .ok()
        .filter(|xml| crate::update_cadence::feed_complete(xml))
        .ok_or(Failure::Refused(UpdateError::Manifest))?;
    let listed = listed_versions(xml, channel);
    let newer_than_latest = listed
        .first()
        .is_some_and(|(latest, _)| *latest < installed);
    let newer: Vec<&String> = listed
        .iter()
        .filter(|(version, _)| *version > installed)
        .map(|(_, version)| version)
        .collect();
    for version in newer.iter().take(VERSIONS_TRIED) {
        let Some(manifest) = fetch_asset(
            transport,
            feed,
            version,
            &manifest_name(version),
            MAX_MANIFEST_BYTES,
        )?
        else {
            continue;
        };
        let Some(signature) = fetch_asset(
            transport,
            feed,
            version,
            &signature_name(version),
            SIGNATURE_BYTES,
        )?
        else {
            continue;
        };
        let verified = verify_linux_manifest::<RustCrypto>(&feed.key, &manifest, &signature, CPU)
            .map_err(Failure::Refused)?;
        if verified.version != version.as_str() {
            return Err(Failure::Refused(UpdateError::Manifest));
        }
        let package = wanted.and_then(|kind| verified.package(kind));
        return Ok(Checked::Offer(Offer {
            version: (*version).clone(),
            manifest,
            signature,
            package,
        }));
    }
    if newer.len() > VERSIONS_TRIED {
        return Err(Failure::Refused(UpdateError::Manifest));
    }
    Ok(Checked::UpToDate { newer_than_latest })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ready {
    pub offer: Offer,
    pub kind: PackageKind,
    pub folder: PathBuf,
}

fn holds(path: &Path, package: &Package) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let plain = file
        .metadata()
        .is_ok_and(|info| info.is_file() && info.nlink() == 1 && info.len() == package.size);
    let mut hasher = Sha256::new();
    plain
        && std::io::copy(&mut file, &mut hasher).is_ok()
        && hasher.finalize()[..] == package.sha256
}

fn write_whole(folder: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let partial = folder.join(format!(
        "{name}.{}{PARTIAL_SUFFIX}",
        uuid::Uuid::new_v4().simple()
    ));
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&partial)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&partial, folder.join(name)));
    if written.is_err() {
        std::fs::remove_file(&partial).ok();
    }
    written
}

fn version_folder(root: &Path, version: &str) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::create_dir_all(root)?;
    let folder = root.join(version);
    match std::fs::DirBuilder::new().mode(0o700).create(&folder) {
        Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    let plain = std::fs::symlink_metadata(&folder).is_ok_and(|info| info.is_dir());
    if !plain {
        return Err(std::io::Error::other(
            "the update folder isn't a plain folder",
        ));
    }
    if let Ok(entries) = std::fs::read_dir(&folder) {
        for entry in entries.flatten() {
            let abandoned = entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.ends_with(PARTIAL_SUFFIX));
            if abandoned {
                std::fs::remove_file(entry.path()).ok();
            }
        }
    }
    Ok(folder)
}

pub fn download(
    transport: &dyn Transport,
    feed: &Feed,
    offer: &Offer,
    root: &Path,
) -> Result<Ready, Failure> {
    download_with_progress(transport, feed, offer, root, &mut |_, _| {})
}

pub fn download_with_progress(
    transport: &dyn Transport,
    feed: &Feed,
    offer: &Offer,
    root: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Ready, Failure> {
    let io = |error: std::io::Error| Failure::Download(error.to_string());
    let package = offer.package.ok_or(Failure::Refused(UpdateError::Kind))?;
    let folder = version_folder(root, &offer.version).map_err(io)?;
    write_whole(&folder, &manifest_name(&offer.version), &offer.manifest).map_err(io)?;
    write_whole(&folder, &signature_name(&offer.version), &offer.signature).map_err(io)?;
    let name = package.kind.package_name_for(&offer.version, CPU);
    let path = folder.join(&name);
    if !holds(&path, &package) {
        let partial = folder.join(format!(
            "{name}.{}{PARTIAL_SUFFIX}",
            uuid::Uuid::new_v4().simple()
        ));
        let url = feed.asset_url(&offer.version, &name);
        let asset = SignedAsset::new(&url, package.size, &package.sha256, feed.follows_redirects);
        download_signed(transport, &asset, &partial, &path, progress)?;
    }
    prune_entries(root, Some(&folder), true, |name| {
        Version::parse(name).is_ok()
    });
    Ok(Ready {
        offer: offer.clone(),
        kind: package.kind,
        folder,
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HelperRun {
    pub launched: bool,
    pub timed_out: bool,
    pub exit: Option<i32>,
    pub last_line: String,
}

pub fn run_helper(command: &mut Command, deadline: Duration) -> HelperRun {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let Ok(mut child) = crate::spawn::spawn(command) else {
        return HelperRun::default();
    };
    let reader = child.stdout.take().map(|stdout| {
        let carried = crate::counted::carried();
        std::thread::spawn(move || {
            let _counting = carried.enter();
            let mut stdout = stdout;
            let mut kept = String::new();
            let _ = (&mut stdout)
                .take(MAX_HELPER_OUTPUT)
                .read_to_string(&mut kept);
            let _ = std::io::copy(&mut stdout, &mut std::io::sink());
            kept
        })
    });
    let pid = child.id() as libc::pid_t;
    let (exited_tx, exited) = std::sync::mpsc::channel();
    let carried = crate::counted::carried();
    std::thread::spawn(move || {
        let _counting = carried.enter();
        wait_without_reaping(pid);
        exited_tx.send(()).ok();
    });
    let exit = exited
        .recv_timeout(deadline)
        .ok()
        .and_then(|()| child.wait().ok());
    let (exit, timed_out) = match exit {
        Some(status) => (Some(status), false),
        None if child.kill().is_ok() => {
            let _ = child.wait();
            (None, true)
        }
        None => (child.wait().ok(), false),
    };
    let output = reader
        .filter(|_| !timed_out)
        .and_then(|reader| reader.join().ok())
        .unwrap_or_default();
    HelperRun {
        launched: true,
        timed_out,
        exit: exit.and_then(|status| status.code()),
        last_line: output
            .lines()
            .rev()
            .find(|line| !line.is_empty())
            .unwrap_or("")
            .to_owned(),
    }
}

fn wait_without_reaping(pid: libc::pid_t) {
    loop {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let waited = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if waited == 0 || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
        {
            return;
        }
    }
}

pub fn helper_env(read: impl Fn(&str) -> Option<String>) -> Vec<(&'static str, String)> {
    let absolute = |name: &str| read(name).filter(|value| value.starts_with('/'));
    let mut env = vec![("PATH", HELPER_PATH.to_owned()), ("LC_ALL", "C".to_owned())];
    if let Some(appimage) = absolute("APPIMAGE") {
        env.push(("APPIMAGE", appimage));
        if let Some(mount) = absolute("APPDIR") {
            env.push(("APPDIR", mount));
        }
    }
    if let Some(flatpak) = read("FLATPAK_ID").filter(|id| !id.is_empty()) {
        env.push(("FLATPAK_ID", flatpak));
    }
    env
}

fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

fn read_kind_with(helper: &Path, env: &[(&'static str, String)]) -> InstallKind {
    if !executable(helper) {
        return InstallKind::Unsupported("noHelper".to_owned());
    }
    let mut command = Command::new(helper);
    command.arg("kind").env_clear().envs(env.iter().cloned());
    let run = run_helper(&mut command, KIND_DEADLINE);
    if run.timed_out || run.exit != Some(0) {
        return InstallKind::HelperFailed;
    }
    kind::read_kind(&run.last_line)
}

fn read_capped(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(limit)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

fn any_executable(paths: &[&str]) -> bool {
    paths.iter().any(|path| executable(Path::new(path)))
}

fn repository_enabled_in(path: &str) -> bool {
    read_capped(Path::new(path), MAX_REPOSITORY_FILE_BYTES)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .is_some_and(|text| kind::repository_enabled(&text))
}

pub fn read_install(lib_dir: Option<&Path>, env: &[(&'static str, String)]) -> Install {
    let kind = match lib_dir {
        Some(dir) => read_kind_with(&dir.join(HELPER_NAME), env),
        None => InstallKind::Unsupported("noHelper".to_owned()),
    };
    let manager = match (&kind, lib_dir) {
        (InstallKind::Managed, Some(dir)) => kind::read_marker(
            read_capped(&dir.join(MARKER_NAME), MAX_MARKER_BYTES as u64 + 1).as_deref(),
        ),
        _ => PackageManager::Package,
    };
    let repositories = if manager == PackageManager::Rpm {
        RpmRepositories {
            dnf: any_executable(&DNF_COMMANDS) && repository_enabled_in(kind::DNF_REPOSITORY_FILE),
            zypper: any_executable(&ZYPPER_COMMANDS)
                && repository_enabled_in(kind::ZYPPER_REPOSITORY_FILE),
        }
    } else {
        RpmRepositories::NONE
    };
    Install {
        kind,
        manager,
        repositories,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Installed {
    Done,
    Failed(&'static str),
}

pub fn install_outcome(version: &str, run: &HelperRun, through_pkexec: bool) -> Installed {
    if !run.launched {
        return Installed::Failed("install");
    }
    if run.timed_out {
        return Installed::Failed("timeout");
    }
    if run.exit == Some(0) && run.last_line == format!("installed {version}") {
        return Installed::Done;
    }
    if let Some(reason) = run
        .last_line
        .strip_prefix("failed ")
        .and_then(|reason| HELPER_REASONS.into_iter().find(|known| *known == reason))
    {
        return Installed::Failed(reason);
    }
    match run.exit {
        Some(126) if through_pkexec => return Installed::Failed("cancelled"),
        Some(127) if through_pkexec => return Installed::Failed("polkit"),
        _ => {}
    }
    Installed::Failed("install")
}

pub fn discards_download(installed: &Installed) -> bool {
    match installed {
        Installed::Done => true,
        Installed::Failed(reason) => DISCARDING_REASONS.contains(reason),
    }
}

pub fn install(helper: &Path, ready: &Ready, env: &[(&'static str, String)]) -> Installed {
    let through_pkexec = ready.kind != PackageKind::AppImage;
    let mut command = if through_pkexec {
        let Some(pkexec) = PKEXEC_PATHS
            .iter()
            .map(Path::new)
            .find(|path| executable(path))
        else {
            return Installed::Failed("polkit");
        };
        let mut command = Command::new(pkexec);
        command.arg("--disable-internal-agent").arg(helper);
        command.env_clear().envs(
            env.iter()
                .filter(|(name, _)| matches!(*name, "PATH" | "LC_ALL"))
                .cloned(),
        );
        command
    } else {
        let mut command = Command::new(helper);
        command.env_clear().envs(env.iter().cloned());
        command
    };
    command.arg("install").arg(&ready.folder);
    let installed = install_outcome(
        &ready.offer.version,
        &run_helper(&mut command, INSTALL_DEADLINE),
        through_pkexec,
    );
    if discards_download(&installed) {
        std::fs::remove_dir_all(&ready.folder).ok();
    }
    installed
}

pub fn relaunch_program(
    lib_dir: Option<&Path>,
    kind: PackageKind,
    env: &[(&'static str, String)],
) -> Option<PathBuf> {
    if kind == PackageKind::AppImage {
        return env
            .iter()
            .find(|(name, _)| *name == "APPIMAGE")
            .map(|(_, path)| PathBuf::from(path));
    }
    lib_dir
        .map(|dir| dir.join(LAUNCHER))
        .filter(|launcher| executable(launcher))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Session {
    UpToDate { newer_than_latest: bool },
    Found(Offer),
    Ready(Ready),
    Failed(Failure),
}

pub struct SessionRequest<'a> {
    pub feed: &'a Feed,
    pub install: &'a Install,
    pub installed: &'a str,
    pub downloads: &'a Path,
    pub channel: UpdateChannel,
    pub fetch_package: bool,
}

pub fn run_session(
    transport: &dyn Transport,
    feed: &Feed,
    install: &Install,
    installed: &str,
    downloads: &Path,
    channel: UpdateChannel,
    fetch_package: bool,
) -> Session {
    let request = SessionRequest {
        feed,
        install,
        installed,
        downloads,
        channel,
        fetch_package,
    };
    run_session_with_progress(transport, &request, &mut |_, _, _| {})
}

pub fn run_session_with_progress(
    transport: &dyn Transport,
    request: &SessionRequest<'_>,
    progress: &mut dyn FnMut(&Offer, u64, u64),
) -> Session {
    match check(
        transport,
        request.feed,
        request.installed,
        request.channel,
        request.install.package_kind(),
    ) {
        Err(failure) => Session::Failed(failure),
        Ok(Checked::UpToDate { newer_than_latest }) => Session::UpToDate { newer_than_latest },
        Ok(Checked::Offer(offer)) if !request.fetch_package || offer.package.is_none() => {
            Session::Found(offer)
        }
        Ok(Checked::Offer(offer)) => {
            let total = offer.package.map_or(0, |package| package.size);
            progress(&offer, 0, total);
            match download_with_progress(
                transport,
                request.feed,
                &offer,
                request.downloads,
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
    feed: Feed,
    lib_dir: Option<PathBuf>,
    env: Vec<(&'static str, String)>,
    downloads: PathBuf,
    transport: Arc<dyn Transport>,
    worker: UpdateWorker<Ready, Install>,
}

impl Backend {
    pub fn new(
        feed: Feed,
        lib_dir: Option<PathBuf>,
        env: Vec<(&'static str, String)>,
        downloads: PathBuf,
        transport: Arc<dyn Transport>,
    ) -> Backend {
        Backend {
            feed,
            lib_dir,
            env,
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

    pub fn forget_ready(&self) {
        self.worker.forget_ready(|_, _| true);
    }

    pub fn forget_ready_of(&self, channel: UpdateChannel, version: &str) {
        self.worker
            .forget_ready(|from, ready| from == channel && ready.offer.version == version);
    }

    pub fn install_read(&self) -> Option<Install> {
        self.worker.state().lock().install.clone()
    }

    pub fn feed_url(&self) -> String {
        self.feed.appcast_url().to_owned()
    }

    fn install(&self) -> Install {
        if let Some(known) = self.install_read() {
            return known;
        }
        let read = read_install(self.lib_dir.as_deref(), &self.env);
        if read.kind != InstallKind::HelperFailed {
            self.worker.state().lock().install = Some(read.clone());
        }
        read
    }

    pub fn begin(
        &self,
        channel: UpdateChannel,
        installed: String,
        fetch_package: bool,
        finish: impl FnOnce(Install, Session) + Send + 'static,
    ) -> bool {
        let done = move |_, install, session| finish(install, session);
        self.begin_with_progress(channel, installed, fetch_package, |_, _, _| {}, done)
            .is_some()
    }

    pub fn begin_with_progress(
        &self,
        channel: UpdateChannel,
        installed: String,
        fetch_package: bool,
        mut progress: impl FnMut(&Offer, u64, u64) + Send + 'static,
        finish: impl FnOnce(u64, Install, Session) + Send + 'static,
    ) -> Option<u64> {
        let me = self.clone();
        self.worker.begin(
            "linux-update",
            "couldn't start the Linux update check",
            move || {
                let install = me.install();
                let request = SessionRequest {
                    feed: &me.feed,
                    install: &install,
                    installed: &installed,
                    downloads: &me.downloads,
                    channel,
                    fetch_package,
                };
                let session = run_session_with_progress(&*me.transport, &request, &mut progress);
                (install, session)
            },
            move |(_, session), slot| match session {
                Session::Ready(ready) => *slot = Some((channel, ready.clone())),
                Session::UpToDate { .. } => *slot = None,
                Session::Found(offer) => {
                    slot.take_if(|(from, ready)| {
                        *from != channel || ready.offer.version != offer.version
                    });
                }
                Session::Failed(_) => {}
            },
            move |session_id, (install, session)| finish(session_id, install, session),
        )
    }

    pub fn install_ready(
        &self,
        ready: Ready,
        finish: impl FnOnce(Installed) + Send + 'static,
    ) -> bool {
        let Some(helper) = self.lib_dir.as_ref().map(|dir| dir.join(HELPER_NAME)) else {
            return false;
        };
        let env = self.env.clone();
        self.worker.start(
            "linux-update-install",
            "couldn't start the Linux update install",
            move || finish(install(&helper, &ready, &env)),
        )
    }

    pub fn install_handled(&self) {
        self.worker.finish_install();
    }

    pub fn relaunch_program(&self, kind: PackageKind) -> Option<PathBuf> {
        relaunch_program(self.lib_dir.as_deref(), kind, &self.env)
    }
}

#[cfg(test)]
#[path = "linux_updates_tests.rs"]
mod tests;
