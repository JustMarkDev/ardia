use crate::{App, AppContext as _, Global, HotReloadGeneration, Task};
use anyhow::{Context as _, Result};
use async_tungstenite::tungstenite::Message;
use dioxus_devtools_types::DevserverMsg;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{LazyLock, Mutex},
    time::Instant,
};
use subsecond::JumpTable;

#[allow(missing_docs)]
#[unsafe(no_mangle)]
#[inline(never)]
pub extern "C" fn ardia_hot_anchor() {}

pub(crate) const SOCKET_ENV: &str = "ARDIA_HOT_RELOAD_SOCKET";

type MergedTable = HashMap<u64, u64>;

static MERGED: LazyLock<Mutex<MergedTable>> = LazyLock::new(Default::default);

#[cfg(unix)]
static SESSION: Mutex<Option<PathBuf>> = Mutex::new(None);

struct HotReload {
    _tasks: Vec<Task<()>>,
}

impl Global for HotReload {}

pub(crate) fn host_anchor() -> u64 {
    std::hint::black_box(ardia_hot_anchor as extern "C" fn()) as usize as u64
}

pub(crate) fn init(cx: &mut App) {
    if cx.has_global::<HotReload>() {
        return;
    }
    let reference = subsecond::aslr_reference();
    let mut tasks = Vec::new();
    if let Some(path) = std::env::var_os(SOCKET_ENV).filter(|path| !path.is_empty()) {
        tasks.extend(connect_socket(cx, PathBuf::from(path)));
    }
    if let Some(task) = connect_devserver(cx, reference) {
        tasks.push(task);
    }
    if tasks.is_empty() {
        log::warn!(
            "GPUI hot reload is enabled, but neither {SOCKET_ENV} nor a dx development server \
             was found. Launch through scripts/dev-hot or `dx serve --hot-patch` to hot reload."
        );
        return;
    }
    cx.set_global(HotReload { _tasks: tasks });
}

fn connect_devserver(cx: &mut App, reference: usize) -> Option<Task<()>> {
    let (Some(address), Some(endpoint)) = (
        dioxus_cli_config::devserver_raw_addr(),
        dioxus_cli_config::devserver_ws_endpoint(),
    ) else {
        return None;
    };
    let build_id = dioxus_cli_config::build_id();
    let process_id = std::process::id();
    let endpoint =
        format!("{endpoint}?aslr_reference={reference}&build_id={build_id}&pid={process_id}");
    let (sender, receiver) = async_channel::bounded(16);
    let connection = cx.background_spawn(async move {
        if let Err(error) = receive_patches(address, endpoint, build_id, process_id, sender).await {
            log::error!("GPUI hot reload disconnected: {error:#}. Restart dx serve to reconnect.");
        }
    });
    Some(cx.spawn(async move |cx| {
        let _connection = connection;
        while let Ok(table) = receiver.recv().await {
            cx.update(|cx| match unsafe { subsecond::apply_patch(table) } {
                Ok(()) => {
                    absorb_committed_table();
                    let generation = cx.hot_reload_windows();
                    log::info!("GPUI hot reload applied (generation {generation})");
                }
                Err(error) => log::error!("GPUI hot reload failed: {error}"),
            });
        }
    }))
}

fn absorb_committed_table() {
    let Some(table) = (unsafe { subsecond::get_jump_table() }) else {
        return;
    };
    let mut merged = MERGED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    #[cfg(target_os = "macos")]
    let earlier_only = merged.keys().any(|key| !table.map.contains_key(key));
    merged.extend(table.map.iter().map(|(base, patch)| (*base, *patch)));
    #[cfg(target_os = "macos")]
    if earlier_only && let Err(error) = macos::commit(&merged) {
        log::error!("GPUI hot reload could not keep earlier patches live: {error:#}");
    }
    #[cfg(target_os = "macos")]
    macos::refresh_registered(&merged);
}

