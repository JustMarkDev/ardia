use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use object::read::macho::{FatArch, MachOFatFile32, MachOFatFile64};
use object::{
    Architecture, FileKind, Object, ObjectSection, ObjectSymbol, SectionIndex, SymbolScope,
};

pub(crate) const ANCHOR: &str = "_ardia_hot_anchor";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SymKind {
    Text,
    Const,
    Data,
    Tlv,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BaseSym {
    pub(crate) unslid_addr: u64,
    pub(crate) kind: SymKind,
    pub(crate) exported: bool,
}

pub(crate) struct BaseIndex {
    pub(crate) syms: HashMap<String, BaseSym>,
    pub(crate) anchor_addr: u64,
    pub(crate) uuid: Option<String>,
}

impl BaseIndex {
    pub(crate) fn load(path: &Path) -> Result<Self> {
        let data = fs::read(path).with_context(|| format!("couldn't read {}", path.display()))?;
        Self::parse(&data).with_context(|| format!("couldn't index {}", path.display()))
    }

    pub(crate) fn parse(data: &[u8]) -> Result<Self> {
        let slice = arm64_slice(data)?;
        let syms = defined_symbols(slice)?;
        let uuid = object::File::parse(slice)?
            .mach_uuid()
            .ok()
            .flatten()
            .map(|bytes| bytes.iter().map(|byte| format!("{byte:02x}")).collect());
        let anchor_addr = syms
            .get(ANCHOR)
            .filter(|sym| sym.kind == SymKind::Text)
            .map(|sym| sym.unslid_addr)
            .ok_or_else(|| anyhow!("the binary has no {ANCHOR}; build it with scripts/dev-hot so GPUI's hot reload is linked in"))?;
        Ok(Self {
            syms,
            anchor_addr,
            uuid,
        })
    }

    pub(crate) fn count(&self, kind: SymKind) -> usize {
        self.syms.values().filter(|sym| sym.kind == kind).count()
    }
}

pub(crate) fn arm64_slice(data: &[u8]) -> Result<&[u8]> {
    match FileKind::parse(data)? {
        FileKind::MachOFat32 => {
            let fat = MachOFatFile32::parse(data)?;
            pick_arm64(fat.arches(), data)
        }
        FileKind::MachOFat64 => {
            let fat = MachOFatFile64::parse(data)?;
            pick_arm64(fat.arches(), data)
        }
        FileKind::MachO64 => Ok(data),
        other => bail!("expected an arm64 Mach-O, found {other:?}"),
    }
}

fn pick_arm64<'data, A: FatArch>(arches: &[A], data: &'data [u8]) -> Result<&'data [u8]> {
    let arch = arches
        .iter()
        .find(|arch| arch.architecture() == Architecture::Aarch64)
        .ok_or_else(|| anyhow!("the universal binary has no arm64 slice"))?;
    Ok(arch.data(data)?)
}

pub(crate) fn section_kind(segment: &str, section: &str) -> Option<SymKind> {
    match section {
        "__thread_vars" => Some(SymKind::Tlv),
        "__thread_data" | "__thread_bss" => None,
        "__text" if segment == "__TEXT" => Some(SymKind::Text),
        "__const" => Some(SymKind::Const),
        _ if segment == "__TEXT" || segment == "__DATA_CONST" => Some(SymKind::Const),
        _ => Some(SymKind::Data),
    }
}

pub(crate) fn defined_symbols(data: &[u8]) -> Result<HashMap<String, BaseSym>> {
    let file = object::File::parse(data)?;
    let kinds: HashMap<SectionIndex, Option<SymKind>> = file
        .sections()
        .map(|section| {
            let segment = section.segment_name().ok().flatten().unwrap_or("");
            (
                section.index(),
                section_kind(segment, section.name().unwrap_or("")),
            )
        })
        .collect();
    let mut syms = HashMap::new();
    for symbol in file.symbols() {
        if symbol.is_undefined() {
            continue;
        }
        let Some(Some(kind)) = symbol.section_index().and_then(|index| kinds.get(&index)) else {
            continue;
        };
        let Ok(name) = symbol.name() else {
            continue;
        };
        if !name.starts_with('_') {
            continue;
        }
        let entry = BaseSym {
            unslid_addr: symbol.address(),
            kind: *kind,
            exported: symbol.scope() == SymbolScope::Dynamic,
        };
        match syms.entry(name.to_owned()) {
            Entry::Vacant(slot) => {
                slot.insert(entry);
            }
            Entry::Occupied(mut slot) if entry.exported && !slot.get().exported => {
                slot.insert(entry);
            }
            Entry::Occupied(_) => {}
        }
    }
    Ok(syms)
}

#[cfg(test)]
pub(crate) mod fixture {
    use object::write::{Object, StandardSection, Symbol, SymbolSection};
    use object::{
        Architecture, BinaryFormat, Endianness, SectionKind, SymbolFlags, SymbolKind, SymbolScope,
    };

