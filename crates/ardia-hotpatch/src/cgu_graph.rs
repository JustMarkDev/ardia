use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result};
use object::{Object, ObjectSymbol};

use crate::platform::func_graph::Func;

pub(crate) type Hash = [u8; 32];

const TARGET_PATTERNS: [&str; 5] = [
    "Render>::render",
    "RenderOnce>::render",
    "Pane>::render",
    "Part>::build",
    "Part::build",
];

const DISPATCHER_PATTERNS: [&str; 2] = ["call_hot_fn", "HotFn"];

#[derive(Clone, Debug)]
pub(crate) struct Cgu {
    pub(crate) name: String,
    pub(crate) path: PathBuf,
    pub(crate) hash: Hash,
    pub(crate) size: u64,
    pub(crate) defined: Vec<String>,
    pub(crate) undefined: Vec<String>,
    pub(crate) funcs: Vec<Func>,
}

impl Cgu {
    pub(crate) fn read(path: &Path) -> Result<Self> {
        let data = fs::read(path).with_context(|| format!("couldn't read {}", path.display()))?;
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self::parse(name, path.to_path_buf(), &data)
            .with_context(|| format!("couldn't index {}", path.display()))
    }

    pub(crate) fn parse(name: String, path: PathBuf, data: &[u8]) -> Result<Self> {
        let file = object::File::parse(data)?;
        let mut defined = Vec::new();
        let mut undefined = Vec::new();
        for symbol in file.symbols() {
            let Ok(symbol_name) = symbol.name() else {
                continue;
            };
            if !symbol_name.starts_with('_') {
                continue;
            }
            if symbol.is_undefined() {
                undefined.push(symbol_name.to_owned());
            } else if symbol.is_definition() || symbol.section_index().is_some() {
                defined.push(symbol_name.to_owned());
            }
        }
        Ok(Self {
            name,
            path,
            hash: blake3::hash(data).into(),
            size: data.len() as u64,
            defined,
            undefined,
            funcs: crate::platform::func_graph::functions(&file),
        })
    }
}

pub(crate) fn session_dir(incremental: &Path, crate_name: &str) -> Option<PathBuf> {
    let prefix = format!("{crate_name}-");
    let mut newest: Option<(SystemTime, PathBuf)> = None;
    for crate_dir in fs::read_dir(incremental).ok()?.flatten() {
        if !crate_dir.file_name().to_string_lossy().starts_with(&prefix) {
            continue;
        }
        let Ok(sessions) = fs::read_dir(crate_dir.path()) else {
            continue;
        };
        for session in sessions.flatten() {
            let name = session.file_name().to_string_lossy().into_owned();
            let Ok(meta) = session.metadata() else {
                continue;
            };
            if !name.starts_with("s-") || name.ends_with("-working") || !meta.is_dir() {
                continue;
            }
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            if newest.as_ref().is_none_or(|(time, _)| modified > *time) {
                newest = Some((modified, session.path()));
            }
        }
    }
    newest.map(|(_, path)| path)
}

pub(crate) fn scan(session: &Path) -> Result<Vec<Cgu>> {
    let mut paths: Vec<PathBuf> = fs::read_dir(session)
        .with_context(|| format!("couldn't list {}", session.display()))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "o"))
        .collect();
    paths.sort();
    let workers = std::thread::available_parallelism()
        .map_or(4, |count| count.get())
        .min(16);
    let chunk = paths.len().div_ceil(workers).max(1);
    std::thread::scope(|scope| {
        let handles: Vec<_> = paths
            .chunks(chunk)
            .map(|batch| {
                scope.spawn(move || {
                    batch
                        .iter()
                        .map(|path| Cgu::read(path))
                        .collect::<Result<Vec<_>>>()
                })
            })
            .collect();
        let mut cgus = Vec::with_capacity(paths.len());
        for handle in handles {
            cgus.extend(
                handle
                    .join()
                    .map_err(|_| anyhow::anyhow!("a CGU indexing thread panicked"))??,
            );
        }
        Ok(cgus)
    })
}

pub(crate) fn hashes(cgus: &[Cgu]) -> HashMap<String, Hash> {
    cgus.iter()
        .map(|cgu| (cgu.name.clone(), cgu.hash))
        .collect()
}

