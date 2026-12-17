use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use object::{Object, ObjectSection, ObjectSymbol, RelocationTarget, SymbolIndex};

use crate::platform::cgu_graph::{Cgu, is_dispatcher, is_hot_target};
use crate::platform::macho::{BaseSym, SymKind};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Func {
    pub(crate) name: String,
    pub(crate) hash: u64,
    pub(crate) calls: Vec<String>,
    pub(crate) global: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Closure {
    pub(crate) cgus: Vec<usize>,
    pub(crate) roots: Vec<String>,
    pub(crate) changed: usize,
    pub(crate) reached_boundary: bool,
}

fn data_atoms(file: &object::File<'_>) -> HashMap<SymbolIndex, [u8; 32]> {
    let mut atoms = HashMap::new();
    for section in file.sections() {
        let segment = section.segment_name().ok().flatten();
        if segment == Some("__TEXT") && section.name().ok() == Some("__text") {
            continue;
        }
        let data = section.data().unwrap_or(&[]);
        let start = section.address();
        let index = section.index();
        let mut starts: Vec<(u64, SymbolIndex)> = file
            .symbols()
            .filter(|symbol| !symbol.is_undefined() && symbol.section_index() == Some(index))
            .map(|symbol| (symbol.address().wrapping_sub(start), symbol.index()))
            .collect();
        starts.sort_by_key(|(offset, _)| *offset);
        for (position, (offset, symbol)) in starts.iter().enumerate() {
            let end = starts
                .get(position + 1)
                .map_or(section.size(), |(next, _)| *next);
            let bytes = data.get(*offset as usize..end as usize).unwrap_or(&[]);
            let mut hasher = blake3::Hasher::new();
            hasher.update(&end.wrapping_sub(*offset).to_le_bytes());
            hasher.update(bytes);
            atoms.insert(*symbol, *hasher.finalize().as_bytes());
        }
    }
    atoms
}

struct Reference {
    offset: u64,
    detail: String,
    target: Option<String>,
    data: Option<[u8; 32]>,
}

pub(crate) fn functions(file: &object::File<'_>) -> Vec<Func> {
    let atoms = data_atoms(file);
    let mut funcs = Vec::new();
    for section in file.sections() {
        let segment = section.segment_name().ok().flatten();
        if segment != Some("__TEXT") || section.name().ok() != Some("__text") {
            continue;
        }
        let Ok(data) = section.data() else {
            continue;
        };
        let start = section.address();
        let index = section.index();
        let mut starts: Vec<(u64, String, bool)> = file
            .symbols()
            .filter(|symbol| !symbol.is_undefined() && symbol.section_index() == Some(index))
            .filter_map(|symbol| {
                let name = symbol.name().ok()?;
                name.starts_with('_').then(|| {
                    (
                        symbol.address().wrapping_sub(start),
                        name.to_owned(),
                        symbol.is_global(),
                    )
                })
            })
            .collect();
        starts.sort();
        let mut references: Vec<Reference> = section
            .relocations()
            .map(|(offset, relocation)| {
                let detail = format!(
                    "{:?} {:?} {:?} {} {}",
                    relocation.flags(),
                    relocation.kind(),
                    relocation.encoding(),
                    relocation.size(),
                    relocation.addend()
                );
                let (target, data) = match relocation.target() {
                    RelocationTarget::Symbol(symbol) => (
                        file.symbol_by_index(symbol)
                            .ok()
                            .and_then(|symbol| symbol.name().ok().map(str::to_owned)),
                        atoms.get(&symbol).copied(),
                    ),
                    RelocationTarget::Section(section) => {
                        (Some(format!("section {}", section.0)), None)
                    }
                    _ => (None, None),
                };
                Reference {
                    offset,
                    detail,
                    target,
                    data,
                }
            })
            .collect();
        references.sort_by_key(|reference| reference.offset);
        for (position, (offset, name, global)) in starts.iter().enumerate() {
            let end = starts
                .get(position + 1)
                .map_or(data.len() as u64, |(next, _, _)| *next);
            let bytes = data.get(*offset as usize..end as usize).unwrap_or(&[]);
            let low = references.partition_point(|reference| reference.offset < *offset);
            let high = references.partition_point(|reference| reference.offset < end);
            let mine = &references[low..high];
            let mut calls: Vec<String> = mine
                .iter()
                .filter_map(|reference| reference.target.clone())
                .filter(|target| target != name && !target.starts_with("section "))
                .collect();
            calls.sort();
            calls.dedup();
            funcs.push(Func {
                name: name.clone(),
                hash: content_hash(bytes, *offset, mine),
                calls,
                global: *global,
            });
        }
    }
    funcs
}

fn content_hash(bytes: &[u8], start: u64, references: &[Reference]) -> u64 {
    let mut hasher = blake3::Hasher::new();
    hasher.update(bytes);
    for reference in references {
        hasher.update(&reference.offset.wrapping_sub(start).to_le_bytes());
        hasher.update(reference.detail.as_bytes());
        hasher.update(&[0]);
        hasher.update(reference.target.as_deref().unwrap_or("").as_bytes());
        hasher.update(&[0]);
        if let Some(data) = &reference.data {
            hasher.update(data);
        }
    }
    let digest = hasher.finalize();
    let mut head = [0u8; 8];
    head.copy_from_slice(&digest.as_bytes()[..8]);
    u64::from_le_bytes(head)
}

pub(crate) fn hashes(cgus: &[Cgu]) -> HashMap<String, u64> {
    cgus.iter()
        .flat_map(|cgu| cgu.funcs.iter().map(|func| (func.name.clone(), func.hash)))
        .collect()
}

pub(crate) fn changed<'a>(
    previous: &HashMap<String, u64>,
    cgus: &'a [Cgu],
    dirty: &[usize],
) -> Vec<&'a str> {
    dirty
        .iter()
        .flat_map(|index| cgus[*index].funcs.iter())
        .filter(|func| previous.get(&func.name) != Some(&func.hash))
        .map(|func| func.name.as_str())
        .collect()
}

