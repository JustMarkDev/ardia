use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use dispatch2::{DispatchQoS, DispatchQueue, DispatchTime, GlobalQueueIdentifier};
use objc2::{Message, rc::Retained, runtime::ProtocolObject};
use objc2_foundation::{NSArray, NSCopying, NSError, NSString, NSURL};
use objc2_metal::{
    MTLBinaryArchive, MTLBinaryArchiveDescriptor, MTLDevice, MTLPipelineOption,
    MTLRenderPipelineDescriptor, MTLRenderPipelineState,
};
use parking_lot::Mutex;

const SWITCH: &str = "ARDIA_GPUI_METAL_ARCHIVE";
const EXTENSION: &str = "metalarchive";
const FLUSH_DELAY: Duration = Duration::from_secs(3);
const FIRST_OS_WITH_OWNED_SERIALIZE_ERROR: (isize, isize, isize) = (26, 6, 0);
const SCRATCH_ROOTS: [&str; 4] = [
    "/tmp",
    "/private/tmp",
    "/var/folders",
    "/private/var/folders",
];

type PipelineState = Retained<ProtocolObject<dyn MTLRenderPipelineState>>;

struct Archive {
    path: PathBuf,
    registry_id: u64,
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    lookup: Option<Retained<ProtocolObject<dyn MTLBinaryArchive>>>,
    pending: Mutex<Vec<Retained<MTLRenderPipelineDescriptor>>>,
    writing: Mutex<()>,
    scheduled: AtomicBool,
}

unsafe impl Send for Archive {}
unsafe impl Sync for Archive {}

static ARCHIVE: OnceLock<Option<Archive>> = OnceLock::new();

pub(super) fn build(
    device: &ProtocolObject<dyn MTLDevice>,
    descriptor: &MTLRenderPipelineDescriptor,
    shader_source: &[u8],
) -> Result<PipelineState, Retained<NSError>> {
    let Some(archive) = ARCHIVE
        .get_or_init(|| Archive::open(device, shader_source))
        .as_ref()
        .filter(|archive| archive.registry_id == device.registryID())
    else {
        return device.newRenderPipelineStateWithDescriptor_error(descriptor);
    };
    archive.build(device, descriptor)
}

impl Archive {
    fn open(device: &ProtocolObject<dyn MTLDevice>, shader_source: &[u8]) -> Option<Self> {
        let process = objc2_foundation::NSProcessInfo::processInfo();
        let version = process.operatingSystemVersion();
        if !archive_supported_on_os(
            version.majorVersion,
            version.minorVersion,
            version.patchVersion,
        ) {
            return None;
        }
        let directory = archive_directory(
            std::env::var_os(SWITCH).as_deref(),
            std::env::var_os("ARDIA_DATA_DIR").as_deref(),
            bundle_identifier().as_deref(),
            std::env::var_os("HOME").as_deref(),
        )?;
        let os_version = process.operatingSystemVersionString().to_string();
        let path = directory.join(archive_name(
            &device.name().to_string(),
            fingerprint(shader_source, &os_version),
        ));
        let lookup = if path.is_file() {
            let loaded = load(device, Some(&path));
            if loaded.is_none() {
                let _ = fs::remove_file(&path);
            }
            loaded
        } else {
            None
        };
        Some(Self {
            path,
            registry_id: device.registryID(),
            device: device.retain(),
            lookup,
            pending: Mutex::new(Vec::new()),
            writing: Mutex::new(()),
            scheduled: AtomicBool::new(false),
        })
    }

    fn build(
        &self,
        device: &ProtocolObject<dyn MTLDevice>,
        descriptor: &MTLRenderPipelineDescriptor,
    ) -> Result<PipelineState, Retained<NSError>> {
        if let Some(lookup) = &self.lookup {
            descriptor.setBinaryArchives(Some(&NSArray::from_slice(&[&**lookup])));
            if let Ok(pipeline) = device
                .newRenderPipelineStateWithDescriptor_options_reflection_error(
                    descriptor,
                    MTLPipelineOption::FailOnBinaryArchiveMiss,
                    None,
                )
            {
                return Ok(pipeline);
            }
        }
        let pipeline = device.newRenderPipelineStateWithDescriptor_error(descriptor)?;
        let recorded = descriptor.copy();
        recorded.setBinaryArchives(None);
        self.pending.lock().push(recorded);
        self.schedule_flush();
        Ok(pipeline)
    }

