use serde_json::{Value, json};

use super::*;
use crate::native_crash::properties;

const STACK: u64 = 0x7000_0000;
const APP: u64 = 0x1000_0000;
const LIBRARY: u64 = 0x2000_0000;
const SYSTEM: u64 = 0x3000_0000;
const PLUGIN: u64 = 0x4000_0000;
const SECRET: &str = "https://secret.example/typed-by-someone";

struct Dump {
    bytes: Vec<u8>,
    streams: u32,
}

impl Dump {
    fn new() -> Self {
        let mut bytes = vec![0; 32 + 12 * 16];
        bytes[0..4].copy_from_slice(&SIGNATURE.to_le_bytes());
        bytes[12..16].copy_from_slice(&32_u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&1_000_100_u32.to_le_bytes());
        Self { bytes, streams: 0 }
    }

    fn put(&mut self, blob: &[u8]) -> u32 {
        let at = u32::try_from(self.bytes.len()).unwrap();
        self.bytes.extend_from_slice(blob);
        at
    }

    fn stream(&mut self, kind: u32, blob: &[u8]) {
        let at = self.put(blob);
        let entry = 32 + 12 * self.streams as usize;
        for (index, value) in [kind, u32::try_from(blob.len()).unwrap(), at]
            .into_iter()
            .enumerate()
        {
            self.bytes[entry + index * 4..entry + index * 4 + 4]
                .copy_from_slice(&value.to_le_bytes());
        }
        self.streams += 1;
        self.bytes[8..12].copy_from_slice(&self.streams.to_le_bytes());
    }

    fn sized(&mut self, text: &[u8]) -> u32 {
        let mut blob = u32::try_from(text.len()).unwrap().to_le_bytes().to_vec();
        blob.extend_from_slice(text);
        self.put(&blob)
    }

    fn wide(&mut self, text: &str) -> u32 {
        let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        self.sized(&units)
    }
}