async fn receive_patches(
    address: SocketAddr,
    endpoint: String,
    build_id: u64,
    process_id: u32,
    sender: async_channel::Sender<JumpTable>,
) -> Result<()> {
    let stream = smol::net::TcpStream::connect(address)
        .await
        .context("connecting to the dx development server")?;
    let (mut websocket, _) = async_tungstenite::client_async(endpoint, stream)
        .await
        .context("opening the dx development websocket")?;
    log::info!("GPUI hot reload connected");

    while let Some(message) = websocket.next().await {
        match message.context("reading the dx development websocket")? {
            Message::Text(text) => {
                let message = serde_json::from_str::<DevserverMsg>(&text)
                    .context("decoding a dx development message")?;
                if let Some(table) = patch_for_process(message, build_id, process_id)
                    && sender.send(table).await.is_err()
                {
                    return Ok(());
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    log::info!("GPUI hot reload disconnected");
    Ok(())
}

fn patch_for_process(message: DevserverMsg, build_id: u64, process_id: u32) -> Option<JumpTable> {
    match message {
        DevserverMsg::HotReload(message)
            if message.for_build_id == Some(build_id) && message.for_pid == Some(process_id) =>
        {
            message.jump_table
        }
        DevserverMsg::FullReloadCommand => {
            log::warn!("GPUI hot reload requires a full application restart");
            None
        }
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(crate) struct PatchPayload {
    pub(crate) lib: PathBuf,
    pub(crate) aslr_reference: u64,
    pub(crate) new_base_address: u64,
    #[serde(default)]
    pub(crate) map: Vec<(u64, u64)>,
    #[serde(default)]
    pub(crate) got_fixups: Vec<(u64, u64)>,
    #[serde(default)]
    pub(crate) tlv_syncs: Vec<(u64, u64)>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Incoming {
    Patch(PatchPayload),
    ReloadWindows,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Command {
    Apply(Incoming),
    Invalid(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Outgoing {
    Hello {
        pid: u32,
        anchor_addr: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image_uuid: Option<String>,
    },
    Ack {
        ok: bool,
        apply_ms: f64,
        generation: u64,
        error: Option<String>,
    },
}

pub(crate) fn decode(line: &str) -> Command {
    match serde_json::from_str::<Incoming>(line) {
        Ok(incoming) => Command::Apply(incoming),
        Err(error) => Command::Invalid(format!("decoding a hot reload message: {error}")),
    }
}

pub(crate) fn merge_patch(
    previous: &MergedTable,
    map: &[(u64, u64)],
    host_slide: u64,
    patch_slide: u64,
) -> MergedTable {
    let mut merged = previous.clone();
    merged.extend(map.iter().map(|(base, patch)| {
        (
            base.wrapping_add(host_slide),
            patch.wrapping_add(patch_slide),
        )
    }));
    merged
}

pub(crate) fn resolve(merged: &MergedTable, address: u64) -> u64 {
    merged.get(&address).copied().unwrap_or(address)
}

fn current_generation(cx: &App) -> u64 {
    cx.try_global::<HotReloadGeneration>()
        .map_or(0, |generation| generation.0)
}

pub(crate) fn handle(cx: &mut App, command: Command) -> Outgoing {
    let started = Instant::now();
    let outcome = match command {
        Command::Apply(Incoming::ReloadWindows) => Ok(()),
        Command::Apply(Incoming::Patch(payload)) => apply_patch(&payload),
        Command::Invalid(error) => Err(error),
    };
    let (ok, generation, error) = match outcome {
        Ok(()) => (true, cx.hot_reload_windows(), None),
        Err(error) => {
            log::error!("GPUI hot reload failed: {error}");
            (false, current_generation(cx), Some(error))
        }
    };
    Outgoing::Ack {
        ok,
        apply_ms: started.elapsed().as_secs_f64() * 1000.0,
        generation,
        error,
    }
}

#[cfg(target_os = "macos")]
fn apply_patch(payload: &PatchPayload) -> Result<(), String> {
    macos::apply(payload).map_err(|error| format!("{error:#}"))
}

#[cfg(not(target_os = "macos"))]
fn apply_patch(payload: &PatchPayload) -> Result<(), String> {
    Err(format!(
        "hot patch {} was not applied: patches over {SOCKET_ENV} are only supported on macOS",
        payload.lib.display()
    ))
}

#[cfg(target_os = "macos")]
pub(crate) fn image_uuid() -> Option<String> {
    const LC_UUID: u32 = 0x1b;
    let header = unsafe { libc::_dyld_get_image_header(0) };
    if header.is_null() {
        return None;
    }
    let header = header.cast::<u8>();
    let read = |offset: usize| unsafe { header.add(offset).cast::<u32>().read_unaligned() };
    let commands = read(16) as usize;
    let mut offset = 32;
    for _ in 0..commands {
        let (command, size) = (read(offset), read(offset + 4) as usize);
        if command == LC_UUID {
            let bytes = unsafe { std::slice::from_raw_parts(header.add(offset + 8), 16) };
            return Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect());
        }
        if size == 0 {
            return None;
        }
        offset += size;
    }
    None
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) fn image_uuid() -> Option<String> {
    None
}

#[cfg(unix)]
fn effective_uid() -> u32 {
    unsafe { libc::geteuid() }
}

#[cfg(unix)]
pub(crate) fn private_session(socket: &std::path::Path) -> Result<PathBuf> {
    use std::os::unix::fs::MetadataExt as _;
    let folder = socket
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .with_context(|| format!("{} has no folder", socket.display()))?;
    let metadata = std::fs::symlink_metadata(folder)
        .with_context(|| format!("reading {}", folder.display()))?;
    if !metadata.is_dir() || metadata.uid() != effective_uid() || metadata.mode() & 0o077 != 0 {
        anyhow::bail!(
            "{} must be a folder only this user can open (mode 0700), so no other account can \
             claim the hot reload socket or stage a patch; launch through scripts/dev-hot",
            folder.display()
        );
    }
    folder
        .canonicalize()
        .with_context(|| format!("resolving {}", folder.display()))
}

#[cfg(all(unix, any(target_os = "macos", test)))]
pub(crate) fn staged_in_session(lib: &std::path::Path, session: &std::path::Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt as _;
    let metadata =
        std::fs::symlink_metadata(lib).with_context(|| format!("reading {}", lib.display()))?;
    if !metadata.is_file() || metadata.uid() != effective_uid() {
        anyhow::bail!(
            "{} is not a regular file this user owns, so it was not loaded",
            lib.display()
        );
    }
    let real = lib
        .canonicalize()
        .with_context(|| format!("resolving {}", lib.display()))?;
    if !real.starts_with(session) {
        anyhow::bail!(
            "{} is outside the private hot reload folder {}, so it was not loaded",
            lib.display(),
            session.display()
        );
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn session_patch_check(lib: &std::path::Path) -> Result<()> {
    let session = SESSION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
        .context("no private hot reload session is connected")?;
    staged_in_session(lib, &session)
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn peer_uid(fd: std::os::fd::RawFd) -> Option<u32> {
    let mut uid = 0;
    let mut gid = 0;
    (unsafe { libc::getpeereid(fd, &mut uid, &mut gid) } == 0).then_some(uid)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn peer_uid(fd: std::os::fd::RawFd) -> Option<u32> {
    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let found = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credentials as *mut libc::ucred).cast(),
            &mut length,
        )
    } == 0;
    found.then_some(credentials.uid)
}

#[cfg(all(
    unix,
    not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "linux",
        target_os = "android"
    ))
))]
fn peer_uid(_: std::os::fd::RawFd) -> Option<u32> {
    None
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn refresh_slots(slots: &[(u64, u64)], merged: &MergedTable) -> Vec<(u64, u64)> {
    slots
        .iter()
        .map(|(slot, target)| (*slot, resolve(merged, *target)))
        .collect()
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{
        MERGED, MergedTable, PatchPayload, host_anchor, merge_patch, refresh_slots,
        session_patch_check,
    };
    use anyhow::{Context as _, Result, anyhow, bail};
    use std::sync::{LazyLock, Mutex};
    use std::{
        ffi::{CStr, CString, c_char, c_int, c_void},
        os::unix::ffi::OsStrExt as _,
        path::Path,
    };
    use subsecond::JumpTable;

    const RTLD_NOW: c_int = 0x2;
    const RTLD_LOCAL: c_int = 0x4;
    const TLV_DESCRIPTOR_BYTES: usize = 24;

    unsafe extern "C" {
        fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlerror() -> *const c_char;
    }

    fn last_error() -> String {
        let error = unsafe { dlerror() };
        if error.is_null() {
            "unknown dyld error".into()
        } else {
            unsafe { CStr::from_ptr(error) }
                .to_string_lossy()
                .into_owned()
        }
    }

    fn open(path: &Path) -> Result<*mut c_void> {
        let path_c = CString::new(path.as_os_str().as_bytes())
            .with_context(|| format!("patch path {} contains a NUL byte", path.display()))?;
        let handle = unsafe { dlopen(path_c.as_ptr(), RTLD_NOW | RTLD_LOCAL) };
        if handle.is_null() {
            bail!("dlopen {} failed: {}", path.display(), last_error());
        }
        Ok(handle)
    }

    fn symbol(handle: *mut c_void, name: &CStr) -> Result<u64> {
        let address = unsafe { dlsym(handle, name.as_ptr()) };
        if address.is_null() {
            bail!(
                "symbol {} is missing: {}",
                name.to_string_lossy(),
                last_error()
            );
        }
        Ok(address as usize as u64)
    }

    static SLOTS: LazyLock<Mutex<Vec<(u64, u64)>>> = LazyLock::new(Default::default);

    pub(super) fn apply(payload: &PatchPayload) -> Result<()> {
        session_patch_check(&payload.lib)?;
        let handle = open(&payload.lib)?;
        let patch_anchor = symbol(handle, c"ardia_hot_anchor").with_context(|| {
            format!("{} does not export ardia_hot_anchor", payload.lib.display())
        })?;
        let patch_slide = patch_anchor.wrapping_sub(payload.new_base_address);
        let host_slide = host_anchor().wrapping_sub(payload.aslr_reference);
        let mut merged = MERGED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let candidate = merge_patch(&merged, &payload.map, host_slide, patch_slide);
        let fresh: Vec<(u64, u64)> = payload
            .got_fixups
            .iter()
            .map(|(slot, target)| {
                (
                    slot.wrapping_add(patch_slide),
                    target.wrapping_add(host_slide),
                )
            })
            .collect();
        write_slots(&refresh_slots(&fresh, &candidate));
        for (patch_tlv, base_tlv) in &payload.tlv_syncs {
            let source = base_tlv.wrapping_add(host_slide) as usize as *const u8;
            let destination = patch_tlv.wrapping_add(patch_slide) as usize as *mut u8;
            unsafe { std::ptr::copy_nonoverlapping(source, destination, TLV_DESCRIPTOR_BYTES) };
        }
        commit(&candidate)?;
        SLOTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .extend(fresh);
        refresh_registered(&candidate);
        *merged = candidate;
        Ok(())
    }

    pub(super) fn refresh_registered(merged: &MergedTable) {
        let slots = SLOTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        write_slots(&refresh_slots(&slots, merged));
    }

    fn write_slots(values: &[(u64, u64)]) {
        for (slot, value) in values {
            unsafe { (*slot as usize as *mut u64).write_volatile(*value) };
        }
    }

    pub(super) fn commit(merged: &MergedTable) -> Result<()> {
        let reference = subsecond::aslr_reference();
        if reference == 0 {
            bail!("the host executable does not export main, so patches cannot be committed");
        }
        let executable = std::env::current_exe().context("locating the host executable")?;
        let host = open(&executable)?;
        let main = symbol(host, c"main")?;
        if main != reference as u64 {
            bail!(
                "{} resolved to a different image than the running executable",
                executable.display()
            );
        }
        let table = JumpTable {
            lib: executable,
            map: merged.iter().map(|(base, patch)| (*base, *patch)).collect(),
            aslr_reference: main,
            new_base_address: main,
            ifunc_count: 0,
        };
        unsafe { subsecond::apply_patch(table) }.map_err(|error| anyhow!("{error}"))
    }
}

#[cfg(unix)]
fn connect_socket(cx: &mut App, path: PathBuf) -> Vec<Task<()>> {
    let (sender, receiver) =
        async_channel::bounded::<(Command, async_channel::Sender<Outgoing>)>(16);
    let hello = Outgoing::Hello {
        pid: std::process::id(),
        anchor_addr: host_anchor(),
        image_uuid: image_uuid(),
    };
    let connection = cx.background_spawn(async move {
        match serve_socket(path.clone(), hello, sender).await {
            Ok(()) => log::info!("GPUI hot reload socket {} closed", path.display()),
            Err(error) => log::error!(
                "GPUI hot reload socket {} disconnected: {error:#}",
                path.display()
            ),
        }
    });
    let foreground = cx.spawn(async move |cx| {
        while let Ok((command, reply)) = receiver.recv().await {
            let ack = cx.update(|cx| handle(cx, command));
            if reply.send(ack).await.is_err() {
                break;
            }
        }
    });
    vec![connection, foreground]
}

#[cfg(not(unix))]
fn connect_socket(_: &mut App, path: PathBuf) -> Vec<Task<()>> {
    log::warn!(
        "{SOCKET_ENV}={} is ignored: the hot reload socket needs Unix domain sockets",
        path.display()
    );
    Vec::new()
}

#[cfg(unix)]
pub(crate) async fn serve_socket(
    path: PathBuf,
    hello: Outgoing,
    commands: async_channel::Sender<(Command, async_channel::Sender<Outgoing>)>,
) -> Result<()> {
    use smol::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

    async fn write_line(
        stream: &mut smol::net::unix::UnixStream,
        message: &Outgoing,
    ) -> Result<()> {
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        stream
            .write_all(&line)
            .await
            .context("writing to the hot reload socket")?;
        stream
            .flush()
            .await
            .context("flushing the hot reload socket")
    }

    let session = private_session(&path)?;
    let stream = smol::net::unix::UnixStream::connect(&path)
        .await
        .with_context(|| format!("connecting to {}", path.display()))?;
    {
        use std::os::fd::AsRawFd as _;
        let peer = peer_uid(stream.as_raw_fd());
        if peer != Some(effective_uid()) {
            anyhow::bail!(
                "{} is served by another account ({peer:?}), so hot reload stays off",
                path.display()
            );
        }
    }
    *SESSION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(session);
    let mut writer = stream.clone();
    write_line(&mut writer, &hello).await?;
    log::info!("GPUI hot reload connected to {}", path.display());
    let mut lines = BufReader::new(stream).lines();
    while let Some(line) = lines.next().await {
        let line = line.context("reading the hot reload socket")?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (reply, acks) = async_channel::bounded(1);
        if commands.send((decode(line), reply)).await.is_err() {
            return Ok(());
        }
        let Ok(ack) = acks.recv().await else {
            return Ok(());
        };
        write_line(&mut writer, &ack).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AnyView, Context, Entity, IntoElement, Render, RenderOnce, StyleRefinement, TestAppContext,
        ViewElement, Window, div, prelude::*,
    };
    use dioxus_devtools_types::HotReloadMsg;
    use std::{cell::Cell, rc::Rc};

    fn message(build_id: Option<u64>, process_id: Option<u32>) -> DevserverMsg {
        DevserverMsg::HotReload(HotReloadMsg {
            for_build_id: build_id,
            for_pid: process_id,
            jump_table: Some(JumpTable {
                lib: "unused-test-patch".into(),
                map: Default::default(),
                aslr_reference: 0,
                new_base_address: 0,
                ifunc_count: 0,
            }),
            ..Default::default()
        })
    }

    #[test]
    fn receives_only_matching_patches_over_the_websocket() -> Result<()> {
        smol::block_on(async {
            let listener = smol::net::TcpListener::bind("127.0.0.1:0").await?;
            let address = listener.local_addr()?;
            let (sender, receiver) = async_channel::bounded(16);
            let server = async {
                let (stream, _) = listener.accept().await?;
                let mut websocket = async_tungstenite::accept_async(stream).await?;
                for message in [
                    DevserverMsg::HotPatchStart,
                    DevserverMsg::HotReload(HotReloadMsg::default()),
                    message(Some(3), Some(2)),
                    message(Some(1), Some(3)),
                    message(None, Some(2)),
                    message(Some(1), None),
                    message(Some(1), Some(2)),
                ] {
                    websocket
                        .send(Message::Text(serde_json::to_string(&message)?.into()))
                        .await?;
                }
                websocket.close(None).await?;
                anyhow::Ok(())
            };
            futures::try_join!(
                server,
                receive_patches(address, format!("ws://{address}/_dioxus"), 1, 2, sender)
            )?;
            assert_eq!(
                receiver.recv().await?.lib,
                std::path::Path::new("unused-test-patch")
            );
            assert!(receiver.recv().await.is_err());
            Ok(())
        })
    }

    #[test]
    fn a_later_patch_keeps_every_function_an_earlier_patch_replaced() {
        let first = merge_patch(
            &MergedTable::new(),
            &[(0x10, 0x900), (0x20, 0x910)],
            0x1000,
            0x5000,
        );
        assert_eq!(resolve(&first, 0x1010), 0x5900);
        assert_eq!(resolve(&first, 0x1020), 0x5910);
        let second = merge_patch(&first, &[(0x20, 0x700), (0x30, 0x710)], 0x1000, 0x8000);
        assert_eq!(resolve(&second, 0x1010), 0x5900);
        assert_eq!(resolve(&second, 0x1020), 0x8700);
        assert_eq!(resolve(&second, 0x1030), 0x8710);
        assert_eq!(resolve(&second, 0x1040), 0x1040);
        assert_eq!(first.len(), 2);
    }

    #[test]
    fn decodes_the_wire_protocol() {
        assert_eq!(
            decode(r#"{"kind":"reload_windows"}"#),
            Command::Apply(Incoming::ReloadWindows)
        );
        assert_eq!(
            decode(
                r#"{"kind":"patch","lib":"/tmp/p.bundle","aslr_reference":18446744073709551615,"new_base_address":4294967296,"map":[[1,2]],"got_fixups":[[3,4]],"tlv_syncs":[[5,6]]}"#
            ),
            Command::Apply(Incoming::Patch(PatchPayload {
                lib: "/tmp/p.bundle".into(),
                aslr_reference: u64::MAX,
                new_base_address: 1 << 32,
                map: vec![(1, 2)],
                got_fixups: vec![(3, 4)],
                tlv_syncs: vec![(5, 6)],
            }))
        );
        assert!(matches!(decode("{"), Command::Invalid(_)));
        assert!(matches!(
            decode(r#"{"kind":"launch"}"#),
            Command::Invalid(_)
        ));
        assert_eq!(
            serde_json::to_string(&Outgoing::Hello {
                pid: 7,
                anchor_addr: 9,
                image_uuid: None
            })
            .unwrap(),
            r#"{"kind":"hello","pid":7,"anchor_addr":9}"#
        );
        assert_eq!(
            serde_json::to_string(&Outgoing::Hello {
                pid: 7,
                anchor_addr: 9,
                image_uuid: Some("00ff".into())
            })
            .unwrap(),
            r#"{"kind":"hello","pid":7,"anchor_addr":9,"image_uuid":"00ff"}"#
        );
        assert_eq!(
            serde_json::to_string(&Outgoing::Ack {
                ok: true,
                apply_ms: 0.5,
                generation: 3,
                error: None
            })
            .unwrap(),
            r#"{"kind":"ack","ok":true,"apply_ms":0.5,"generation":3,"error":null}"#
        );
    }

    #[cfg(unix)]
    mod socket {
        use super::*;

        #[test]
        fn only_a_private_folder_hosts_the_socket_and_patches_stay_inside_it() {
            use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
            let root = std::env::temp_dir().join(format!("hr-private-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&root)
                .unwrap();
            let session = private_session(&root.join("s.sock")).unwrap();
            let shared = root.join("shared");
            std::fs::DirBuilder::new()
                .mode(0o755)
                .create(&shared)
                .unwrap();
            std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(private_session(&shared.join("s.sock")).is_err());
            let linked = root.join("linked");
            std::os::unix::fs::symlink(&root, &linked).unwrap();
            assert!(private_session(&linked.join("x").join("s.sock")).is_err());
            let inside = root.join("patch.bundle");
            std::fs::write(&inside, b"patch").unwrap();
            assert!(staged_in_session(&inside, &session).is_ok());
            let link = root.join("link.bundle");
            std::os::unix::fs::symlink(&inside, &link).unwrap();
            assert!(staged_in_session(&link, &session).is_err());
            let outside = std::env::temp_dir().join(format!("hr-outside-{}", std::process::id()));
            std::fs::write(&outside, b"patch").unwrap();
            assert!(staged_in_session(&outside, &session).is_err());
            std::fs::remove_file(&outside).unwrap();
            std::fs::remove_dir_all(&root).unwrap();
        }

        #[test]
        fn every_earlier_got_slot_resolves_through_the_latest_merged_table() {
            let merged = MergedTable::from([(0x1000, 0x9000), (0x2000, 0x9100)]);
            assert_eq!(
                refresh_slots(&[(0x10, 0x1000), (0x18, 0x3000)], &merged),
                [(0x10, 0x9000), (0x18, 0x3000)]
            );
        }

        #[inline(never)]
        fn original_a(value: u32) -> u32 {
            std::hint::black_box(value) + 1
        }

        #[inline(never)]
        fn patched_a(value: u32) -> u32 {
            std::hint::black_box(value) + 100
        }

        #[inline(never)]
        fn patched_a_again(value: u32) -> u32 {
            std::hint::black_box(value) + 300
        }

        #[inline(never)]
        fn original_b(value: u32) -> u32 {
            std::hint::black_box(value) + 2
        }

        #[inline(never)]
        fn patched_b(value: u32) -> u32 {
            std::hint::black_box(value) + 200
        }

        static GOT_SLOT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        static HOST_TLV: [std::sync::atomic::AtomicUsize; 3] = [
            std::sync::atomic::AtomicUsize::new(0x11),
            std::sync::atomic::AtomicUsize::new(0x22),
            std::sync::atomic::AtomicUsize::new(0x33),
        ];
        static PATCH_TLV: [std::sync::atomic::AtomicUsize; 3] = [
            std::sync::atomic::AtomicUsize::new(0),
            std::sync::atomic::AtomicUsize::new(0),
            std::sync::atomic::AtomicUsize::new(0),
        ];

        const PRETEND_BASE: u64 = 0x1_0000_0000;

        fn unslid(address: u64) -> u64 {
            address.wrapping_sub(host_anchor().wrapping_sub(PRETEND_BASE))
        }

        fn function_address(f: fn(u32) -> u32) -> u64 {
            f as usize as u64
        }

        fn patch_line(
            lib: &std::path::Path,
            map: &[(fn(u32) -> u32, fn(u32) -> u32)],
            with_fixups: bool,
        ) -> String {
            let map: Vec<(u64, u64)> = map
                .iter()
                .map(|(base, patch)| {
                    (
                        unslid(function_address(*base)),
                        unslid(function_address(*patch)),
                    )
                })
                .collect();
            let got_fixups: Vec<(u64, u64)> = if with_fixups {
                vec![(
                    unslid(GOT_SLOT.as_ptr() as usize as u64),
                    unslid(function_address(original_a)),
                )]
            } else {
                Vec::new()
            };
            let tlv_syncs: Vec<(u64, u64)> = if with_fixups {
                vec![(
                    unslid(PATCH_TLV.as_ptr() as usize as u64),
                    unslid(HOST_TLV.as_ptr() as usize as u64),
                )]
            } else {
                Vec::new()
            };
            serde_json::json!({
                "kind": "patch",
                "lib": lib,
                "aslr_reference": PRETEND_BASE,
                "new_base_address": PRETEND_BASE,
                "map": map,
                "got_fixups": got_fixups,
                "tlv_syncs": tlv_syncs,
            })
            .to_string()
        }

        struct Probe;

        impl Render for Probe {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }

        #[crate::test]
        fn the_socket_says_hello_then_acks_reloads_and_patches(cx: &mut TestAppContext) {
            use std::os::unix::fs::DirBuilderExt as _;
            let executable = std::env::current_exe().unwrap();
            let stage = |root: std::path::PathBuf| {
                let directory = root.join(format!("hr-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&directory);
                std::fs::DirBuilder::new()
                    .mode(0o700)
                    .create(&directory)
                    .unwrap();
                let staged = directory.join("patch.bundle");
                match std::fs::hard_link(&executable, &staged) {
                    Ok(()) => Some((directory, staged)),
                    Err(_) => {
                        std::fs::remove_dir_all(&directory).ok();
                        None
                    }
                }
            };
            let (directory, staged) = stage(std::env::temp_dir())
                .or_else(|| stage(executable.parent().unwrap().to_path_buf()))
                .expect("a private folder on the test executable's filesystem");
            let path = directory.join("s.sock");
            let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();

            let window = cx.add_window(|_, _| Probe);
            cx.update_window(window.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
                crate::fast::layers::paint::layer_mut(window, &crate::GlobalElementId::new(&[]));
            })
            .unwrap();

            let patches_apply = cfg!(target_os = "macos");
            let server = std::thread::spawn(move || {
                use std::io::{BufRead as _, BufReader, Write as _};
                let (stream, _) = listener.accept().unwrap();
                let mut writer = stream.try_clone().unwrap();
                let mut reader = BufReader::new(stream);
                let mut read = || {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    serde_json::from_str::<serde_json::Value>(&line).unwrap()
                };
                let hello = read();
                let mut send = |line: &str| writeln!(writer, "{line}").unwrap();
                send(r#"{"kind":"reload_windows"}"#);
                let reload = read();
                send("");
                send("{not json");
                let invalid = read();
                send(
                    r#"{"kind":"patch","lib":"/nonexistent/ardia-hot.bundle","aslr_reference":1,"new_base_address":1}"#,
                );
                let missing = read();
                send(&patch_line(&staged, &[(original_a, patched_a)], true));
                let first = read();
                send(&patch_line(
                    &staged,
                    &[(original_a, patched_a_again), (original_b, patched_b)],
                    false,
                ));
                let second = read();
                (hello, reload, invalid, missing, first, second)
            });

            let (sender, receiver) = async_channel::bounded(16);
            let hello = Outgoing::Hello {
                pid: std::process::id(),
                anchor_addr: host_anchor(),
                image_uuid: image_uuid(),
            };
            let client_path = path.clone();
            let client = std::thread::spawn(move || {
                smol::block_on(serve_socket(client_path, hello, sender)).unwrap();
            });
            let notified = Rc::new(Cell::new(0));
            let _observer = cx.update(|cx| {
                let notified = notified.clone();
                cx.observe_global::<HotReloadGeneration>(move |_| notified.set(notified.get() + 1))
            });
            let mut layers_after_reload = None;
            while let Ok((command, reply)) = receiver.recv_blocking() {
                let ack = cx.update(|cx| handle(cx, command));
                if layers_after_reload.is_none() {
                    layers_after_reload = Some(
                        cx.update_window(window.into(), |_, window, _| {
                            window.fast_layers.layers.len()
                        })
                        .unwrap(),
                    );
                }
                reply.send_blocking(ack).unwrap();
            }
            client.join().unwrap();
            let (hello, reload, invalid, missing, first, second) = server.join().unwrap();
            std::fs::remove_dir_all(&directory).ok();

            assert_eq!(hello["kind"], "hello");
            if cfg!(target_os = "macos") {
                assert_eq!(hello["image_uuid"].as_str().map(str::len), Some(32));
            }
            assert_eq!(hello["pid"], std::process::id());
            assert_eq!(hello["anchor_addr"], host_anchor());
            assert_eq!(layers_after_reload, Some(0));

            assert_eq!(reload["kind"], "ack");
            assert_eq!(reload["ok"], true);
            assert_eq!(reload["generation"], 1);
            assert!(reload["error"].is_null());
            assert!(reload["apply_ms"].as_f64().unwrap() >= 0.0);

            assert_eq!(invalid["ok"], false);
            assert_eq!(invalid["generation"], 1);
            assert!(invalid["error"].as_str().unwrap().contains("decoding"));

            assert_eq!(missing["ok"], false);
            assert_eq!(missing["generation"], 1);
            assert!(
                missing["error"]
                    .as_str()
                    .unwrap()
                    .contains("ardia-hot.bundle")
            );

            if patches_apply {
                assert_eq!(first["ok"], true, "{first}");
                assert_eq!(first["generation"], 2);
                assert_eq!(second["ok"], true, "{second}");
                assert_eq!(second["generation"], 3);
                assert_eq!(notified.get(), 3);
                assert_eq!(crate::call_hot_fn1(original_a, 1), 301);
                assert_eq!(crate::call_hot_fn1(original_b, 1), 201);
                assert_eq!(
                    GOT_SLOT.load(std::sync::atomic::Ordering::SeqCst),
                    function_address(patched_a_again),
                    "the first patch's GOT slot follows the later patch of its target"
                );
                let copied: Vec<usize> = PATCH_TLV
                    .iter()
                    .map(|cell| cell.load(std::sync::atomic::Ordering::SeqCst))
                    .collect();
                assert_eq!(copied, [0x11, 0x22, 0x33]);
            } else {
                assert_eq!(first["ok"], false);
                assert_eq!(second["ok"], false);
                assert_eq!(notified.get(), 1);
            }
        }
    }

    struct Child {
        count: usize,
        renders: Rc<Cell<usize>>,
    }

    impl Render for Child {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.renders.set(self.renders.get() + 1);
            div()
        }
    }

    struct Component(Rc<Cell<usize>>);

    impl RenderOnce for Component {
        fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
            self.0.set(self.0.get() + 1);
            div()
        }
    }

    impl IntoElement for Component {
        type Element = ViewElement<Self>;

        fn into_element(self) -> Self::Element {
            ViewElement::new(self)
        }
    }

    struct Root {
        child: Entity<Child>,
        erased: bool,
        component_renders: Rc<Cell<usize>>,
    }

    impl Render for Root {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let element = div().child(Component(self.component_renders.clone()));
            if self.erased {
                element.child(AnyView::from(self.child.clone()).cached(StyleRefinement::default()))
            } else {
                element.child(self.child.clone().cached(StyleRefinement::default()))
            }
        }
    }

    #[gpui::test]
    fn refresh_renders_cached_views_without_recreating_state(cx: &mut TestAppContext) {
        for erased in [false, true] {
            let renders = Rc::new(Cell::new(0));
            let component_renders = Rc::new(Cell::new(0));
            let child = cx.new(|_| Child {
                count: 7,
                renders: renders.clone(),
            });
            let window = cx.add_window(|_, _| Root {
                child: child.clone(),
                erased,
                component_renders: component_renders.clone(),
            });
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            let initial_renders = renders.get();
            let initial_component_renders = component_renders.get();
            assert!(initial_renders > 0);
            assert!(initial_component_renders > 0);

            cx.update(|cx| cx.refresh_windows());
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            assert!(renders.get() > initial_renders);
            assert!(component_renders.get() > initial_component_renders);
            assert_eq!(child.read_with(cx, |child, _| child.count), 7);
        }
    }
}