    fn schedule_flush(&self) {
        if self.scheduled.swap(true, Ordering::AcqRel) {
            return;
        }
        let queue = DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(
            DispatchQoS::Background,
        ));
        let when = DispatchTime::NOW.time(FLUSH_DELAY.as_nanos() as i64);
        if queue.after(when, flush).is_err() {
            self.scheduled.store(false, Ordering::Release);
        }
    }

    fn flush(&self) {
        self.scheduled.store(false, Ordering::Release);
        let _writing = self.writing.lock();
        let pending = std::mem::take(&mut *self.pending.lock());
        if pending.is_empty() {
            return;
        }
        if let Err(error) = self.write(&pending) {
            log::warn!("saving the Metal pipeline archive: {error:#}");
        }
    }

    fn write(&self, pending: &[Retained<MTLRenderPipelineDescriptor>]) -> anyhow::Result<()> {
        let directory = self
            .path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("archive path has no directory"))?;
        fs::create_dir_all(directory)?;
        let writer = load(&self.device, self.path.is_file().then_some(&*self.path))
            .or_else(|| load(&self.device, None))
            .ok_or_else(|| anyhow::anyhow!("creating a Metal binary archive"))?;
        let mut added = false;
        for descriptor in pending {
            match writer.addRenderPipelineFunctionsWithDescriptor_error(descriptor) {
                Ok(()) => added = true,
                Err(error) => log::debug!("archiving a Metal pipeline: {error}"),
            }
        }
        if !added {
            return Ok(());
        }
        let staging = self
            .path
            .with_extension(format!("{}.{EXTENSION}-staging", std::process::id()));
        writer
            .serializeToURL_error(&file_url(&staging))
            .map_err(|error| anyhow::anyhow!("serializing: {error}"))?;
        fs::rename(&staging, &self.path)?;
        prune(directory, &self.path);
        Ok(())
    }
}

fn flush() {
    objc2::rc::autoreleasepool(|_| {
        if let Some(Some(archive)) = ARCHIVE.get() {
            archive.flush();
        }
    });
}

fn load(
    device: &ProtocolObject<dyn MTLDevice>,
    path: Option<&Path>,
) -> Option<Retained<ProtocolObject<dyn MTLBinaryArchive>>> {
    let descriptor = MTLBinaryArchiveDescriptor::new();
    if let Some(path) = path {
        descriptor.setUrl(Some(&file_url(path)));
    }
    device
        .newBinaryArchiveWithDescriptor_error(&descriptor)
        .ok()
}

fn file_url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}

fn prune(directory: &Path, keep: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path != keep
            && path
                .file_name()
                .and_then(OsStr::to_str)
                .is_some_and(|name| name.contains(EXTENSION))
        {
            let _ = fs::remove_file(path);
        }
    }
}

fn archive_supported_on_os(major: isize, minor: isize, patch: isize) -> bool {
    (major, minor, patch) >= FIRST_OS_WITH_OWNED_SERIALIZE_ERROR
}

fn bundle_identifier() -> Option<String> {
    objc2_foundation::NSBundle::mainBundle()
        .bundleIdentifier()
        .map(|identifier| identifier.to_string())
}

fn archive_directory(
    switch: Option<&OsStr>,
    data_dir: Option<&OsStr>,
    bundle_identifier: Option<&str>,
    home: Option<&OsStr>,
) -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    resolve_directory(switch, data_dir, bundle_identifier, home)
}

