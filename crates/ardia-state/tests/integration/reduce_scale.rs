use crate::common::World;
use ardia_state::actions::{Action, PageUpdate};
use ardia_state::model::TabPin;
use std::time::{Duration, Instant};

fn seeded(tabs: usize) -> (World, Vec<ardia_state::TabId>) {
    let mut w = World::new();
    let win = w.open();
    let ids: Vec<_> = (0..tabs)
        .map(|i| w.open_tab(&win, &format!("site{i}.example")))
        .collect();
    for chunk in ids.chunks(10).take(tabs / 20) {
        w.act(Action::GroupTabs {
            tabs: chunk.to_vec(),
            name: format!("Group {}", chunk[0].as_str()),
            pinned: false,
        });
    }
    for tab in ids.iter().rev().take(8) {
        w.act(Action::SetPin {
            tab: tab.clone(),
            pin: Some(TabPin::Row),
        });
    }
    (w, ids)
}

fn median(mut spent: Vec<Duration>) -> f64 {
    spent.sort();
    spent[spent.len() / 2].as_secs_f64() * 1e6
}

#[test]
fn a_page_update_and_a_tab_switch_cost_at_scale() {
    for tabs in [50, 500, 2000] {
        let (mut w, ids) = seeded(tabs);
        let target = ids[tabs / 2].clone();
        let mut titles = Vec::new();
        for i in 0..40 {
            let at = Instant::now();
            w.act(Action::UpdatePage {
                tab: target.clone(),
                update: PageUpdate {
                    title: Some(format!("Inbox ({i})")),
                    ..PageUpdate::default()
                },
            });
            titles.push(at.elapsed());
        }
        let mut switches = Vec::new();
        for i in 0..40 {
            let tab = ids[(i * 37) % tabs].clone();
            let at = Instant::now();
            w.act(Action::ActivateTab { tab });
            switches.push(at.elapsed());
        }
        println!(
            "PERF\treduce_scale\ttabs={tabs}\ttitle_us={:.0}\tswitch_us={:.0}",
            median(titles),
            median(switches)
        );
    }
}
