use std::collections::{BTreeMap, HashSet};

use super::{MAX_FRAMES, MAX_IMAGES, NativeFrame, Report};

const SIGNATURE: u32 = 0x504d_444d;
const THREAD_LIST: u32 = 3;
const MODULE_LIST: u32 = 4;
const MEMORY_LIST: u32 = 5;
const EXCEPTION: u32 = 6;
const SYSTEM_INFO: u32 = 7;
const MISC_INFO: u32 = 15;
const THREAD_NAMES: u32 = 24;
const CRASHPAD_INFO: u32 = 0x4350_0001;
const ELF_BUILD_ID: u32 = 0x4270_454c;
const PDB_ID: u32 = 0x5344_5352;
const AMD64: u16 = 9;
const ARM64: u16 = 12;
const WINDOWS: u32 = 2;
const LINUX: u32 = 0x8201;
const ANNOTATION_STRING: u16 = 1;
const PROCESS_ID: u32 = 1;
const PROCESS_TIMES: u32 = 2;
const MAIN_QUEUE: &str = "com.apple.main-thread";
const MAX_COUNT: u32 = 4096;
const MAX_TEXT_BYTES: usize = 4096;
const MAX_NOTE_BYTES: usize = 1024 * 1024;
const MAX_SCAN_BYTES: u64 = 64 * 1024;
const MAX_WALK_STEPS: usize = 4 * MAX_FRAMES;
const NOT_A_CRASH: [u32; 3] = [0xffff_ffff, 0x0517_a7ed, 0x0cca_11ed];
const APP_LIBRARY: &str = "libardia_app.so";
const APP_BINARIES: [&str; 3] = ["ardia", "ardia.exe", "chrome"];
const POINTER_BITS: u64 = 0x0000_ffff_ffff_ffff;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn slice(&self, at: usize, length: usize) -> Option<&'a [u8]> {
        self.0.get(at..at.checked_add(length)?)
    }

    fn u16(&self, at: usize) -> Option<u16> {
        Some(u16::from_le_bytes(self.slice(at, 2)?.try_into().ok()?))
    }

    fn u32(&self, at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(self.slice(at, 4)?.try_into().ok()?))
    }

    fn u64(&self, at: usize) -> Option<u64> {
        Some(u64::from_le_bytes(self.slice(at, 8)?.try_into().ok()?))
    }

    fn place(&self, at: usize) -> Option<usize> {
        self.u32(at).map(|value| value as usize)
    }

    fn count(&self, at: usize) -> usize {
        self.u32(at)
            .filter(|count| *count <= MAX_COUNT)
            .unwrap_or(0) as usize
    }

    fn text(&self, at: usize) -> Option<&'a [u8]> {
        let length = self.place(at).filter(|length| *length <= MAX_TEXT_BYTES)?;
        self.slice(at.checked_add(4)?, length)
    }

    fn utf8(&self, at: usize) -> Option<String> {
        let text = String::from_utf8_lossy(self.text(at)?).into_owned();
        Some(text.trim_end_matches('\0').to_owned())
    }

    fn utf16(&self, at: usize) -> Option<String> {
        let units: Vec<u16> = self
            .text(at)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        Some(String::from_utf16_lossy(&units))
    }

    fn streams(&self) -> Option<BTreeMap<u32, usize>> {
        if self.u32(0)? != SIGNATURE {
            return None;
        }
        let directory = self.place(12)?;
        let mut found = BTreeMap::new();
        for index in 0..self.count(8) {
            let at = directory.checked_add(index * 12)?;
            let (kind, size, start) = (self.u32(at)?, self.place(at + 4)?, self.place(at + 8)?);
            if self.slice(start, size).is_some() {
                found.entry(kind).or_insert(start);
            }
        }
        Some(found)
    }
}

struct Module {
    base: u64,
    size: u64,
    path: String,
    build: Option<String>,
}

impl Module {
    fn holds(&self, address: u64) -> bool {
        address >= self.base && address - self.base < self.size
    }

    fn folder(&self) -> &str {
        self.path
            .rfind(['/', '\\'])
            .map_or("", |end| &self.path[..=end])
    }

    fn name(&self) -> &str {
        &self.path[self.folder().len()..]
    }