fn resolve_directory(
    switch: Option<&OsStr>,
    data_dir: Option<&OsStr>,
    bundle_identifier: Option<&str>,
    home: Option<&OsStr>,
) -> Option<PathBuf> {
    if switch
        .and_then(OsStr::to_str)
        .is_some_and(|value| matches!(value.trim(), "0" | "false" | "off" | "no"))
    {
        return None;
    }
    if let Some(data_dir) = data_dir.filter(|value| !value.is_empty()) {
        let data_dir = Path::new(data_dir);
        if !data_dir.is_absolute() || SCRATCH_ROOTS.iter().any(|root| data_dir.starts_with(root)) {
            return None;
        }
        return Some(data_dir.join("Cache").join("metal-archives"));
    }
    let bundle_identifier = bundle_identifier.filter(|identifier| {
        !identifier.is_empty()
            && identifier
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    })?;
    let home = Path::new(home.filter(|value| !value.is_empty())?);
    if !home.is_absolute() {
        return None;
    }
    Some(
        home.join("Library")
            .join("Caches")
            .join(bundle_identifier)
            .join("metal-archives"),
    )
}

fn archive_name(device_name: &str, fingerprint: u64) -> String {
    let device: String = device_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("{device}-{fingerprint:016x}.{EXTENSION}")
}