pub(crate) fn dirty(previous: &HashMap<String, Hash>, cgus: &[Cgu]) -> Vec<usize> {
    cgus.iter()
        .enumerate()
        .filter(|(_, cgu)| previous.get(&cgu.name) != Some(&cgu.hash))
        .map(|(index, _)| index)
        .collect()
}

fn demangled(symbol: &str) -> String {
    format!(
        "{:#}",
        rustc_demangle::demangle(symbol.strip_prefix('_').unwrap_or(symbol))
    )
}

pub(crate) fn is_hot_target(symbol: &str) -> bool {
    let name = demangled(symbol);
    TARGET_PATTERNS.iter().any(|pattern| name.contains(pattern))
}

pub(crate) fn is_dispatcher(symbol: &str) -> bool {
    let name = demangled(symbol);
    DISPATCHER_PATTERNS
        .iter()
        .any(|pattern| name.contains(pattern))
}

pub(crate) fn is_hot_boundary(symbol: &str) -> bool {
    is_hot_target(symbol) || is_dispatcher(symbol)
}

pub(crate) struct CguGraph {
    pub(crate) cgus: Vec<Cgu>,
    boundary: Vec<bool>,
}

impl CguGraph {
    pub(crate) fn build(cgus: Vec<Cgu>) -> Self {
        let boundary = cgus
            .iter()
            .map(|cgu| cgu.defined.iter().any(|symbol| is_hot_boundary(symbol)))
            .collect();
        Self { cgus, boundary }
    }

    pub(crate) fn boundary_count(&self) -> usize {
        self.boundary.iter().filter(|flag| **flag).count()
    }

    pub(crate) fn complete(
        &self,
        selection: &[usize],
        known: impl Fn(&str) -> bool,
        limit: usize,
    ) -> Result<Vec<usize>, usize> {
        let mut definer: HashMap<&str, usize> = HashMap::new();
        for (index, cgu) in self.cgus.iter().enumerate() {
            for symbol in &cgu.defined {
                definer.entry(symbol.as_str()).or_insert(index);
            }
        }
        let mut chosen: BTreeSet<usize> = selection.iter().copied().collect();
        loop {
            let picked: Vec<usize> = chosen.iter().copied().collect();
            let (_, undefined) = self.symbols(&picked);
            let missing: BTreeSet<usize> = undefined
                .iter()
                .filter(|name| !known(name))
                .filter_map(|name| definer.get(*name).copied())
                .filter(|index| !chosen.contains(index))
                .collect();
            if missing.is_empty() {
                return Ok(picked);
            }
            chosen.extend(missing);
            if chosen.len() > limit {
                return Err(chosen.len());
            }
        }
    }