    fn is_ours(&self, home: &str) -> bool {
        self.folder() == home || self.path == APP_LIBRARY
    }

    fn is_system(&self) -> bool {
        let windows = self
            .path
            .to_ascii_lowercase()
            .get(1..)
            .is_some_and(|rest| rest.starts_with(":\\windows\\"));
        windows
            || super::system_path().is_match(&self.path)
            || super::linux_system_library().is_match(&self.path)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn build_of(reader: &Reader, at: usize, size: usize) -> Option<String> {
    let id = reader.slice(at.checked_add(4)?, size.checked_sub(4)?)?;
    match reader.u32(at)? {
        ELF_BUILD_ID if (16..=64).contains(&id.len()) => Some(hex(id)),
        PDB_ID => {
            let id = id.get(..16)?;
            let swapped = |range: std::ops::Range<usize>| {
                let mut part = id[range].to_vec();
                part.reverse();
                hex(&part)
            };
            Some(format!(
                "{}-{}-{}-{}-{}",
                swapped(0..4),
                swapped(4..6),
                swapped(6..8),
                hex(&id[8..10]),
                hex(&id[10..])
            ))
        }
        _ => None,
    }
}

fn modules(reader: &Reader, stream: Option<&usize>) -> Vec<Module> {
    const RECORD: usize = 108;
    let Some(start) = stream else {
        return Vec::new();
    };
    (0..reader.count(*start))
        .map_while(|index| {
            let at = start + 4 + index * RECORD;
            Some(Module {
                base: reader.u64(at)?,
                size: u64::from(reader.u32(at + 8)?),
                path: reader.utf16(reader.place(at + 20)?).unwrap_or_default(),
                build: build_of(reader, reader.place(at + 80)?, reader.place(at + 76)?),
            })
        })
        .collect()
}

struct Memory<'a>(Vec<(u64, &'a [u8])>);

impl<'a> Memory<'a> {
    fn read(reader: &Reader<'a>, threads: Option<&usize>, ranges: Option<&usize>) -> Self {
        let mut regions = Vec::new();
        for (stream, record, first) in [(threads, 48, 24), (ranges, 16, 0)] {
            let Some(start) = stream else { continue };
            for index in 0..reader.count(*start) {
                let at = start + 4 + index * record + first;
                let region = (|| {
                    let bytes = reader.slice(reader.place(at + 12)?, reader.place(at + 8)?)?;
                    Some((reader.u64(at)?, bytes))
                })();
                regions.extend(region);
            }
        }
        Self(regions)
    }

    fn word(&self, address: u64) -> Option<u64> {
        self.0.iter().find_map(|(start, bytes)| {
            let at = usize::try_from(address.checked_sub(*start)?).ok()?;
            let word = bytes.get(at..at.checked_add(8)?)?;
            Some(u64::from_le_bytes(word.try_into().ok()?))
        })
    }
}

#[derive(Clone, Copy)]
struct Registers {
    pc: u64,
    sp: u64,
    fp: u64,
    link: Option<u64>,
}

fn registers(reader: &Reader, arch: u16, context: usize) -> Option<Registers> {
    let at = |offset: usize| reader.u64(context.checked_add(offset)?);
    match arch {
        AMD64 => Some(Registers {
            pc: at(0xf8)?,
            sp: at(0x98)?,
            fp: at(0xa0)?,
            link: None,
        }),
        ARM64 => Some(Registers {
            pc: at(0x108)?,
            sp: at(0x100)?,
            fp: at(0xf0)?,
            link: Some(at(0xf8)? & POINTER_BITS),
        }),
        _ => None,
    }
}

struct Stack<'a> {
    memory: &'a Memory<'a>,
    modules: &'a [Module],
}

