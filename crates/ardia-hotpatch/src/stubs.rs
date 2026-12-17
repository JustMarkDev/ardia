use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write;

use anyhow::{Result, anyhow};

use crate::platform::macho::{ANCHOR, BaseIndex, BaseSym, SymKind};
use crate::platform::wire::PatchMessage;

pub(crate) const GOT_SYMBOL: &str = "___ardia_got";
pub(crate) const KEEP_SYMBOL: &str = "___ardia_keep";
const GOT_SLOT_BYTES: u64 = 8;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct StubPlan {
    pub(crate) asm: String,
    pub(crate) trampolines: BTreeSet<String>,
    pub(crate) got_targets: Vec<u64>,
    pub(crate) tlv_stubs: BTreeSet<String>,
    pub(crate) blocked: Vec<String>,
    pub(crate) keep: Vec<String>,
}

pub(crate) fn plan(
    defined: &HashSet<&str>,
    undefined: &BTreeSet<&str>,
    base: &HashMap<String, BaseSym>,
    keep: &[String],
) -> StubPlan {
    let mut plan = StubPlan {
        keep: keep
            .iter()
            .filter(|name| defined.contains(name.as_str()))
            .cloned()
            .collect(),
        ..StubPlan::default()
    };
    for &name in undefined {
        if name == ANCHOR || defined.contains(name) {
            continue;
        }
        let Some(sym) = base.get(name) else {
            continue;
        };
        match sym.kind {
            SymKind::Text => {
                plan.trampolines.insert(name.to_owned());
                plan.got_targets.push(sym.unslid_addr);
            }
            SymKind::Tlv => {
                plan.tlv_stubs.insert(name.to_owned());
            }
            SymKind::Data | SymKind::Const if sym.exported => {}
            SymKind::Data | SymKind::Const => plan.blocked.push(name.to_owned()),
        }
    }
    plan.asm = assembly(&plan);
    plan
}

fn hidden_global(out: &mut String, name: &str, align: u8) {
    let _ = writeln!(
        out,
        ".globl \"{name}\"\n.private_extern \"{name}\"\n.p2align {align}\n\"{name}\":"
    );
}

fn assembly(plan: &StubPlan) -> String {
    let mut out = String::from(".section __TEXT,__text,regular,pure_instructions\n");
    let _ = writeln!(out, ".globl {ANCHOR}\n.p2align 2\n{ANCHOR}:\n\tret");
    for (slot, name) in plan.trampolines.iter().enumerate() {
        hidden_global(&mut out, name, 2);
        let _ = writeln!(
            out,
            "\tadrp x16, Lardia_got_{slot}@PAGE\n\tldr x16, [x16, Lardia_got_{slot}@PAGEOFF]\n\tbr x16"
        );
    }
    if !plan.tlv_stubs.is_empty() {
        out.push_str(".section __DATA,__thread_vars,thread_local_variables\n");
        for name in &plan.tlv_stubs {
            hidden_global(&mut out, name, 3);
            let _ = writeln!(
                out,
                "\t.quad __tlv_bootstrap\n\t.quad 0\n\t.quad \"{name}$tlv$init\""
            );
        }
        for name in &plan.tlv_stubs {
            let _ = writeln!(out, ".tbss \"{name}$tlv$init\", 8, 3");
        }
    }
    let _ = writeln!(
        out,
        ".section __DATA,__ardia_keep\n.globl {KEEP_SYMBOL}\n.p2align 3\n{KEEP_SYMBOL}:"
    );
    for name in &plan.keep {
        let _ = writeln!(out, "\t.quad \"{name}\"");
    }
    if plan.keep.is_empty() {
        out.push_str("\t.quad 0\n");
    }
    let _ = writeln!(
        out,
        ".section __DATA,__ardia_got\n.globl {GOT_SYMBOL}\n.p2align 3\n{GOT_SYMBOL}:"
    );
    for slot in 0..plan.got_targets.len().max(1) {
        let _ = writeln!(out, "Lardia_got_{slot}:\n\t.quad 0");
    }
    out
}

