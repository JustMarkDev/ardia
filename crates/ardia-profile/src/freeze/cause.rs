use super::{Image, Stack};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitKind {
    Cpu,
    RunLoop,
    Ipc,
    Lock,
    Semaphore,
    Queue,
    File,
    Memory,
    Sleep,
    PageIn,
    Starved,
    Other,
}

impl WaitKind {
    pub const ALL: [WaitKind; 12] = [
        WaitKind::Cpu,
        WaitKind::RunLoop,
        WaitKind::Ipc,
        WaitKind::Lock,
        WaitKind::Semaphore,
        WaitKind::Queue,
        WaitKind::File,
        WaitKind::Memory,
        WaitKind::Sleep,
        WaitKind::PageIn,
        WaitKind::Starved,
        WaitKind::Other,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            WaitKind::Cpu => "cpu",
            WaitKind::RunLoop => "run_loop",
            WaitKind::Ipc => "ipc",
            WaitKind::Lock => "lock",
            WaitKind::Semaphore => "semaphore",
            WaitKind::Queue => "queue",
            WaitKind::File => "file",
            WaitKind::Memory => "memory",
            WaitKind::Sleep => "sleep",
            WaitKind::PageIn => "page_in",
            WaitKind::Starved => "starved",
            WaitKind::Other => "other",
        }
    }
}

const EXACT_WAITS: &[(&str, WaitKind)] = &[
    ("poll", WaitKind::RunLoop),
    ("read", WaitKind::File),
    ("write", WaitKind::File),
    ("fsync", WaitKind::File),
    ("stat", WaitKind::File),
    ("stat64", WaitKind::File),
    ("lstat", WaitKind::File),
    ("lstat64", WaitKind::File),
    ("fstat64", WaitKind::File),
];
const KERNEL_WAITS: &[(&str, WaitKind)] = &[
    ("mach_msg", WaitKind::Ipc),
    ("__psynch_mutex", WaitKind::Lock),
    ("__psynch_rw", WaitKind::Lock),
    ("__ulock_wait", WaitKind::Lock),
    ("__psynch_cvwait", WaitKind::Semaphore),
    ("semaphore_", WaitKind::Semaphore),
    ("kevent", WaitKind::Queue),
    ("__workq_kernreturn", WaitKind::Queue),
    ("__semwait_signal", WaitKind::Sleep),
    ("swtch", WaitKind::Sleep),
    ("thread_switch", WaitKind::Sleep),
    ("__select", WaitKind::RunLoop),
    ("__poll", WaitKind::RunLoop),
    ("__recv", WaitKind::Ipc),
    ("__send", WaitKind::Ipc),
    ("__connect", WaitKind::Ipc),
    ("iokit_user_client_trap", WaitKind::Ipc),
    ("madvise", WaitKind::Memory),
    ("__mmap", WaitKind::Memory),
    ("__munmap", WaitKind::Memory),
    ("__mprotect", WaitKind::Memory),
    ("_kernelrpc_mach_vm_", WaitKind::Memory),
    ("__open", WaitKind::File),
    ("__read", WaitKind::File),
    ("__pread", WaitKind::File),
    ("__write", WaitKind::File),
    ("__pwrite", WaitKind::File),
    ("__fcntl", WaitKind::File),
    ("__getattrlist", WaitKind::File),
    ("__getdirentries", WaitKind::File),
    ("__rename", WaitKind::File),
];
const RUN_LOOP_PORT: &str = "__CFRunLoopServiceMachPort";
const RUN_LOOP_DEPTH: usize = 6;

const PLUMBING: &[&str] = &[
    "mach_msg",
    "_pthread_",
    "pthread_",
    "__psynch_",
    "__ulock_",
    "semaphore_",
    "_dispatch_",
    "dispatch_",
    "kevent",
    "_os_unfair_lock",
    "os_unfair_lock",
    "_ZNSt3__1",
    "_platform_",
    "objc_",
    "swift_",
    "_malloc_",
    "_xzm_",
    "szone_",
    "_free",
    "free",
    "__open",
    "open",
    "__read",
    "read",
    "__write",
    "write",
    "fsync",
    "__fcntl",
    "fcntl",
    "stat",
    "lstat",
    "fstat",
    "__getattrlist",
    "getattrlist",
    "__getdirentries",
    "__rename",
    "rename",
    "madvise",
    "swtch",
    "cthread_yield",
    "mach_absolute_time",
    "clock_gettime",
];