impl Stack<'_> {
    fn known(&self, address: u64) -> bool {
        self.modules.iter().any(|module| module.holds(address))
    }

    fn follow(&self, start: u64, floor: u64, out: &mut Vec<u64>) {
        let (mut frame, mut low) = (start, floor);
        for _ in 0..MAX_WALK_STEPS {
            if out.len() >= MAX_FRAMES || frame < low || !frame.is_multiple_of(8) {
                break;
            }
            let Some(caller) = self.memory.word(frame) else {
                break;
            };
            let Some(returns_to) = frame.checked_add(8).and_then(|at| self.memory.word(at)) else {
                break;
            };
            let returns_to = returns_to & POINTER_BITS;
            if !self.known(returns_to) {
                break;
            }
            if out.last() != Some(&returns_to) {
                out.push(returns_to);
            }
            if caller <= frame {
                break;
            }
            low = frame.saturating_add(16);
            frame = caller;
        }
    }

    fn first_record(&self, sp: u64) -> Option<u64> {
        let first = sp - sp % 8;
        (first..sp.saturating_add(MAX_SCAN_BYTES))
            .step_by(8)
            .map_while(|slot| {
                let caller = self.memory.word(slot)?;
                Some((slot, caller, self.memory.word(slot.checked_add(8)?)?))
            })
            .find(|(slot, caller, returns_to)| {
                caller > slot
                    && caller - slot <= MAX_SCAN_BYTES
                    && caller.is_multiple_of(8)
                    && self.known(returns_to & POINTER_BITS)
            })
            .map(|(slot, _, _)| slot)
    }

    fn walked(&self, registers: Registers) -> Vec<u64> {
        let mut out = vec![registers.pc];
        out.extend(registers.link.filter(|link| self.known(*link)));
        let before = out.len();
        self.follow(registers.fp, registers.sp, &mut out);
        if out.len() == before
            && let Some(record) = self.first_record(registers.sp)
        {
            self.follow(record, registers.sp, &mut out);
        }
        out
    }
}

fn frame_at(address: u64, modules: &[Module], home: &str) -> NativeFrame {
    let Some(module) = modules.iter().find(|module| module.holds(address)) else {
        return NativeFrame {
            image: "???".into(),
            third_party: true,
            ..NativeFrame::default()
        };
    };
    NativeFrame {
        image: module.name().to_owned(),
        offset: i64::try_from(address - module.base).ok(),
        third_party: !module.is_ours(home) && !module.is_system(),
        ..NativeFrame::default()
    }
}

struct Notes<'a> {
    reader: &'a Reader<'a>,
    left: usize,
    found: BTreeMap<String, String>,
}

impl Notes<'_> {
    fn spend(&mut self, bytes: usize) -> Option<()> {
        self.left = self.left.saturating_sub(bytes);
        (self.left > 0).then_some(())
    }

    fn text(&mut self, at: usize) -> Option<String> {
        let place = self.reader.place(at)?;
        self.spend(self.reader.text(place)?.len())?;
        self.reader.utf8(place)
    }

    fn located(&mut self, at: usize) -> Option<usize> {
        self.spend(8)?;
        self.reader.u32(at).filter(|size| *size > 0)?;
        self.reader.place(at + 4)
    }

    fn dictionary(&mut self, at: usize) -> Option<()> {
        let start = self.located(at)?;
        for index in 0..self.reader.count(start) {
            self.spend(8)?;
            let entry = start + 4 + index * 8;
            if let (Some(name), Some(value)) = (self.text(entry), self.text(entry + 4)) {
                self.found.insert(name, value);
            }
        }
        Some(())
    }

    fn annotation_objects(&mut self, at: usize) -> Option<()> {
        let start = self.located(at)?;
        for index in 0..self.reader.count(start) {
            self.spend(12)?;
            let entry = start + 4 + index * 12;
            if self.reader.u16(entry + 4) == Some(ANNOTATION_STRING)
                && let (Some(name), Some(value)) = (self.text(entry), self.text(entry + 8))
            {
                self.found.insert(name, value);
            }
        }
        Some(())
    }

    fn modules(&mut self, at: usize) -> Option<()> {
        let list = self.located(at)?;
        for index in 0..self.reader.count(list) {
            self.spend(12)?;
            let module = self.reader.place(list + 4 + index * 12 + 8)?;
            self.dictionary(module.saturating_add(12));
            self.annotation_objects(module.saturating_add(20));
        }
        Some(())
    }
}

fn annotations(reader: &Reader, stream: Option<&usize>) -> BTreeMap<String, String> {
    let mut notes = Notes {
        reader,
        left: MAX_NOTE_BYTES,
        found: BTreeMap::new(),
    };
    if let Some(info) = stream {
        notes.dictionary(info + 36);
        notes.modules(info + 44);
    }
    notes.found
}