pub(crate) fn payload(
    lib: String,
    base: &BaseIndex,
    bundle: &HashMap<String, BaseSym>,
    plan: &StubPlan,
    live: &HashSet<&str>,
) -> Result<PatchMessage> {
    let new_base_address = bundle
        .get(ANCHOR)
        .map(|sym| sym.unslid_addr)
        .ok_or_else(|| anyhow!("the patch bundle has no {ANCHOR}"))?;
    let got_base = bundle
        .get(GOT_SYMBOL)
        .map(|sym| sym.unslid_addr)
        .ok_or_else(|| anyhow!("the patch bundle has no {GOT_SYMBOL}"))?;
    let mut map = Vec::new();
    let mut tlv_syncs = Vec::new();
    for (name, sym) in bundle {
        if name == ANCHOR || plan.trampolines.contains(name) {
            continue;
        }
        let Some(host) = base.syms.get(name) else {
            continue;
        };
        match (sym.kind, host.kind) {
            (SymKind::Text, SymKind::Text) if live.contains(name.as_str()) => {
                map.push((host.unslid_addr, sym.unslid_addr))
            }
            (SymKind::Tlv, SymKind::Tlv) => tlv_syncs.push((sym.unslid_addr, host.unslid_addr)),
            _ => {}
        }
    }
    map.sort_unstable();
    tlv_syncs.sort_unstable();
    let got_fixups = (0u64..)
        .zip(&plan.got_targets)
        .map(|(slot, target)| (got_base + slot * GOT_SLOT_BYTES, *target))
        .collect();
    Ok(PatchMessage {
        lib,
        aslr_reference: base.anchor_addr,
        new_base_address,
        map,
        got_fixups,
        tlv_syncs,
    })
}

#[cfg(test)]
mod tests {
    use object::SymbolScope;

    use super::*;
    use crate::platform::macho::defined_symbols;
    use crate::platform::macho::fixture::{Place, macho};

    const ROW: &str = "__RNvNtCs1_8ardia_ui7sidebar7tab_row";
    const ICON: &str = "__RNvNtCs1_8ardia_ui7sidebar8tab_icon";
    const STATIC: &str = "__RNvCs1_8ardia_ui10ROW_COUNT";
    const PRIVATE: &str = "__RNvCs1_8ardia_ui6HIDDEN";
    const BUILDING: &str = "__RNvNtCs1_8ardia_ui5parts8BUILDING";
    const PANE: &str = "__RNvNtCs1_8ardia_ui5panes12DRAWING_PANE";

    fn sym(unslid_addr: u64, kind: SymKind, exported: bool) -> BaseSym {
        BaseSym {
            unslid_addr,
            kind,
            exported,
        }
    }

    fn base() -> BaseIndex {
        let syms = HashMap::from([
            (ANCHOR.to_owned(), sym(0x1_0000_0000, SymKind::Text, true)),
            (ROW.to_owned(), sym(0x1_0000_4000, SymKind::Text, false)),
            (ICON.to_owned(), sym(0x1_0000_8000, SymKind::Text, false)),
            (STATIC.to_owned(), sym(0x1_0200_0000, SymKind::Data, true)),
            (PRIVATE.to_owned(), sym(0x1_0200_0040, SymKind::Data, false)),
            (BUILDING.to_owned(), sym(0x1_0300_0000, SymKind::Tlv, false)),
            (PANE.to_owned(), sym(0x1_0300_0018, SymKind::Tlv, false)),
        ]);
        BaseIndex {
            syms,
            anchor_addr: 0x1_0000_0000,
            uuid: None,
        }
    }

    #[test]
    fn stubs_route_host_functions_through_the_got_and_share_host_thread_locals() {
        let defined = HashSet::from([ROW]);
        let undefined = BTreeSet::from([ICON, STATIC, BUILDING, "_malloc", "_objc_msgSend"]);
        let plan = plan(&defined, &undefined, &base().syms, &[ROW.to_owned()]);
        assert_eq!(plan.trampolines.iter().collect::<Vec<_>>(), [ICON]);
        assert_eq!(plan.got_targets, [0x1_0000_8000]);
        assert_eq!(plan.tlv_stubs.iter().collect::<Vec<_>>(), [BUILDING]);
        assert!(plan.blocked.is_empty());
        let trampoline = format!(
            ".globl \"{ICON}\"\n.private_extern \"{ICON}\"\n.p2align 2\n\"{ICON}\":\n\tadrp x16, Lardia_got_0@PAGE\n\tldr x16, [x16, Lardia_got_0@PAGEOFF]\n\tbr x16\n"
        );
        assert!(plan.asm.contains(&trampoline), "{}", plan.asm);
        assert!(
            plan.asm
                .contains(&format!(".globl {ANCHOR}\n.p2align 2\n{ANCHOR}:\n\tret\n"))
        );
        let descriptor = format!(
            ".section __DATA,__thread_vars,thread_local_variables\n.globl \"{BUILDING}\"\n.private_extern \"{BUILDING}\"\n.p2align 3\n\"{BUILDING}\":\n\t.quad __tlv_bootstrap\n\t.quad 0\n\t.quad \"{BUILDING}$tlv$init\"\n.tbss \"{BUILDING}$tlv$init\", 8, 3\n"
        );
        assert!(plan.asm.contains(&descriptor), "{}", plan.asm);
        assert!(plan.asm.ends_with(&format!(".section __DATA,__ardia_got\n.globl {GOT_SYMBOL}\n.p2align 3\n{GOT_SYMBOL}:\nLardia_got_0:\n\t.quad 0\n")));
        assert!(!plan.asm.contains("_malloc") && !plan.asm.contains(STATIC));
    }