pub(crate) fn climb(
    cgus: &[Cgu],
    changed: &[&str],
    dirty: &[usize],
    limit: usize,
) -> Result<Closure, usize> {
    let mut callers: HashMap<&str, Vec<(&str, usize)>> = HashMap::new();
    for (index, cgu) in cgus.iter().enumerate() {
        for func in &cgu.funcs {
            for callee in &func.calls {
                callers
                    .entry(callee.as_str())
                    .or_default()
                    .push((func.name.as_str(), index));
            }
        }
    }
    let mut targets: HashMap<String, bool> = HashMap::new();
    let mut dispatchers: HashMap<String, bool> = HashMap::new();
    let mut selected: BTreeSet<usize> = dirty.iter().copied().collect();
    let mut seen: HashSet<&str> = changed.iter().copied().collect();
    let mut queue: VecDeque<&str> = changed.iter().copied().collect();
    let mut reached_boundary = false;
    while let Some(name) = queue.pop_front() {
        if remembered(&mut targets, name, is_hot_target) {
            reached_boundary = true;
            continue;
        }
        let above = callers.get(name).map_or(&[][..], Vec::as_slice);
        if above
            .iter()
            .any(|(caller, _)| remembered(&mut dispatchers, caller, is_dispatcher))
        {
            reached_boundary = true;
            continue;
        }
        for &(caller, index) in above {
            if seen.insert(caller) {
                selected.insert(index);
                queue.push_back(caller);
            }
        }
        if selected.len() > limit {
            return Err(selected.len());
        }
    }
    let mut roots: Vec<String> = seen.into_iter().map(str::to_owned).collect();
    roots.sort();
    Ok(Closure {
        cgus: selected.into_iter().collect(),
        roots,
        changed: changed.len(),
        reached_boundary,
    })
}

pub(crate) struct Live<'a> {
    pub(crate) funcs: HashSet<&'a str>,
    pub(crate) refs: HashSet<&'a str>,
    pub(crate) shared_statics: BTreeSet<&'a str>,
}

pub(crate) fn global_roots(cgus: &[Cgu], selection: &[usize], roots: &[String]) -> Vec<String> {
    let global: HashSet<&str> = selection
        .iter()
        .flat_map(|index| cgus[*index].funcs.iter())
        .filter(|func| func.global)
        .map(|func| func.name.as_str())
        .collect();
    roots
        .iter()
        .filter(|root| global.contains(root.as_str()))
        .cloned()
        .collect()
}

