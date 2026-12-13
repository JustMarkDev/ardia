use super::*;

pub fn contributions(slot: SlotId, cx: &App) -> Vec<ContributionInfo> {
    let Some(registry) = cx.try_global::<Registry>() else {
        return Vec::new();
    };
    let table = &registry.table;
    let mut winners = std::collections::HashSet::new();
    table.entries[slot.index()]
        .iter()
        .map(|entry| {
            let silenced = !table.heard(entry.id);
            let shadowed = entry.contribution.mode == Composition::Replace
                && !silenced
                && (winners.contains(&None) || !winners.insert(entry.contribution.key.as_deref()));
            info(
                entry,
                shadowed || silenced || table.muted[slot.index()],
                silenced,
            )
        })
        .collect()
}

pub fn conflicts(cx: &App) -> Vec<SlotConflict> {
    let Some(registry) = cx.try_global::<Registry>() else {
        return Vec::new();
    };
    let table = &registry.table;
    SlotId::ALL
        .iter()
        .flat_map(|slot| {
            let replacers = table.entries[slot.index()].iter().filter(|entry| {
                entry.contribution.mode == Composition::Replace && table.heard(entry.id)
            });
            let mut groups: Vec<(&Entry, Vec<ContributionInfo>)> = Vec::new();
            for entry in replacers {
                if let Some((_, shadowed)) = groups.iter_mut().find(|(winner, _)| {
                    winner
                        .contribution
                        .matches(entry.contribution.key.as_deref())
                }) {
                    shadowed.push(info(entry, true, false));
                } else {
                    groups.push((entry, Vec::new()));
                }
            }
            groups.into_iter().filter_map(move |(winner, shadowed)| {
                (!shadowed.is_empty()).then(|| SlotConflict {
                    slot: *slot,
                    winner: info(winner, false, false),
                    shadowed,
                })
            })
        })
        .collect()
}

pub fn inline_count(slot: SlotId, window: &str, key: Option<&str>) -> usize {
    let private = private_window(window);
    with_table(|table| {
        if !table.active(slot) {
            return 0;
        }
        table.entries[slot.index()]
            .iter()
            .filter(|entry| {
                matches!(
                    entry.contribution.mode,
                    Composition::Prepend | Composition::Append
                ) && table.heard(entry.id)
                    && entry.contribution.matches(key)
                    && (!private || table.allows_private(&entry.contribution.owner))
            })
            .count()
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn keyed_replacements_coexist_and_obey_privacy_mute_and_fallback(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let slot = SlotId::SidebarGroupRow;
            let picked = Rc::new(Cell::new(""));
            let make = |owner: &'static str, mode| {
                let picked = Rc::clone(&picked);
                Contribution::new(owner, slot, mode, move |_, _| {
                    picked.set(owner);
                    div().into_any_element()
                })
            };
            let first = register(make("a", Composition::Replace).for_key("first"), cx);
            let _second = register(make("b", Composition::Replace).for_key("second"), cx);
            let _inline = register(make("badge", Composition::Append).for_key("other"), cx);
            assert_eq!(inline_count(slot, "win", Some("first")), 0);
            assert_eq!(inline_count(slot, "win", Some("other")), 1);
            assert!(conflicts(cx).is_empty());
            assert!(!shown_for(slot, "win", Some("third")));
            let _fallback = register(make("default", Composition::Replace), cx);
            let _extra = register(make("late", Composition::Replace).for_key("first"), cx);
            assert_eq!(conflicts(cx).len(), 1);
            assert_eq!(conflicts(cx)[0].winner.owner.as_ref(), "a");
            let draw = |key| {
                picked.set("stock");
                let _ = compose(slot, "win", Some(key), || div().into_any_element());
                picked.get()
            };
            assert_eq!(draw("first"), "a");
            assert_eq!(draw("second"), "b");
            assert_eq!(draw("third"), "default");
            assert!(first.dispose(cx));
            assert_eq!(draw("first"), "default");
            note_private_window("win", true);
            assert_eq!(draw("second"), "stock");
            assert_eq!(inline_count(slot, "win", Some("other")), 0);
            allow_private_windows("b", true, cx);
            assert_eq!(draw("second"), "b");
            set_muted(slot, true, cx);
            assert_eq!(draw("second"), "stock");
            note_private_window("win", false);
        });
    }
}
