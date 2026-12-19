use super::*;
use crate::actions::{Action, NewTab};
use crate::ids::IdGen;
use crate::store::BrowserStore;
use std::sync::Arc;

fn orders(ids: &[TabId]) -> Vec<Vec<TabId>> {
    if ids.is_empty() {
        return vec![Vec::new()];
    }
    (0..ids.len())
        .flat_map(|at| {
            let mut rest = ids.to_vec();
            let first = rest.remove(at);
            orders(&rest).into_iter().map(move |mut order| {
                order.insert(0, first.clone());
                order
            })
        })
        .collect()
}

fn subset(ids: &[TabId], mask: u32) -> Vec<TabId> {
    ids.iter()
        .enumerate()
        .filter(|(at, _)| mask & 1 << at != 0)
        .map(|(_, id)| id.clone())
        .collect()
}

#[test]
fn untidying_agrees_on_both_paths_and_restores_every_order() {
    let store = BrowserStore::in_memory(BrowserState::default(), IdGen::with_launch("t"));
    store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .expect("a window");
    let window = store
        .read(|s| s.windows.keys().next().cloned())
        .expect("a window");
    for site in 0..4 {
        store
            .dispatch(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(format!("https://s{site}.test/")),
                    background: true,
                    ..NewTab::default()
                },
            })
            .expect("a tab");
    }
    let base = store.snapshot();
    let ids: Vec<TabId> = base.window(window.as_str()).expect("a window").tab_ids[..4].to_vec();
    let absent: Vec<TabId> = (0..9).map(|n| TabId::new(format!("gone{n}"))).collect();
    for now in orders(&ids) {
        let mut state = (*base).clone();
        let mut w = (*state.windows[&window]).clone();
        w.tab_ids = now.clone();
        Arc::make_mut(&mut state.windows).insert(window.clone(), Arc::new(w));
        for recorded in 0u32..16 {
            for order in orders(&subset(&ids, recorded)) {
                for moved_mask in 0u32..16 {
                    let moved = subset(&ids, moved_mask);
                    let few = Tidied {
                        scope: TidyScope::Tabs,
                        window: window.clone(),
                        order: order.clone(),
                        moved: moved.clone(),
                        homes: Vec::new(),
                        closed: Vec::new(),
                        groups: 0,
                    };
                    let mut many = few.clone();
                    many.moved.extend(absent.iter().cloned());
                    let undone = untidied_order(&state, &few);
                    assert_eq!(
                        undone,
                        untidied_order(&state, &many),
                        "{now:?} {order:?} {moved:?}"
                    );
                    let stayed = |list: &[TabId]| -> Vec<TabId> {
                        list.iter()
                            .filter(|id| !moved.contains(id))
                            .cloned()
                            .collect()
                    };
                    if recorded == 15 && stayed(&now) == stayed(&order) {
                        assert_eq!(undone.as_ref(), Some(&order), "{now:?} {moved:?}");
                    }
                }
            }
        }
    }
}