pub(crate) fn live<'a>(
    cgus: &'a [Cgu],
    selection: &[usize],
    roots: &[String],
    base: &HashMap<String, BaseSym>,
) -> Live<'a> {
    let funcs: HashMap<&'a str, &'a Func> = selection
        .iter()
        .flat_map(|index| cgus[*index].funcs.iter())
        .map(|func| (func.name.as_str(), func))
        .collect();
    let defined: HashSet<&'a str> = selection
        .iter()
        .flat_map(|index| cgus[*index].defined.iter().map(String::as_str))
        .collect();
    let mut live = Live {
        funcs: HashSet::new(),
        refs: HashSet::new(),
        shared_statics: BTreeSet::new(),
    };
    let mut queue: VecDeque<&'a Func> = VecDeque::new();
    for root in roots {
        if let Some((name, func)) = funcs.get_key_value(root.as_str())
            && live.funcs.insert(name)
        {
            queue.push_back(func);
        }
    }
    while let Some(func) = queue.pop_front() {
        for target in &func.calls {
            live.refs.insert(target.as_str());
            if let Some((name, callee)) = funcs.get_key_value(target.as_str()) {
                if live.funcs.insert(name) {
                    queue.push_back(callee);
                }
            } else if let Some(name) = defined.get(target.as_str())
                && base.get(*name).is_some_and(|sym| sym.kind == SymKind::Data)
            {
                live.shared_statics.insert(name);
            }
        }
    }
    live
}

fn remembered(memo: &mut HashMap<String, bool>, name: &str, test: fn(&str) -> bool) -> bool {
    if let Some(known) = memo.get(name) {
        return *known;
    }
    let found = test(name);
    memo.insert(name.to_owned(), found);
    found
}