fn words(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn elf_id(byte: u8) -> Vec<u8> {
    let mut id = ELF_BUILD_ID.to_le_bytes().to_vec();
    id.extend_from_slice(&[byte; 20]);
    id
}

fn pdb_id() -> Vec<u8> {
    let mut id = PDB_ID.to_le_bytes().to_vec();
    id.extend((0..16).map(|n| n * 0x11));
    id.extend_from_slice(&1_u32.to_le_bytes());
    id.extend_from_slice(b"ArdiaApp.pdb\0");
    id
}

pub(crate) struct Crash {
    arch: u16,
    platform: u32,
    code: u32,
    detail: u32,
    address: u64,
    kind: Option<&'static str>,
    modules: Vec<(u64, &'static str, Vec<u8>)>,
    stack: Vec<u64>,
    pc: u64,
    fp: u64,
    stack_base: u64,
}

impl Crash {
    pub(crate) fn linux() -> Self {
        Self {
            arch: AMD64,
            platform: LINUX,
            code: 11,
            detail: 1,
            address: 0x10,
            kind: None,
            modules: vec![
                (APP, "/home/me/Ardia Files/ardia", elf_id(1)),
                (LIBRARY, "libardia_app.so", elf_id(2)),
                (SYSTEM, "libc.so.6", elf_id(3)),
                (PLUGIN, "private-hook.so", elf_id(4)),
            ],
            stack: vec![
                0,
                0,
                STACK + 0x20,
                LIBRARY + 0x200,
                STACK + 0x30,
                SYSTEM + 0x300,
                0,
                PLUGIN + 0x400,
            ],
            pc: APP + 0x100,
            fp: STACK + 0x10,
            stack_base: STACK,
        }
    }

    pub(crate) fn of(process: &'static str) -> Self {
        Self {
            kind: Some(process),
            ..Self::linux()
        }
    }

    pub(crate) fn windows() -> Self {
        Self {
            platform: WINDOWS,
            code: 0xc000_0005,
            detail: 0,
            address: SYSTEM + 0x42,
            modules: vec![
                (APP, "C:\\Users\\me\\Ardia\\Ardia.exe", Vec::new()),
                (LIBRARY, "C:\\Users\\me\\Ardia\\ArdiaApp.dll", pdb_id()),
                (SYSTEM, "C:\\Windows\\System32\\ntdll.dll", pdb_id()),
                (PLUGIN, "C:\\Users\\me\\private\\overlay.dll", pdb_id()),
            ],
            stack: vec![7, LIBRARY + 0x500, PLUGIN + 1, SYSTEM + 9, APP + 0x600],
            pc: SYSTEM + 0x42,
            fp: 0,
            ..Self::linux()
        }
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut dump = Dump::new();
        let mut system = vec![0; 56];
        system[0..2].copy_from_slice(&self.arch.to_le_bytes());
        system[20..24].copy_from_slice(&self.platform.to_le_bytes());
        dump.stream(SYSTEM_INFO, &system);

        let mut context = vec![0; 0x200];
        let places = if self.arch == ARM64 {
            [
                (0x108, self.pc),
                (0x100, self.stack_base),
                (0xf0, self.fp),
                (0xf8, LIBRARY + 0x150),
            ]
        } else {
            [
                (0xf8, self.pc),
                (0x98, self.stack_base),
                (0xa0, self.fp),
                (0x10, 0),
            ]
        };
        for (at, value) in places {
            context[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        let context = dump.put(&context);
        let mut thrown = words(&[77, 0, self.code, self.detail, 0, 0]);
        thrown.extend_from_slice(&self.address.to_le_bytes());
        thrown.extend_from_slice(&words(&[2, 0]));
        thrown.extend_from_slice(&1_u64.to_le_bytes());
        thrown.resize(160, 0);
        thrown.extend_from_slice(&words(&[0x200, context]));
        dump.stream(EXCEPTION, &thrown);

        let mut list = words(&[u32::try_from(self.modules.len()).unwrap()]);
        for (base, path, id) in &self.modules {
            let (name, record) = (dump.wide(path), dump.put(id));
            let mut module = base.to_le_bytes().to_vec();
            module.extend_from_slice(&words(&[0x1000, 0, 0, name]));
            module.resize(76, 0);
            module.extend_from_slice(&words(&[u32::try_from(id.len()).unwrap(), record]));
            module.resize(108, 0);
            list.extend_from_slice(&module);
        }
        dump.stream(MODULE_LIST, &list);

        let mut stack: Vec<u8> = self.stack.iter().flat_map(|w| w.to_le_bytes()).collect();
        stack.extend_from_slice(SECRET.as_bytes());
        let memory = dump.put(&stack);
        let mut threads = words(&[1, 77, 0, 0, 0, 0, 0]);
        threads.extend_from_slice(&self.stack_base.to_le_bytes());
        threads.extend_from_slice(&words(&[
            u32::try_from(stack.len()).unwrap(),
            memory,
            0x200,
            context,
        ]));
        dump.stream(THREAD_LIST, &threads);

        let name = dump.wide("CrBrowserMain");
        dump.stream(THREAD_NAMES, &words(&[1, 77, name, 0]));
        dump.stream(
            MISC_INFO,
            &words(&[24, PROCESS_ID | PROCESS_TIMES, 77, 1_000_000, 0, 0]),
        );

        let mut notes = vec![("page-url", SECRET), ("ver", "158.0.8127.88")];
        notes.extend(self.kind.map(|kind| ("ptype", kind)));
        let mut entries = words(&[u32::try_from(notes.len()).unwrap()]);
        for (key, value) in notes {
            let entry = [dump.sized(key.as_bytes()), dump.sized(value.as_bytes())];
            entries.extend_from_slice(&words(&entry));
        }
        let simple = dump.put(&entries);
        let mut info = vec![0; 64];
        info[36..44].copy_from_slice(&words(&[u32::try_from(entries.len()).unwrap(), simple]));
        dump.stream(CRASHPAD_INFO, &info);
        dump.bytes
    }

    fn sent(&self) -> Value {
        let report = parse(&self.bytes(), 5.0).expect("a crash");
        let (props, raw) = properties(&report, 0);
        json!([props, raw])
    }
}

fn functions(sent: &Value, entry: usize) -> Vec<String> {
    sent[1]["$exception_list"][entry]["stacktrace"]["frames"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .map(|frame| frame["function"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn a_linux_crash_names_its_signal_thread_and_walked_frames() {
    let sent = Crash::linux().sent();
    assert_eq!(sent[0]["source"], "native_crash");
    assert_eq!(sent[0]["crash_process"], "browser");
    assert_eq!(sent[0]["crash_signal"], "SIGSEGV");
    assert_eq!(sent[0]["crash_subtype"], "SEGV_MAPERR");
    assert_eq!(sent[0]["crash_thread"], "chrome_main");
    assert_eq!(sent[0]["crash_queue"], "main");
    assert_eq!(sent[0]["crash_uptime_s"], 100);
    assert_eq!(
        functions(&sent, 0),
        [
            "ardia + 0x100",
            "libardia app.so + 0x200",
            "libc.so.6 + 0x300",
            "third party + 0x400"
        ]
    );
    let images = sent[1]["crash_images"].as_array().expect("images");
    assert_eq!(images.len(), 2);
    assert_eq!(images[1]["uuid"], "02".repeat(20));
}

#[test]
fn an_arm_crash_walks_from_its_own_registers() {
    let crash = Crash {
        arch: ARM64,
        kind: Some("gpu-process"),
        ..Crash::linux()
    };
    let sent = crash.sent();
    assert_eq!(sent[0]["source"], "helper_crash");
    assert_eq!(sent[0]["crash_process"], "gpu");
    assert_eq!(sent[0]["crashed_engine_version"], "158.0.8127.88");
    assert_eq!(
        functions(&sent, 0)[..3],
        [
            "ardia + 0x100",
            "libardia app.so + 0x150",
            "libardia app.so + 0x200"
        ]
    );
}

#[test]
fn a_lost_frame_pointer_falls_back_to_the_first_record_on_the_stack() {
    let crash = Crash {
        fp: 3,
        ..Crash::linux()
    };
    assert_eq!(functions(&crash.sent(), 0)[1], "libardia app.so + 0x200");
}

#[test]
fn a_windows_crash_names_its_status_and_the_module_and_offset_it_faulted_in() {
    let sent = Crash::windows().sent();
    assert_eq!(sent[0]["crash_signal"], "EXCEPTION_ACCESS_VIOLATION");
    assert_eq!(sent[0]["crash_subtype"], "ACCESS_WRITE");
    assert_eq!(sent[0]["crash_termination"], "WIN32_EXCEPTION");
    assert_eq!(sent[0]["crash_exception_code"], 0xc000_0005_u32);
    assert_eq!(functions(&sent, 0), ["ntdll.dll + 0x42"]);
    assert_eq!(
        sent[1]["$exception_types"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(
        sent[1]["crash_images"][0]["uuid"],
        "33221100-5544-7766-8899-aabbccddeeff"
    );
}

#[test]
fn nothing_from_memory_folders_or_annotations_leaves_with_a_crash() {
    for crash in [Crash::linux(), Crash::windows()] {
        let sent = crash.sent().to_string();
        for private in [
            "secret",
            "/home",
            "Users",
            "private",
            "hook",
            "overlay",
            "Ardia Files",
        ] {
            assert!(!sent.contains(private), "{private}: {sent}");
        }
    }
}

#[test]
fn a_bare_library_name_is_named_only_when_it_is_a_known_system_one() {
    let shown = |path: &str| {
        let module = Module {
            base: 0,
            size: 1,
            path: path.to_owned(),
            build: None,
        };
        module.is_system()
    };
    for known in [
        "libc.so.6",
        "ld-linux-aarch64.so.1",
        "linux-vdso.so.1",
        "libglib-2.0.so.0",
        "libX11.so.6",
        "libgtk-3.so.0",
    ] {
        assert!(shown(known), "{known}");
    }
    for unknown in [
        "libcompanyname.so",
        "private-hook.so",
        "libc",
        "lib/libc.so.6",
        "",
    ] {
        assert!(!shown(unknown), "{unknown}");
    }
}

#[test]
fn a_dump_without_a_crash_or_from_another_program_is_skipped() {
    for code in NOT_A_CRASH {
        let crash = Crash {
            code,
            ..Crash::linux()
        };
        assert!(parse(&crash.bytes(), 0.0).is_none());
    }
    let mut other = Crash::linux();
    other.modules[0].1 = "/usr/bin/other";
    assert!(parse(&other.bytes(), 0.0).is_none());
}

#[test]
fn every_cut_and_every_damaged_byte_is_read_without_a_panic() {
    for crash in [Crash::linux(), Crash::windows()] {
        let whole = crash.bytes();
        for length in 0..whole.len() {
            let _ = parse(&whole[..length], 0.0);
        }
        for at in 0..whole.len() {
            for value in [0, 0x7f, 0xff] {
                let mut damaged = whole.clone();
                damaged[at] = value;
                let _ = parse(&damaged, 0.0);
            }
        }
    }
}

#[test]
fn a_chain_of_repeated_return_addresses_stops_at_the_step_limit() {
    let repeated = |records: usize| -> Vec<u64> {
        (0..records as u64)
            .flat_map(|index| [STACK + (index + 1) * 16, LIBRARY + 0x200])
            .chain([0, SYSTEM + 0x300])
            .collect()
    };
    let reached = |records| {
        let crash = Crash {
            stack: repeated(records),
            fp: STACK,
            ..Crash::linux()
        };
        functions(&crash.sent(), 0).contains(&"libc.so.6 + 0x300".to_owned())
    };
    assert!(reached(MAX_WALK_STEPS - 1));
    assert!(!reached(MAX_WALK_STEPS));
}

#[test]
fn a_stack_at_the_very_top_of_memory_is_read_without_overflow() {
    let crash = Crash {
        stack: vec![0],
        fp: 3,
        stack_base: u64::MAX - 7,
        ..Crash::linux()
    };
    assert_eq!(functions(&crash.sent(), 0), ["ardia + 0x100"]);
}

#[test]
fn notes_shared_by_every_module_are_read_only_up_to_the_budget() {
    let mut dump = Dump::new();
    let ptype = dump.sized(b"ptype");
    let renderer = dump.sized(b"renderer");
    let simple = dump.put(&words(&[1, ptype, renderer]));
    let long = dump.sized(&[b'x'; MAX_TEXT_BYTES]);
    let mut entries = vec![MAX_COUNT];
    entries.extend((0..MAX_COUNT).flat_map(|_| [long, long]));
    let shared = dump.put(&words(&entries));
    let module = dump.put(&words(&[1, 0, 0, 4, shared, 4, shared]));
    let mut listed = vec![MAX_COUNT];
    listed.extend((0..MAX_COUNT).flat_map(|_| [0, 28, module]));
    let list = dump.put(&words(&listed));
    let mut info = vec![0; 9];
    info.extend([12, simple, 4, list]);
    let info = dump.put(&words(&info)) as usize;
    let started = std::time::Instant::now();
    let found = annotations(&Reader(&dump.bytes), Some(&info));
    assert_eq!(found["ptype"], "renderer");
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}