fn fingerprint(shader_source: &[u8], os_version: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64 ^ shader_source.len() as u64;
    for chunk in shader_source
        .chunks(8)
        .chain([&[0xffu8][..]])
        .chain(os_version.as_bytes().chunks(8))
    {
        let mut word = [0u8; 8];
        word[..chunk.len()].copy_from_slice(chunk);
        hash = (hash ^ u64::from_le_bytes(word))
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            .rotate_left(29);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(value: &str) -> Option<&OsStr> {
        Some(OsStr::new(value))
    }

    #[test]
    fn unit_tests_never_resolve_a_cache_directory() {
        assert_eq!(
            archive_directory(None, os("/Users/someone/ardia-data"), None, None),
            None
        );
        assert_eq!(
            archive_directory(None, None, Some("dev.ardia.browser"), os("/Users/someone")),
            None
        );
    }

    #[test]
    fn a_data_dir_scopes_the_archive_and_scratch_dirs_disable_it() {
        assert_eq!(
            resolve_directory(
                None,
                os("/Users/someone/scratch-profile"),
                Some("dev.ardia.browser"),
                os("/Users/someone"),
            ),
            Some(PathBuf::from(
                "/Users/someone/scratch-profile/Cache/metal-archives"
            ))
        );
        for scratch in ["/tmp/a", "/private/tmp/a", "/var/folders/x/a", "relative"] {
            assert_eq!(
                resolve_directory(None, os(scratch), Some("dev.ardia.browser"), os("/Users/x")),
                None,
                "{scratch}"
            );
        }
    }

    #[test]
    fn only_a_bundled_app_uses_the_user_cache_and_the_switch_turns_it_off() {
        assert_eq!(
            resolve_directory(None, None, Some("dev.ardia.browser"), os("/Users/someone")),
            Some(PathBuf::from(
                "/Users/someone/Library/Caches/dev.ardia.browser/metal-archives"
            ))
        );
        assert_eq!(
            resolve_directory(None, None, None, os("/Users/someone")),
            None
        );
        assert_eq!(
            resolve_directory(None, None, Some("../escape"), os("/Users/someone")),
            None
        );
        for off in ["0", "false", "off", "no", " 0 "] {
            assert_eq!(
                resolve_directory(
                    os(off),
                    None,
                    Some("dev.ardia.browser"),
                    os("/Users/someone")
                ),
                None
            );
        }
    }

    #[test]
    fn the_archive_key_follows_device_shaders_and_os() {
        let base = fingerprint(b"library", "macOS 26.2");
        assert_eq!(base, fingerprint(b"library", "macOS 26.2"));
        assert_ne!(base, fingerprint(b"librarz", "macOS 26.2"));
        assert_ne!(base, fingerprint(b"library", "macOS 26.3"));
        assert_ne!(fingerprint(b"ab", "c"), fingerprint(b"a", "bc"));
        assert_eq!(
            archive_name("Apple M4 Pro", 0xabc),
            "Apple-M4-Pro-0000000000000abc.metalarchive"
        );
    }

    #[test]
    fn the_archive_stays_off_where_metal_retains_a_freed_serialize_error() {
        for (major, minor, patch) in [
            (14, 6, 1),
            (15, 5, 0),
            (15, 7, 3),
            (26, 0, 0),
            (26, 0, 1),
            (26, 3, 0),
            (26, 3, 2),
            (26, 5, 9),
        ] {
            assert!(
                !archive_supported_on_os(major, minor, patch),
                "{major}.{minor}.{patch}"
            );
        }
        for (major, minor, patch) in [(26, 6, 0), (26, 7, 3), (27, 0, 0), (27, 2, 0)] {
            assert!(
                archive_supported_on_os(major, minor, patch),
                "{major}.{minor}.{patch}"
            );
        }
    }

    fn scratch_archive(
        device: &Retained<ProtocolObject<dyn MTLDevice>>,
        name: &str,
    ) -> anyhow::Result<(Archive, PathBuf)> {
        let directory = std::env::temp_dir().join(format!(
            "gpui-apple-archive-{}-{:x}",
            std::process::id(),
            fingerprint(name.as_bytes(), "")
        ));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory)?;
        let archive = Archive {
            path: directory.join("device-0.metalarchive"),
            registry_id: device.registryID(),
            device: device.clone(),
            lookup: None,
            pending: Mutex::new(Vec::new()),
            writing: Mutex::new(()),
            scheduled: AtomicBool::new(true),
        };
        Ok((archive, directory))
    }

    #[test]
    fn an_archive_with_nothing_new_is_never_serialized() -> anyhow::Result<()> {
        let device = objc2_metal::MTLCreateSystemDefaultDevice()
            .ok_or_else(|| anyhow::anyhow!("no Metal device"))?;
        if load(&device, None).is_none() {
            return Ok(());
        }
        let (archive, directory) = scratch_archive(&device, "nothing-new")?;
        let written = archive.write(&[]);
        let left = fs::read_dir(&directory)?.count();
        let _ = fs::remove_dir_all(&directory);
        written?;
        assert_eq!(left, 0);
        Ok(())
    }

    #[test]
    fn a_pipeline_round_trips_through_a_serialized_archive() -> anyhow::Result<()> {
        use objc2_metal::MTLLibrary as _;
        let device = objc2_metal::MTLCreateSystemDefaultDevice()
            .ok_or_else(|| anyhow::anyhow!("no Metal device"))?;
        if load(&device, None).is_none() {
            return Ok(());
        }
        let library = device
            .newLibraryWithSource_options_error(
                &NSString::from_str(
                    "using namespace metal; \
                     vertex float4 v(uint i [[vertex_id]]) { return float4(0, 0, 0, 1); } \
                     fragment half4 f() { return half4(1); }",
                ),
                None,
            )
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let descriptor = MTLRenderPipelineDescriptor::new();
        descriptor.setVertexFunction(
            library
                .newFunctionWithName(&NSString::from_str("v"))
                .as_deref(),
        );
        descriptor.setFragmentFunction(
            library
                .newFunctionWithName(&NSString::from_str("f"))
                .as_deref(),
        );
        unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) }
            .setPixelFormat(objc2_metal::MTLPixelFormat::BGRA8Unorm);
        let (archive, directory) = scratch_archive(&device, "round-trip")?;
        archive.build(&device, &descriptor)?;
        fs::write(directory.join("stale.metalarchive"), b"stale")?;
        archive.flush();
        assert!(archive.path.is_file());
        assert!(!directory.join("stale.metalarchive").exists());

        let reopened = Archive {
            lookup: load(&device, Some(&archive.path)),
            ..archive
        };
        assert!(reopened.lookup.is_some());
        let fresh = MTLRenderPipelineDescriptor::new();
        fresh.setVertexFunction(descriptor.vertexFunction().as_deref());
        fresh.setFragmentFunction(descriptor.fragmentFunction().as_deref());
        unsafe { fresh.colorAttachments().objectAtIndexedSubscript(0) }
            .setPixelFormat(objc2_metal::MTLPixelFormat::BGRA8Unorm);
        reopened.build(&device, &fresh)?;
        assert!(reopened.pending.lock().is_empty());
        let _ = fs::remove_dir_all(&directory);
        Ok(())
    }
}