#[cfg(test)]
pub(crate) fn func(name: &str, hash: u64, calls: &[&str]) -> Func {
    Func {
        name: name.to_owned(),
        hash,
        calls: calls.iter().map(|call| (*call).to_owned()).collect(),
        global: true,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    const RENDER: &str =
        "__ZN46_$LT$ardia_ui..Tab$u20$as$u20$gpui..Render$GT$6render17h0123456789abcdefE";
    const HOT_CALL: &str = "__ZN4gpui9hot_patch12call_hot_fn317h0123456789abcdefE";

    fn unit(name: &str, funcs: Vec<Func>) -> Cgu {
        Cgu {
            name: name.into(),
            path: PathBuf::from(name),
            hash: *blake3::hash(name.as_bytes()).as_bytes(),
            size: 100,
            defined: funcs.iter().map(|func| func.name.clone()).collect(),
            undefined: Vec::new(),
            funcs,
        }
    }

    fn crate_units() -> Vec<Cgu> {
        vec![
            unit("panes", vec![func(HOT_CALL, 1, &["_docked_sidebar"])]),
            unit(
                "sidebar",
                vec![
                    func("_docked_sidebar", 2, &["_sidebar_body"]),
                    func("_sidebar_helper", 3, &[]),
                ],
            ),
            unit("body", vec![func("_sidebar_body", 4, &["_tab_row"])]),
            unit("rows", vec![func("_tab_row", 5, &[])]),
            unit(
                "everyone",
                (0..40)
                    .map(|n| func(&format!("_user_{n}"), 6, &["_sidebar_helper"]))
                    .collect(),
            ),
            unit("render", vec![func(RENDER, 7, &["_settings_row"])]),
            unit("settings", vec![func("_settings_row", 8, &[])]),
        ]
    }

    #[test]
    fn only_changed_functions_count_as_edits() {
        let units = crate_units();
        let previous = hashes(&units);
        let mut edited = crate_units();
        edited[1].funcs[0].hash = 99;
        assert_eq!(changed(&previous, &edited, &[1]), ["_docked_sidebar"]);
        assert!(changed(&previous, &edited, &[2]).is_empty());
    }

    #[test]
    fn a_hot_call_target_needs_no_callers_even_when_its_unit_is_widely_used() {
        let units = crate_units();
        let closure = climb(&units, &["_docked_sidebar"], &[1], 3).expect("small");
        assert_eq!(closure.cgus, [1]);
        assert!(closure.reached_boundary);
    }

    #[test]
    fn a_leaf_edit_climbs_function_callers_up_to_the_hot_target() {
        let units = crate_units();
        let closure = climb(&units, &["_tab_row"], &[3], 8).expect("small");
        assert_eq!(closure.cgus, [1, 2, 3]);
        assert!(closure.reached_boundary);
        let render = climb(&units, &["_settings_row"], &[6], 8).expect("small");
        assert_eq!(render.cgus, [5, 6]);
        assert!(render.reached_boundary);
    }

    #[test]
    fn the_live_set_follows_calls_inside_the_bundle_and_finds_duplicated_statics() {
        let mut units = crate_units();
        units[1].funcs[0].calls.push("_sidebar_state".into());
        units[1].defined.push("_sidebar_state".into());
        units[1].funcs[1].calls.push("_helper_state".into());
        units[1].defined.push("_helper_state".into());
        let static_at = |addr| BaseSym {
            unslid_addr: addr,
            kind: SymKind::Data,
            exported: false,
        };
        let base = HashMap::from([
            ("_sidebar_state".to_owned(), static_at(0x10)),
            ("_helper_state".to_owned(), static_at(0x20)),
        ]);
        let live = live(&units, &[1, 2, 3], &["_docked_sidebar".to_owned()], &base);
        let mut names: Vec<&str> = live.funcs.iter().copied().collect();
        names.sort_unstable();
        assert_eq!(names, ["_docked_sidebar", "_sidebar_body", "_tab_row"]);
        assert_eq!(
            live.shared_statics.into_iter().collect::<Vec<_>>(),
            ["_sidebar_state"]
        );
        let closure = climb(&units, &["_tab_row"], &[3], 8).expect("small");
        assert_eq!(
            closure.roots,
            ["_docked_sidebar", "_sidebar_body", "_tab_row"]
        );
        units[2].funcs[0].global = false;
        assert_eq!(
            global_roots(&units, &[1, 2, 3], &closure.roots),
            ["_docked_sidebar", "_tab_row"]
        );
    }

    #[test]
    fn a_widely_called_helper_is_refused_past_the_limit_and_orphans_say_so() {
        let units = crate_units();
        assert_eq!(climb(&units, &["_sidebar_helper"], &[1], 1), Err(2));
        let orphan = climb(&units, &["_user_0"], &[4], 4).expect("small");
        assert_eq!(orphan.cgus, [4]);
        assert!(!orphan.reached_boundary);
    }

    fn object_with(calls: &[(u64, &str)], data: &[(&str, &[u8])]) -> Vec<u8> {
        use object::write::{Object as Writer, Relocation, StandardSection, Symbol, SymbolSection};
        use object::{
            Architecture, BinaryFormat, Endianness, RelocationEncoding, RelocationFlags,
            RelocationKind, SectionKind, SymbolFlags, SymbolKind, SymbolScope,
        };
        let mut out = Writer::new(
            BinaryFormat::MachO,
            Architecture::Aarch64,
            Endianness::Little,
        );
        out.set_mangling(object::write::Mangling::None);
        let text = out.section_id(StandardSection::Text);
        out.append_section_data(
            text,
            &[0, 0, 0, 0x94, 0, 0, 0, 0x94, 0xc0, 0x03, 0x5f, 0xd6],
            4,
        );
        let constants = out.add_section(
            b"__TEXT".to_vec(),
            b"__const".to_vec(),
            SectionKind::ReadOnlyData,
        );
        let symbol = |out: &mut Writer, name: &str, section, value, scope, kind| {
            out.add_symbol(Symbol {
                name: name.as_bytes().to_vec(),
                value,
                size: 0,
                kind,
                scope,
                weak: false,
                section,
                flags: SymbolFlags::None,
            })
        };
        symbol(
            &mut out,
            "_row",
            SymbolSection::Section(text),
            0,
            SymbolScope::Linkage,
            SymbolKind::Text,
        );
        let mut targets = HashMap::new();
        for (name, bytes) in data {
            let at = out.append_section_data(constants, bytes, 1);
            let id = symbol(
                &mut out,
                name,
                SymbolSection::Section(constants),
                at,
                SymbolScope::Compilation,
                SymbolKind::Data,
            );
            targets.insert(*name, id);
        }
        for (offset, name) in calls {
            let target = match targets.get(name) {
                Some(id) => *id,
                None => symbol(
                    &mut out,
                    name,
                    SymbolSection::Undefined,
                    0,
                    SymbolScope::Dynamic,
                    SymbolKind::Text,
                ),
            };
            out.add_relocation(
                text,
                Relocation {
                    offset: *offset,
                    symbol: target,
                    addend: 0,
                    flags: RelocationFlags::Generic {
                        kind: RelocationKind::Relative,
                        encoding: RelocationEncoding::AArch64Call,
                        size: 26,
                    },
                },
            )
            .expect("relocation");
        }
        out.write().expect("object")
    }

    fn row_hash(data: &[u8]) -> u64 {
        let funcs = functions(&object::File::parse(data).expect("parses"));
        funcs
            .iter()
            .find(|func| func.name == "_row")
            .expect("row")
            .hash
    }

    #[test]
    fn reordered_calls_with_identical_bytes_change_the_hash() {
        let forward = row_hash(&object_with(&[(0, "_first"), (4, "_second")], &[]));
        let swapped = row_hash(&object_with(&[(0, "_second"), (4, "_first")], &[]));
        assert_ne!(forward, swapped);
        assert_eq!(
            forward,
            row_hash(&object_with(&[(0, "_first"), (4, "_second")], &[]))
        );
    }

    #[test]
    fn an_equal_length_edit_to_a_referenced_constant_changes_the_hash() {
        let alpha = row_hash(&object_with(&[(0, "l_label")], &[("l_label", b"alpha")]));
        let bravo = row_hash(&object_with(&[(0, "l_label")], &[("l_label", b"bravo")]));
        assert_ne!(alpha, bravo);
    }

    #[test]
    fn functions_split_text_at_symbols_and_hash_their_bytes_and_targets() {
        use object::write::{Object as Writer, Relocation, StandardSection, Symbol, SymbolSection};
        use object::{
            Architecture, BinaryFormat, Endianness, RelocationEncoding, RelocationFlags,
            RelocationKind, SymbolFlags, SymbolKind, SymbolScope,
        };
        let build = |callee: &str, body: [u8; 4]| {
            let mut out = Writer::new(
                BinaryFormat::MachO,
                Architecture::Aarch64,
                Endianness::Little,
            );
            out.set_mangling(object::write::Mangling::None);
            let text = out.section_id(StandardSection::Text);
            out.append_section_data(
                text,
                &[
                    0, 0, 0, 0x94, 0, 0, 0, 0, body[0], body[1], body[2], body[3],
                ],
                4,
            );
            for (name, value, scope) in [
                ("_tab_row", 0, SymbolScope::Linkage),
                ("_tab_icon", 8, SymbolScope::Compilation),
            ] {
                out.add_symbol(Symbol {
                    name: name.as_bytes().to_vec(),
                    value,
                    size: 0,
                    kind: SymbolKind::Text,
                    scope,
                    weak: false,
                    section: SymbolSection::Section(text),
                    flags: SymbolFlags::None,
                });
            }
            let target = out.add_symbol(Symbol {
                name: callee.as_bytes().to_vec(),
                value: 0,
                size: 0,
                kind: SymbolKind::Text,
                scope: SymbolScope::Dynamic,
                weak: false,
                section: SymbolSection::Undefined,
                flags: SymbolFlags::None,
            });
            out.add_relocation(
                text,
                Relocation {
                    offset: 0,
                    symbol: target,
                    addend: 0,
                    flags: RelocationFlags::Generic {
                        kind: RelocationKind::Relative,
                        encoding: RelocationEncoding::AArch64Call,
                        size: 26,
                    },
                },
            )
            .expect("relocation");
            out.write().expect("object")
        };
        let parse = |data: &[u8]| functions(&object::File::parse(data).expect("parses"));
        let base = parse(&build("_tab_label", [1, 2, 3, 4]));
        assert_eq!(
            base.iter()
                .map(|func| func.name.as_str())
                .collect::<Vec<_>>(),
            ["_tab_row", "_tab_icon"]
        );
        assert_eq!(base[0].calls, ["_tab_label"]);
        assert!(base[0].global && !base[1].global);
        assert!(base[1].calls.is_empty());
        let body = parse(&build("_tab_label", [9, 9, 9, 9]));
        assert_eq!(body[0].hash, base[0].hash);
        assert_ne!(body[1].hash, base[1].hash);
        let retargeted = parse(&build("_tab_title", [1, 2, 3, 4]));
        assert_ne!(retargeted[0].hash, base[0].hash);
        assert_eq!(retargeted[1].hash, base[1].hash);
    }
}