fn thread_name(reader: &Reader, stream: Option<&usize>, thread: u32) -> Option<String> {
    let start = stream?;
    (0..reader.count(*start))
        .map(|index| start + 4 + index * 12)
        .find(|at| reader.u32(*at) == Some(thread))
        .and_then(|at| reader.utf16(usize::try_from(reader.u64(at + 4)?).ok()?))
}

fn process_kind(kind: Option<&String>) -> &'static str {
    match kind.map(String::as_str) {
        None | Some("browser") => "browser",
        Some("renderer" | "extension") => "renderer",
        Some("gpu-process") => "gpu",
        Some("ppapi") => "plugin",
        Some(_) => "utility",
    }
}

const SIGNALS: [(u32, &str); 7] = [
    (4, "SIGILL"),
    (5, "SIGTRAP"),
    (6, "SIGABRT"),
    (7, "SIGBUS"),
    (8, "SIGFPE"),
    (11, "SIGSEGV"),
    (31, "SIGSYS"),
];

fn signal_subtype(signal: u32, code: i32) -> Option<&'static str> {
    Some(match (signal, code) {
        (_, 0) => "SI_USER",
        (_, 128) => "SI_KERNEL",
        (_, -1) => "SI_QUEUE",
        (_, -6) => "SI_TKILL",
        (11, 1) => "SEGV_MAPERR",
        (11, 2) => "SEGV_ACCERR",
        (7, 1) => "BUS_ADRALN",
        (7, 2) => "BUS_ADRERR",
        (7, 3) => "BUS_OBJERR",
        (4, 1) => "ILL_ILLOPC",
        (4, 2) => "ILL_ILLOPN",
        (5, 1) => "TRAP_BRKPT",
        (5, 2) => "TRAP_TRACE",
        (8, 1) => "FPE_INTDIV",
        (8, 2) => "FPE_INTOVF",
        (31, 1) => "SYS_SECCOMP",
        _ => return None,
    })
}

const STATUSES: [(u32, &str); 20] = [
    (0x4000_0015, "STATUS_FATAL_APP_EXIT"),
    (0x8000_0003, "EXCEPTION_BREAKPOINT"),
    (0xc000_0005, "EXCEPTION_ACCESS_VIOLATION"),
    (0xc000_0006, "EXCEPTION_IN_PAGE_ERROR"),
    (0xc000_0017, "STATUS_NO_MEMORY"),
    (0xc000_001d, "EXCEPTION_ILLEGAL_INSTRUCTION"),
    (0xc000_0094, "EXCEPTION_INT_DIVIDE_BY_ZERO"),
    (0xc000_00fd, "EXCEPTION_STACK_OVERFLOW"),
    (0xc000_012d, "STATUS_COMMITMENT_LIMIT"),
    (0xc000_0135, "STATUS_DLL_NOT_FOUND"),
    (0xc000_0139, "STATUS_ENTRYPOINT_NOT_FOUND"),
    (0xc000_0142, "STATUS_DLL_INIT_FAILED"),
    (0xc000_0194, "EXCEPTION_POSSIBLE_DEADLOCK"),
    (0xc000_0374, "STATUS_HEAP_CORRUPTION"),
    (0xc000_0409, "STATUS_STACK_BUFFER_OVERRUN"),
    (0xc000_0417, "STATUS_INVALID_CRUNTIME_PARAMETER"),
    (0xc000_041d, "STATUS_FATAL_USER_CALLBACK_EXCEPTION"),
    (0xc000_0420, "STATUS_ASSERTION_FAILURE"),
    (0xc000_0602, "STATUS_FAIL_FAST_EXCEPTION"),
    (0xe06d_7363, "MSVC_CPP_EXCEPTION"),
];

fn named(table: &[(u32, &str)], value: u32) -> Option<String> {
    table
        .iter()
        .find(|(known, _)| *known == value)
        .map(|(_, name)| (*name).to_owned())
}

fn access(kind: u64) -> Option<&'static str> {
    match kind {
        0 => Some("ACCESS_READ"),
        1 => Some("ACCESS_WRITE"),
        8 => Some("ACCESS_EXECUTE"),
        _ => None,
    }
}

