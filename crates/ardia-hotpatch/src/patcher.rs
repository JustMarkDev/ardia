use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use anyhow::{Context, Result, anyhow};

use crate::platform::cgu_graph::{self, CguGraph, Hash};
use crate::platform::func_graph;
use crate::platform::macho::{self, BaseIndex};
use crate::platform::stubs::{self, GOT_SYMBOL};
use crate::platform::wire::PatchMessage;
use crate::platform::wrapper::{self, Invocations};

const CLOSURE_LIMIT: usize = 48;
const LINK_LIMIT: usize = 160;
const BLOCKED_SHOWN: usize = 3;

pub(crate) struct Patcher {
    binary: PathBuf,
    base: BaseIndex,
    invocations: Invocations,
    incremental: PathBuf,
    work_dir: Option<PathBuf>,
    made_dirs: Vec<PathBuf>,
    next: u32,
    committed: HashMap<String, CrateState>,
    pending: Option<(String, CrateState)>,
}

#[derive(Default)]
struct CrateState {
    units: HashMap<String, Hash>,
    funcs: HashMap<String, u64>,
}

impl CrateState {
    fn of(graph: &CguGraph) -> Self {
        Self {
            units: cgu_graph::hashes(&graph.cgus),
            funcs: func_graph::hashes(&graph.cgus),
        }
    }
}

pub(crate) struct BuiltPatch {
    pub(crate) message: PatchMessage,
    pub(crate) cgus: usize,
    pub(crate) bytes: u64,
    pub(crate) rustc_ms: f64,
    pub(crate) link_ms: f64,
    pub(crate) changed: usize,
    pub(crate) reached_boundary: bool,
}

pub(crate) enum PatchError {
    Compile(String),
    NoChange,
    Fallback(String),
    Tool(anyhow::Error),
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Compile(diagnostics) => write!(
                f,
                "doesn't compile; Ardia keeps the last good code\n{diagnostics}"
            ),
            Self::NoChange => f.write_str("no machine code changed"),
            Self::Fallback(reason) => write!(f, "{reason}; press r to rebuild"),
            Self::Tool(error) => write!(f, "patch failed: {error:#}"),
        }
    }
}

impl From<anyhow::Error> for PatchError {
    fn from(error: anyhow::Error) -> Self {
        Self::Tool(error)
    }
}

pub(crate) struct Baseline {
    pub(crate) symbols: usize,
    pub(crate) cgus: usize,
    pub(crate) boundaries: usize,
}

impl Patcher {
    pub(crate) fn new(
        binary: &Path,
        invocations: &Path,
        incremental: PathBuf,
    ) -> Result<(Self, Baseline)> {
        let base = BaseIndex::load(binary)?;
        let invocations = Invocations::load(invocations)?;
        let mut committed = HashMap::new();
        let mut baseline = Baseline {
            symbols: base.syms.len(),
            cgus: 0,
            boundaries: 0,
        };
        for crate_name in invocations.crates.keys() {
            let Some(session) = cgu_graph::session_dir(&incremental, crate_name) else {
                continue;
            };
            let graph = CguGraph::build(cgu_graph::scan(&session)?);
            baseline.cgus += graph.cgus.len();
            baseline.boundaries += graph.boundary_count();
            committed.insert(crate_name.clone(), CrateState::of(&graph));
        }
        let patcher = Self {
            binary: binary.to_path_buf(),
            base,
            invocations,
            incremental,
            work_dir: None,
            made_dirs: Vec::new(),
            next: 0,
            committed,
            pending: None,
        };
        Ok((patcher, baseline))
    }

    pub(crate) fn use_work_dir(&mut self, dir: PathBuf) -> Result<()> {
        if self.work_dir.as_ref() != Some(&dir) {
            if let Some(root) = dir.parent() {
                crate::platform::socket::private_dir(root)?;
            }
            fs::create_dir(&dir).with_context(|| {
                format!(
                    "couldn't make {}; an existing folder is never reused or deleted",
                    dir.display()
                )
            })?;
            self.made_dirs.push(dir.clone());
            self.work_dir = Some(dir);
        }
        Ok(())
    }

    pub(crate) fn base_anchor(&self) -> u64 {
        self.base.anchor_addr
    }

    pub(crate) fn base_uuid(&self) -> Option<&str> {
        self.base.uuid.as_deref()
    }