    pub(crate) enum Place {
        Text,
        Data,
        Got,
        ThreadVars,
    }

    pub(crate) fn macho(symbols: &[(&str, Place, u64, SymbolScope)]) -> Vec<u8> {
        let mut object = Object::new(
            BinaryFormat::MachO,
            Architecture::Aarch64,
            Endianness::Little,
        );
        object.set_mangling(object::write::Mangling::None);
        let text = object.section_id(StandardSection::Text);
        let data = object.section_id(StandardSection::Data);
        let got = object.add_section(
            b"__DATA".to_vec(),
            b"__ardia_got".to_vec(),
            SectionKind::Data,
        );
        let tlv = object.add_section(
            b"__DATA".to_vec(),
            b"__thread_vars".to_vec(),
            SectionKind::TlsVariables,
        );
        for section in [text, data, got, tlv] {
            object.append_section_data(section, &[0; 256], 16);
        }
        for (name, place, offset, scope) in symbols {
            let (section, kind) = match place {
                Place::Text => (text, SymbolKind::Text),
                Place::Data => (data, SymbolKind::Data),
                Place::Got => (got, SymbolKind::Data),
                Place::ThreadVars => (tlv, SymbolKind::Data),
            };
            object.add_symbol(Symbol {
                name: name.as_bytes().to_vec(),
                value: *offset,
                size: 8,
                kind,
                scope: *scope,
                weak: false,
                section: SymbolSection::Section(section),
                flags: SymbolFlags::None,
            });
        }
        object.add_symbol(Symbol {
            name: b"_malloc".to_vec(),
            value: 0,
            size: 0,
            kind: SymbolKind::Text,
            scope: SymbolScope::Dynamic,
            weak: false,
            section: SymbolSection::Undefined,
            flags: SymbolFlags::None,
        });
        object.write().expect("writes a Mach-O fixture")
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::{Place, macho};
    use super::*;

    #[test]
    fn indexes_text_data_and_thread_local_descriptors_with_the_anchor() {
        let data = macho(&[
            (ANCHOR, Place::Text, 0, SymbolScope::Dynamic),
            (
                "__RNvCs1_8ardia_ui7tab_row",
                Place::Text,
                16,
                SymbolScope::Linkage,
            ),
            (
                "__RNvCs1_8ardia_ui6STATIC",
                Place::Data,
                8,
                SymbolScope::Dynamic,
            ),
            (
                "__RNvCs1_8ardia_ui8BUILDING",
                Place::ThreadVars,
                24,
                SymbolScope::Linkage,
            ),
        ]);
        let index = BaseIndex::parse(&data).expect("indexes");
        let anchor = index.syms[ANCHOR].unslid_addr;
        assert_eq!(index.anchor_addr, anchor);
        let row = index.syms["__RNvCs1_8ardia_ui7tab_row"];
        assert_eq!(
            (row.kind, row.exported, row.unslid_addr - anchor),
            (SymKind::Text, false, 16)
        );
        assert_eq!(index.syms["__RNvCs1_8ardia_ui6STATIC"].kind, SymKind::Data);
        assert!(index.syms["__RNvCs1_8ardia_ui6STATIC"].exported);
        assert_eq!(index.syms["__RNvCs1_8ardia_ui8BUILDING"].kind, SymKind::Tlv);
        assert!(!index.syms.contains_key("_malloc"));
        assert_eq!(
            (
                index.count(SymKind::Text),
                index.count(SymKind::Data),
                index.count(SymKind::Tlv)
            ),
            (2, 1, 1)
        );
    }

    #[test]
    fn a_binary_without_the_anchor_is_refused() {
        let data = macho(&[("_main", Place::Text, 0, SymbolScope::Dynamic)]);
        let error = BaseIndex::parse(&data).err().expect("refused").to_string();
        assert!(error.contains(ANCHOR), "{error}");
    }

    #[test]
    fn sections_classify_like_the_dyld_layout() {
        assert_eq!(section_kind("__TEXT", "__text"), Some(SymKind::Text));
        assert_eq!(section_kind("__TEXT", "__const"), Some(SymKind::Const));
        assert_eq!(section_kind("__TEXT", "__cstring"), Some(SymKind::Const));
        assert_eq!(section_kind("__DATA_CONST", "__got"), Some(SymKind::Const));
        assert_eq!(section_kind("__DATA", "__const"), Some(SymKind::Const));
        assert_eq!(section_kind("__DATA", "__bss"), Some(SymKind::Data));
        assert_eq!(section_kind("__DATA", "__thread_vars"), Some(SymKind::Tlv));
        assert_eq!(section_kind("__DATA", "__thread_bss"), None);
        assert_eq!(section_kind("__DATA", "__data"), Some(SymKind::Data));
    }
}