pub(super) fn begins_a_dump(head: &[u8]) -> bool {
    Reader(head).u32(0) == Some(SIGNATURE)
}

pub fn parse(bytes: &[u8], file_time: f64) -> Option<Report> {
    let reader = Reader(bytes);
    let streams = reader.streams()?;
    let system = *streams.get(&SYSTEM_INFO)?;
    let (arch, platform) = (reader.u16(system)?, reader.u32(system + 20)?);
    let thrown = *streams.get(&EXCEPTION)?;
    let code = reader.u32(thrown + 8)?;
    if NOT_A_CRASH.contains(&code) || ![LINUX, WINDOWS].contains(&platform) {
        return None;
    }
    let modules = modules(&reader, streams.get(&MODULE_LIST));
    let main = modules.first()?;
    if !APP_BINARIES.contains(&main.name().to_ascii_lowercase().as_str()) {
        return None;
    }
    let home = main.folder();
    let memory = Memory::read(
        &reader,
        streams.get(&THREAD_LIST),
        streams.get(&MEMORY_LIST),
    );
    let stack = Stack {
        memory: &memory,
        modules: &modules,
    };
    let context = reader
        .u32(thrown + 160)
        .filter(|size| *size > 0)
        .and_then(|_| registers(&reader, arch, reader.place(thrown + 164)?));
    let notes = annotations(&reader, streams.get(&CRASHPAD_INFO));
    let process = process_kind(notes.get("ptype"));
    let browser = process == "browser";
    let mut seen = HashSet::new();
    let process_fact = |flag: u32, offset: usize| {
        let at = streams.get(&MISC_INFO)?;
        reader.u32(at + 4).filter(|flags| flags & flag != 0)?;
        reader.u32(at + offset)
    };
    let started = process_fact(PROCESS_TIMES, 12);
    let written = reader.u32(20)?;
    let as_frames = |addresses: Vec<u64>| -> Vec<NativeFrame> {
        addresses
            .into_iter()
            .map(|address| frame_at(address, &modules, home))
            .collect()
    };
    let mut report = Report {
        time: f64::from(written) * 1000.0,
        file_time,
        process: process.to_owned(),
        images: modules
            .iter()
            .filter(|module| module.is_ours(home))
            .filter_map(|module| Some((module.name().to_owned(), module.build.clone()?)))
            .filter(|(_, build)| seen.insert(build.clone()))
            .take(MAX_IMAGES)
            .collect(),
        app_version: notes.get("ardia-ver").filter(|_| browser).cloned(),
        engine_version: notes.get("ver").filter(|_| !browser).cloned(),
        crashed_thread: reader
            .u32(thrown)
            .and_then(|thread| thread_name(&reader, streams.get(&THREAD_NAMES), thread)),
        uptime_seconds: started
            .and_then(|started| written.checked_sub(started))
            .map(i64::from),
        ..Report::default()
    };
    if platform == LINUX {
        let detail = reader.u32(thrown + 12)?.cast_signed();
        report.termination_namespace = Some("SIGNAL".into());
        report.signal = named(&SIGNALS, code);
        report.crashed_queue = process_fact(PROCESS_ID, 8)
            .zip(reader.u32(thrown))
            .map(|(process, thread)| {
                if process == thread {
                    MAIN_QUEUE
                } else {
                    "other"
                }
            })
            .map(str::to_owned);
        report.exception_subtype = signal_subtype(code, detail).map(str::to_owned);
        report.frames = as_frames(context.map(|at| stack.walked(at)).unwrap_or_default());
    } else {
        report.termination_namespace = Some("WIN32_EXCEPTION".into());
        report.signal = Some(named(&STATUSES, code).unwrap_or(format!("STATUS_{code:08X}")));
        report.exception_codes = Some(format!("0x{code:x}"));
        if matches!(code, 0xc000_0005 | 0xc000_0006) {
            report.exception_subtype = reader.u64(thrown + 40).and_then(access).map(str::to_owned);
        }
        report.frames = as_frames(vec![reader.u64(thrown + 24)?]);
    }
    Some(report)
}

#[cfg(test)]
#[path = "minidump/tests.rs"]
pub(super) mod tests;