    pub(crate) fn build(&mut self, crate_name: &str) -> Result<BuiltPatch, PatchError> {
        let invocation = self.invocations.crates.get(crate_name).ok_or_else(|| {
            PatchError::Fallback(format!("no captured rustc invocation for {crate_name}"))
        })?;
        let replay = wrapper::replay(invocation)?;
        if !replay.ok {
            return Err(PatchError::Compile(wrapper::rendered_errors(
                &replay.stderr,
            )));
        }
        let link_started = Instant::now();
        let session = cgu_graph::session_dir(&self.incremental, crate_name).ok_or_else(|| {
            anyhow!(
                "rustc left no incremental session for {crate_name} in {}",
                self.incremental.display()
            )
        })?;
        let graph = CguGraph::build(cgu_graph::scan(&session)?);
        let state = CrateState::of(&graph);
        let empty = CrateState::default();
        let previous = self.committed.get(crate_name).unwrap_or(&empty);
        let dirty = cgu_graph::dirty(&previous.units, &graph.cgus);
        let changed = func_graph::changed(&previous.funcs, &graph.cgus, &dirty);
        if dirty.is_empty() || changed.is_empty() {
            self.committed.insert(crate_name.to_owned(), state);
            return Err(PatchError::NoChange);
        }
        let closure =
            func_graph::climb(&graph.cgus, &changed, &dirty, CLOSURE_LIMIT).map_err(|count| {
                PatchError::Fallback(format!(
                    "the {} changed functions reach {count} codegen units before a hot boundary",
                    changed.len()
                ))
            })?;
        let selection = graph
            .complete(
                &closure.cgus,
                |name| self.base.syms.contains_key(name),
                LINK_LIMIT,
            )
            .map_err(|count| {
                PatchError::Fallback(format!(
                    "the patch needs {count} codegen units for code the base binary dropped"
                ))
            })?;
        let (defined, undefined) = graph.symbols(&selection);
        let keep = func_graph::global_roots(&graph.cgus, &selection, &closure.roots);
        let mut plan = stubs::plan(&defined, &undefined, &self.base.syms, &keep);
        let live = func_graph::live(&graph.cgus, &selection, &closure.roots, &self.base.syms);
        plan.blocked
            .retain(|name| live.refs.contains(name.as_str()));
        if !live.shared_statics.is_empty() {
            let shown: Vec<String> = live
                .shared_statics
                .iter()
                .take(BLOCKED_SHOWN)
                .map(|name| demangled(name))
                .collect();
            return Err(PatchError::Fallback(format!(
                "the patched code would run on its own copy of mutable statics ({})",
                shown.join(", ")
            )));
        }
        if !plan.blocked.is_empty() {
            let shown: Vec<String> = plan
                .blocked
                .iter()
                .take(BLOCKED_SHOWN)
                .map(|name| demangled(name))
                .collect();
            return Err(PatchError::Fallback(format!(
                "the patch reads statics the base binary doesn't export ({}); build it with scripts/dev-hot",
                shown.join(", ")
            )));
        }
        let work_dir = self
            .work_dir
            .as_ref()
            .ok_or_else(|| anyhow!("no patch folder yet; Ardia hasn't said hello"))?;
        self.next += 1;
        let stem = work_dir.join(format!("patch_{}", self.next));
        let asm = stem.with_extension("s");
        let stubs_object = stem.with_extension("o");
        let bundle = stem.with_extension("bundle");
        fs::write(&asm, &plan.asm).with_context(|| format!("couldn't write {}", asm.display()))?;
        assemble(&asm, invocation.deployment_target(), &stubs_object)?;
        let objects: Vec<&Path> = selection
            .iter()
            .map(|index| graph.cgus[*index].path.as_path())
            .collect();
        let bytes = selection.iter().map(|index| graph.cgus[*index].size).sum();
        link_bundle(
            &self.binary,
            invocation.deployment_target(),
            &objects,
            &stubs_object,
            &bundle,
        )?;
        let bundle_data =
            fs::read(&bundle).with_context(|| format!("couldn't read {}", bundle.display()))?;
        let bundle_syms = macho::defined_symbols(&bundle_data)?;
        let message = stubs::payload(
            bundle.to_string_lossy().into_owned(),
            &self.base,
            &bundle_syms,
            &plan,
            &live.funcs,
        )?;
        self.pending = Some((crate_name.to_owned(), state));
        Ok(BuiltPatch {
            message,
            cgus: selection.len(),
            bytes,
            rustc_ms: replay.ms,
            link_ms: link_started.elapsed().as_secs_f64() * 1000.0,
            changed: closure.changed,
            reached_boundary: closure.reached_boundary,
        })
    }

    pub(crate) fn commit(&mut self) {
        if let Some((crate_name, state)) = self.pending.take() {
            self.committed.insert(crate_name, state);
        }
    }