const CAUSES: &[(&str, &[&str])] = &[
    (
        "file_panel",
        &[
            "-[NSSavePanel _initBridgeAndStuff]",
            "-[NSSavePanel beginServicePanel]",
            "+[NSSavePanel(NSSavePanelPrivate) _createPanel:]",
        ],
    ),
    ("sheet_slide", &["-[NSSheetMoveHelper "]),
    (
        "dock_minimize",
        &[
            "minimizeItems",
            "-[NSWindow(NSWindow_Theme) _regularMinimizeToDock]",
        ],
    ),
    (
        "dock_restore",
        &["-[NSWindow(NSWindow_Theme) _doRestoreComingFromDock"],
    ),
    ("accessibility", &["AXUIElement", "_AXUIElement", "AXXMIG"]),
    ("remote_view", &["-[NSRemoteView"]),
    (
        "pasteboard",
        &[
            "CFPasteboard",
            "-[NSPasteboard ",
            "_CFPasteboard",
            "___onqueue_CFPasteboard",
        ],
    ),
    (
        "input_method",
        &["-[IMK", "IMK", "TSM", "-[NSTextInputContext "],
    ),
    ("keychain", &["SecItem", "SecKeychain"]),
    (
        "display_change",
        &[
            "_NSCGSDisplayConfiguration",
            "_WSSCopyDisplayInfoDictionary",
            "_ZL32get_current_display_system_state",
            "SLSCopyDisplayInfoDictionary",
        ],
    ),
    (
        "cursor",
        &["-[NSCursor ", "+[NSCursor", "SLSCopyRegisteredCursor"],
    ),
    (
        "drawable",
        &[
            "-[CAMetalLayer nextDrawable]",
            "_ZL23CAMetalLayerNextDrawable",
        ],
    ),
    (
        "layer_commit",
        &["_ZN2CA11Transaction", "_ZN2CA7Context18commit_transaction"],
    ),
    (
        "window_server",
        &[
            "SLS",
            "CGS",
            "NSCGSTransaction",
            "-[_NSCGSTransaction ",
            "_CGS",
            "__SLS",
            "__CGS",
            "_ZL9run_query",
        ],
    ),
    (
        "system_service",
        &["_xpc_pipe", "xpc_connection_send_message_with_reply_sync"],
    ),
    ("power_query", &["IOPS", "io_ps_"]),
    ("library_load", &["dlopen", "dlsym", "_dyld_", "dyld"]),
    (
        "text_layout",
        &[
            "CTLine",
            "CTFont",
            "CTTypesetter",
            "CTFramesetter",
            "TLine",
            "TFont",
        ],
    ),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub wait: Option<WaitKind>,
    pub cause: Option<&'static str>,
}

fn begins_any(name: &str, starts: &[&str]) -> bool {
    starts.iter().any(|start| name.starts_with(start))
}

fn wait_of(names: &[Option<&str>]) -> WaitKind {
    let leaf = names.first().copied().flatten().unwrap_or_default();
    let wait = EXACT_WAITS
        .iter()
        .find(|(call, _)| leaf == *call)
        .or_else(|| {
            KERNEL_WAITS
                .iter()
                .find(|(start, _)| leaf.starts_with(start))
        })
        .map_or(WaitKind::Cpu, |(_, wait)| *wait);
    let serves_run_loop = wait == WaitKind::Ipc
        && names
            .iter()
            .take(RUN_LOOP_DEPTH)
            .flatten()
            .any(|name| name.starts_with(RUN_LOOP_PORT));
    if serves_run_loop {
        WaitKind::RunLoop
    } else {
        wait
    }
}

pub fn classify<'a>(stack: &Stack, name: impl Fn(u64) -> Option<&'a str>) -> Found {
    let frames = stack.frames();
    let Some(leaf) = frames.first() else {
        return Found::default();
    };
    let caller = frames.iter().find(|frame| frame.image.is_own());
    let app = caller.is_none_or(|frame| frame.image == Image::Ardia);
    if leaf.image.is_own() {
        return Found {
            wait: Some(WaitKind::Cpu),
            cause: Some(if app { "app_code" } else { "engine_code" }),
        };
    }
    let names: Vec<Option<&str>> = frames
        .iter()
        .take_while(|frame| !frame.image.is_own())
        .map(|frame| {
            (frame.image == Image::System)
                .then(|| name(frame.offset))
                .flatten()
        })
        .collect();
    let known = || names.iter().flatten();
    if known().next().is_none() {
        return Found::default();
    }
    let wait = wait_of(&names);
    let running = wait == WaitKind::Cpu;
    let cause = CAUSES
        .iter()
        .find(|(_, starts)| known().any(|name| begins_any(name, starts)))
        .map(|(cause, _)| *cause)
        .or_else(|| {
            let bare = known().all(|name| begins_any(name, PLUMBING));
            (bare && caller.is_some()).then_some(match (app, running) {
                (true, true) => "app_code",
                (false, true) => "engine_code",
                (true, false) => "app_wait",
                (false, false) => "engine_wait",
            })
        })
        .unwrap_or("system_other");
    Found {
        wait: Some(wait),
        cause: Some(cause),
    }
}

pub fn cause_names() -> Vec<&'static str> {
    CAUSES
        .iter()
        .map(|(cause, _)| *cause)
        .chain([
            "app_code",
            "engine_code",
            "app_wait",
            "engine_wait",
            "system_other",
        ])
        .collect()
}