    #[test]
    fn crate_private_statics_block_the_patch() {
        let plan = plan(
            &HashSet::new(),
            &BTreeSet::from([PRIVATE, ROW]),
            &base().syms,
            &[],
        );
        assert_eq!(plan.blocked, [PRIVATE]);
        assert_eq!(plan.got_targets, [0x1_0000_4000]);
    }

    #[test]
    fn an_empty_plan_still_defines_the_anchor_and_got() {
        let plan = plan(&HashSet::new(), &BTreeSet::new(), &base().syms, &[]);
        assert!(
            plan.asm
                .contains(&format!("{GOT_SYMBOL}:\nLardia_got_0:\n\t.quad 0\n"))
        );
        assert!(!plan.asm.contains("__thread_vars"));
    }

    #[test]
    fn the_linked_bundle_yields_the_jump_map_got_fixups_and_tlv_syncs() {
        let defined = HashSet::from([ROW, PANE]);
        let undefined = BTreeSet::from([ICON, STATIC, BUILDING, ANCHOR]);
        let plan = plan(&defined, &undefined, &base().syms, &[ROW.to_owned()]);
        let bundle = defined_symbols(&macho(&[
            (ANCHOR, Place::Text, 0, SymbolScope::Dynamic),
            (ROW, Place::Text, 16, SymbolScope::Linkage),
            (ICON, Place::Text, 32, SymbolScope::Linkage),
            (
                "__RNvCs1_8ardia_ui9new_helper",
                Place::Text,
                48,
                SymbolScope::Linkage,
            ),
            (GOT_SYMBOL, Place::Got, 0, SymbolScope::Dynamic),
            (BUILDING, Place::ThreadVars, 0, SymbolScope::Linkage),
            (PANE, Place::ThreadVars, 24, SymbolScope::Linkage),
            (
                "__RNvCs1_8ardia_ui9FRESH_TLV",
                Place::ThreadVars,
                48,
                SymbolScope::Linkage,
            ),
        ]))
        .expect("bundle indexes");
        let message = payload(
            "/tmp/ardia-hot/7/patch_1.bundle".into(),
            &base(),
            &bundle,
            &plan,
            &HashSet::from([ROW]),
        )
        .expect("payload");
        let at = |name: &str| bundle[name].unslid_addr;
        assert_eq!(message.aslr_reference, 0x1_0000_0000);
        assert_eq!(message.new_base_address, at(ANCHOR));
        assert_eq!(message.map, [(0x1_0000_4000, at(ROW))]);
        assert_eq!(message.got_fixups, [(at(GOT_SYMBOL), 0x1_0000_8000)]);
        let mut syncs = vec![(at(BUILDING), 0x1_0300_0000), (at(PANE), 0x1_0300_0018)];
        syncs.sort_unstable();
        assert_eq!(message.tlv_syncs, syncs);
        assert_eq!(at(PANE) - at(BUILDING), 24);
    }

    #[test]
    fn got_slots_are_consecutive_quads() {
        let undefined = BTreeSet::from([ROW, ICON]);
        let plan = plan(&HashSet::new(), &undefined, &base().syms, &[]);
        let bundle = HashMap::from([
            (ANCHOR.to_owned(), sym(0x10, SymKind::Text, true)),
            (GOT_SYMBOL.to_owned(), sym(0x8000, SymKind::Data, true)),
            (ROW.to_owned(), sym(0x20, SymKind::Text, false)),
            (ICON.to_owned(), sym(0x30, SymKind::Text, false)),
        ]);
        let message =
            payload("p".into(), &base(), &bundle, &plan, &HashSet::from([ROW])).expect("payload");
        assert_eq!(
            message.got_fixups,
            [(0x8000, 0x1_0000_4000), (0x8008, 0x1_0000_8000)]
        );
        assert!(message.map.is_empty());
        assert!(plan.asm.contains("Lardia_got_1:\n\t.quad 0\n"));
    }
}