    pub(crate) fn symbols(&self, selection: &[usize]) -> (HashSet<&str>, BTreeSet<&str>) {
        let defined: HashSet<&str> = selection
            .iter()
            .flat_map(|index| self.cgus[*index].defined.iter().map(String::as_str))
            .collect();
        let undefined = selection
            .iter()
            .flat_map(|index| self.cgus[*index].undefined.iter().map(String::as_str))
            .filter(|symbol| !defined.contains(symbol))
            .collect();
        (defined, undefined)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RENDER: &str =
        "__ZN46_$LT$ardia_ui..Tab$u20$as$u20$gpui..Render$GT$6render17h0123456789abcdefE";

    fn cgu(name: &str, defined: &[&str], undefined: &[&str]) -> Cgu {
        Cgu {
            name: name.into(),
            path: PathBuf::from(name),
            hash: *blake3::hash(name.as_bytes()).as_bytes(),
            size: 100,
            defined: defined.iter().map(|symbol| (*symbol).to_owned()).collect(),
            undefined: undefined
                .iter()
                .map(|symbol| (*symbol).to_owned())
                .collect(),
            funcs: Vec::new(),
        }
    }

    fn sidebar() -> CguGraph {
        CguGraph::build(vec![
            cgu("cgu.00", &[RENDER], &["_draw_sidebar"]),
            cgu("cgu.01", &["_draw_sidebar"], &["_tab_row", "_malloc"]),
            cgu("cgu.02", &["_tab_row"], &["_tab_icon"]),
            cgu("cgu.03", &["_tab_icon"], &[]),
            cgu("cgu.04", &["_settings_page"], &["_tab_icon"]),
            cgu(
                "cgu.05",
                &["_ardia_gpui_call_hot_fn4_settings"],
                &["_settings_page"],
            ),
        ])
    }

    #[test]
    fn mangled_render_impls_and_hot_fn_shims_are_boundaries() {
        assert!(is_hot_boundary(RENDER));
        assert!(is_hot_target(RENDER) && !is_dispatcher(RENDER));
        assert!(is_dispatcher("_ardia_gpui_call_hot_fn4_settings"));
        assert_eq!(sidebar().boundary_count(), 2);
        assert!(!is_hot_boundary(
            "__ZN8ardia_ui7sidebar7tab_row17h0123456789abcdefE"
        ));
    }

    #[test]
    fn closure_symbols_drop_what_the_selection_defines_itself() {
        let graph = sidebar();
        let (defined, undefined) = graph.symbols(&[1, 2]);
        assert!(defined.contains("_tab_row") && defined.contains("_draw_sidebar"));
        assert_eq!(
            undefined.into_iter().collect::<Vec<_>>(),
            ["_malloc", "_tab_icon"]
        );
    }

    #[test]
    fn symbols_the_base_dropped_pull_in_their_defining_units_until_nothing_is_missing() {
        let graph = CguGraph::build(vec![
            cgu("patched", &["_row"], &["_closure", "_malloc", "_in_base"]),
            cgu("closures", &["_closure"], &["_inner"]),
            cgu("inner", &["_inner"], &[]),
            cgu("unrelated", &["_other"], &[]),
            cgu("in_base", &["_in_base"], &[]),
        ]);
        let known = |name: &str| name == "_malloc" || name == "_in_base";
        assert_eq!(graph.complete(&[0], known, 8), Ok(vec![0, 1, 2]));
        assert_eq!(graph.complete(&[0], known, 2), Err(3));
    }

    #[test]
    fn dirty_units_are_the_ones_whose_blake3_hash_moved() {
        let before = vec![cgu("a", &[], &[]), cgu("b", &[], &[])];
        let previous = hashes(&before);
        let mut after = before;
        after[1].hash = *blake3::hash(b"edited").as_bytes();
        after.push(cgu("c", &[], &[]));
        assert_eq!(dirty(&previous, &after), [1, 2]);
    }

    #[test]
    fn the_newest_finished_session_is_picked() {
        let root = std::env::temp_dir().join(format!("hr-wave5-incr-{}", std::process::id()));
        let old = root.join("ardia_ui-1abc/s-old");
        let new = root.join("ardia_ui-1abc/s-new");
        let working = root.join("ardia_ui-1abc/s-newest-working");
        let other = root.join("ardia_ui_tests-2def/s-other");
        for (seconds, dir) in [&old, &new, &working, &other].into_iter().enumerate() {
            fs::create_dir_all(dir).expect("made");
            let stamp =
                SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000 + seconds as u64);
            fs::File::open(dir)
                .and_then(|handle| handle.set_modified(stamp))
                .expect("stamped");
        }
        assert_eq!(session_dir(&root, "ardia_ui"), Some(new));
        assert_eq!(session_dir(&root, "ardia_theme"), None);
        fs::remove_dir_all(&root).expect("cleaned");
    }

    #[test]
    fn object_files_index_their_defined_and_undefined_symbols() {
        use crate::platform::macho::fixture::{Place, macho};
        let data = macho(&[("_tab_row", Place::Text, 0, object::SymbolScope::Linkage)]);
        let parsed = Cgu::parse(
            "cgu.07.rcgu.o".into(),
            PathBuf::from("cgu.07.rcgu.o"),
            &data,
        )
        .expect("parsed");
        assert_eq!(parsed.defined, ["_tab_row"]);
        assert_eq!(parsed.undefined, ["_malloc"]);
        assert_eq!(parsed.hash, *blake3::hash(&data).as_bytes());
    }
}