    pub(crate) fn discard(&mut self) {
        self.pending = None;
    }
}

impl Drop for Patcher {
    fn drop(&mut self) {
        for dir in &self.made_dirs {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

fn demangled(symbol: &str) -> String {
    format!(
        "{:#}",
        rustc_demangle::demangle(symbol.strip_prefix('_').unwrap_or(symbol))
    )
}

pub(crate) fn assemble(asm: &Path, platform: &str, object: &Path) -> Result<()> {
    run(Command::new("xcrun")
        .args(["clang", "-c", "-arch", "arm64"])
        .arg(format!("-mmacosx-version-min={platform}"))
        .arg(asm)
        .arg("-o")
        .arg(object))
}

pub(crate) fn link_bundle(
    loader: &Path,
    platform: &str,
    objects: &[&Path],
    stubs: &Path,
    bundle: &Path,
) -> Result<()> {
    let mut link = Command::new("xcrun");
    link.args([
        "ld",
        "-arch",
        "arm64",
        "-platform_version",
        "macos",
        platform,
        platform,
        "-bundle",
        "-bundle_loader",
    ])
    .arg(loader)
    .args([
        "-dead_strip",
        "-exported_symbol",
        stubs::KEEP_SYMBOL,
        "-undefined",
        "dynamic_lookup",
        "-exported_symbol",
        macho::ANCHOR,
        "-exported_symbol",
        GOT_SYMBOL,
    ])
    .args(objects)
    .arg(stubs)
    .arg("-o")
    .arg(bundle);
    run(&mut link)
}

fn run(command: &mut Command) -> Result<()> {
    let output = command
        .output()
        .with_context(|| format!("couldn't run {:?}", command.get_program()))?;
    if output.status.success() {
        return Ok(());
    }
    let program: Vec<String> = std::iter::once(command.get_program())
        .chain(command.get_args().take(2))
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    Err(anyhow!(
        "{} failed: {}",
        program.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

pub(crate) fn crate_of(repo: &Path, file: &Path) -> Option<&'static str> {
    let relative = file.strip_prefix(repo).ok()?;
    let mut parts = relative.components().map(|part| part.as_os_str().to_str());
    if parts.next()? != Some("crates") {
        return None;
    }
    let crate_dir = parts.next()??;
    if parts.next()? != Some("src") {
        return None;
    }
    wrapper::TRACKED_CRATES
        .into_iter()
        .find(|name| name.replace('_', "-") == crate_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::cgu_graph::Cgu;

    const HOST: &str = "#include <stdio.h>
__thread int counter;
__attribute__((noinline, used)) static int tab_icon(int x) { return x + counter; }
__attribute__((noinline)) int tab_row(int x) { return tab_icon(x) + 1; }
void ardia_hot_anchor(void) {}
int main(int argc, char **argv) { printf(\"%d\\n\", tab_row(argc)); return 0; }
";

    const PATCH: &str = "extern __thread int counter;
int tab_icon(int x);
int tab_row(int x) { counter += 1; return tab_icon(x) * 2; }
";

    fn clang(dir: &Path, source: &str, name: &str, args: &[&str]) -> PathBuf {
        let input = dir.join(format!("{name}.c"));
        let output = dir.join(name);
        fs::write(&input, source).expect("source written");
        run(Command::new("xcrun")
            .args(["clang", "-arch", "arm64", "-O1"])
            .args(args)
            .arg(&input)
            .arg("-o")
            .arg(&output))
        .expect("clang builds the fixture");
        output
    }

    #[test]
    fn generated_stubs_assemble_link_and_load_as_a_bundle() {
        let dir = std::env::temp_dir().join(format!("hr-wave5-link-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("made");
        let host = clang(
            &dir,
            HOST,
            "host",
            &[
                "-mmacosx-version-min=14.0",
                "-Wl,-export_dynamic",
                "-Wl,-no_deduplicate",
            ],
        );
        let patch = clang(&dir, PATCH, "patch.o", &["-mmacosx-version-min=14.0", "-c"]);
        let base = BaseIndex::load(&host).expect("host indexes");
        let graph = CguGraph::build(vec![Cgu::read(&patch).expect("patch object indexes")]);
        let (defined, undefined) = graph.symbols(&[0]);
        let plan = stubs::plan(&defined, &undefined, &base.syms, &["_tab_row".to_owned()]);
        assert_eq!(plan.trampolines.iter().collect::<Vec<_>>(), ["_tab_icon"]);
        assert_eq!(plan.tlv_stubs.iter().collect::<Vec<_>>(), ["_counter"]);
        assert!(plan.blocked.is_empty());
        let asm = dir.join("stubs.s");
        let stubs_object = dir.join("stubs.o");
        let bundle = dir.join("patch_1.bundle");
        fs::write(&asm, &plan.asm).expect("stubs written");
        assemble(&asm, "14.0", &stubs_object).expect("stubs assemble");
        link_bundle(&host, "14.0", &[patch.as_path()], &stubs_object, &bundle)
            .expect("bundle links");
        let bundle_syms = macho::defined_symbols(&fs::read(&bundle).expect("bundle reads"))
            .expect("bundle indexes");
        let message = stubs::payload(
            bundle.to_string_lossy().into_owned(),
            &base,
            &bundle_syms,
            &plan,
            &std::collections::HashSet::from(["_tab_row"]),
        )
        .expect("payload");
        assert_eq!(message.aslr_reference, base.anchor_addr);
        assert_eq!(
            message.new_base_address,
            bundle_syms[macho::ANCHOR].unslid_addr
        );
        assert_eq!(
            message.map,
            [(
                base.syms["_tab_row"].unslid_addr,
                bundle_syms["_tab_row"].unslid_addr
            )]
        );
        assert_eq!(
            message.got_fixups,
            [(
                bundle_syms[GOT_SYMBOL].unslid_addr,
                base.syms["_tab_icon"].unslid_addr
            )]
        );
        assert_eq!(
            message.tlv_syncs,
            [(
                bundle_syms["_counter"].unslid_addr,
                base.syms["_counter"].unslid_addr
            )]
        );
        let path = std::ffi::CString::new(bundle.to_string_lossy().into_owned()).expect("path");
        let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        assert!(!handle.is_null(), "the linked bundle loads with dlopen");
        let anchor = unsafe { libc::dlsym(handle, c"ardia_hot_anchor".as_ptr()) };
        assert!(!anchor.is_null(), "the bundle exports its anchor");
        let slide = (anchor as u64).wrapping_sub(message.new_base_address);
        let slot = message.got_fixups[0].0.wrapping_add(slide) as usize as *mut usize;
        unsafe { slot.write(host_icon as extern "C" fn(i32) -> i32 as usize) };
        let descriptor = message.tlv_syncs[0].0.wrapping_add(slide) as usize as *const usize;
        assert_ne!(
            unsafe { descriptor.read() },
            0,
            "dyld bound the thread-local descriptor's thunk"
        );
        let patched = message.map[0].1.wrapping_add(slide) as usize;
        let tab_row = unsafe { std::mem::transmute::<usize, extern "C" fn(i32) -> i32>(patched) };
        assert_eq!(
            tab_row(1),
            202,
            "the patched tab_row reaches the host's tab_icon through the GOT trampoline"
        );
        assert_eq!(tab_row(5), 210);
        fs::remove_dir_all(&dir).expect("cleaned");
    }

    extern "C" fn host_icon(x: i32) -> i32 {
        x + 100
    }

    #[test]
    fn edited_files_map_to_their_hot_crate() {
        let repo = Path::new("/repo");
        assert_eq!(
            crate_of(
                repo,
                Path::new("/repo/crates/ardia-ui/src/sidebar/tab_row.rs")
            ),
            Some("ardia_ui")
        );
        assert_eq!(
            crate_of(repo, Path::new("/repo/crates/ardia-theme/src/tokens.rs")),
            Some("ardia_theme")
        );
        assert_eq!(
            crate_of(repo, Path::new("/repo/crates/ardia-app/src/shell.rs")),
            Some("ardia_app")
        );
        assert_eq!(
            crate_of(repo, Path::new("/repo/crates/ardia-app/tests/smoke.rs")),
            None
        );
        assert_eq!(
            crate_of(repo, Path::new("/repo/crates/ardia-state/src/lib.rs")),
            None
        );
        assert_eq!(
            crate_of(repo, Path::new("/elsewhere/crates/ardia-ui/src/lib.rs")),
            None
        );
    }

    #[test]
    fn errors_tell_the_developer_what_to_do_next() {
        assert_eq!(
            PatchError::Fallback("x".into()).to_string(),
            "x; press r to rebuild"
        );
        assert!(
            PatchError::Compile("error[E0308]".into())
                .to_string()
                .contains("keeps the last good code")
        );
        assert_eq!(
            demangled("__ZN8ardia_ui4ROWS17h0123456789abcdefE"),
            "ardia_ui::ROWS"
        );
    }
}
