#[path = "../../../ardia-state/tests/state_diff/harness.rs"]
mod harness;

use std::collections::HashSet;
use std::rc::Rc;

use ardia_state::actions::GroupPatch;
use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use ardia_state::settings::TabHold;
use ardia_state::{Action, BrowserState, GroupId, ProfileId, SplitId, TabId, WindowId};
use serde_json::{Value, json};

use crate::msg::{Emit, Msg};
use crate::sidebar::drag::{
    ActiveDrag, DragKind, DragSubject, DropContext, DropSpot, LiftPhase, PaneDrag, SplitHalf,
    page_of, split_row_key,
};
use crate::sidebar::model::{Entry, sections};
use crate::window::browser_window::{DroppedTab, drop_tab_actions};
use harness::{Replay, no_entries};

const SCENES: &[(&str, &str)] = &[
    (
        "mixed",
        r#"[
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n1.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n2.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n3.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n4.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n5.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n6.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n7.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n8.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n9.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n10.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n11.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n12.test/"},
        {"op":"pin","t":"t1","as":"tile"},
        {"op":"pin","t":"t2","as":"tile"},
        {"op":"pin","t":"t3","as":"row"},
        {"op":"pin","t":"t4","as":"row"},
        {"op":"group","ts":["t5","t6","t12"],"pinned":false},
        {"op":"groupInside","g":"g0","ts":["t6"]},
        {"op":"split","ts":["t7","t8"]},
        {"op":"split","ts":["t9","t10","t11"]}
    ]"#,
    ),
    (
        "pinned_groups",
        r#"[
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n1.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n2.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n3.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n4.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n5.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n6.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n7.test/"},
        {"op":"pin","t":"t1","as":"row"},
        {"op":"group","ts":["t2","t3"],"pinned":true},
        {"op":"group","ts":["t4","t5","t6"],"pinned":false},
        {"op":"split","ts":["t5","t6"]}
    ]"#,
    ),
];

#[derive(Clone, Debug)]
enum Child {
    Row { lead: TabId, key: TabId },
    Group { group: GroupId },
}

#[derive(Clone, Debug)]
struct Container {
    name: String,
    children: Vec<Child>,
}

#[derive(Clone, Debug)]
enum Source {
    Row(TabId),
    Tile(TabId),
    Split(TabId),
    Group(GroupId),
}

fn containers(entries: &[Entry], name: &str, out: &mut Vec<Container>, replay: &Replay) {
    let mut children = Vec::new();
    for entry in entries {
        match entry {
            Entry::Tab { tab, .. } => children.push(Child::Row {
                lead: tab.id.clone(),
                key: tab.id.clone(),
            }),
            Entry::Split { split, tabs, .. } => {
                if let Some(lead) = tabs.first() {
                    children.push(Child::Row {
                        lead: lead.id.clone(),
                        key: split_row_key(split.id.as_str()),
                    });
                }
            }
            Entry::Group {
                group, children: c, ..
            } => {
                children.push(Child::Group {
                    group: group.id.clone(),
                });
                let inner = format!("g:{}", replay.label_of('g', group.id.as_str()));
                containers(c, &inner, out, replay);
            }
        }
    }
    out.push(Container {
        name: name.to_owned(),
        children,
    });
}

fn scene_replay(ops: &str) -> Replay {
    let mut replay = Replay::start(no_entries);
    for (i, op) in harness::ops(ops).iter().enumerate() {
        let status = replay.step(op, i);
        assert!(status == "ok", "setup op {i} {op} gave {status}");
    }
    replay
}

fn window_of(replay: &Replay) -> WindowId {
    WindowId::from(replay.id_of('w', "w0").expect("w0").as_str())
}

fn context(state: &BrowserState, window: &WindowId, hold: TabHold) -> DropContext {
    let w = state.window(window.as_str()).expect("window");
    let s = sections(state, window.as_str());
    let (pins, groups, tiles, order, splits, folded) = DropContext::tables_for(state, &s);
    let (profile, current) = page_of(s.profile.as_ref(), &w.profile_id);
    DropContext {
        window: window.as_str().to_owned(),
        emit: Emit::inert(),
        pins,
        groups,
        tiles,
        order,
        profile,
        current,
        selection: Rc::new(w.chrome.selection.clone()),
        splits,
        tab_hold: hold,
        folded,
    }
}

struct Tree {
    tiles: Vec<TabId>,
    containers: Vec<Container>,
    frames: Vec<Frame>,
}

#[derive(Clone, Debug)]
struct Frame {
    key: TabId,
    lead: TabId,
    pinned_section: bool,
    lane: (bool, Option<GroupId>),
}

fn frames_of(entries: &[Entry], pinned_section: bool, ctx: &DropContext, out: &mut Vec<Frame>) {
    for entry in entries {
        let (key, lead) = match entry {
            Entry::Tab { tab, .. } => (tab.id.clone(), tab.id.clone()),
            Entry::Split { split, tabs, .. } => match tabs.first() {
                Some(lead) => (split_row_key(split.id.as_str()), lead.id.clone()),
                None => continue,
            },
            Entry::Group { children, .. } => {
                frames_of(children, pinned_section, ctx, out);
                continue;
            }
        };
        let lane = (
            matches!(ctx.pins.get(&lead), Some(Some(TabPin::Row))),
            ctx.groups.get(&lead).cloned(),
        );
        out.push(Frame {
            key,
            lead,
            pinned_section,
            lane,
        });
    }
}

fn seam_after(frames: &[Frame], key: &TabId) -> bool {
    let Some(at) = frames.iter().position(|f| &f.key == key) else {
        return false;
    };
    let ends_section = frames
        .get(at + 1)
        .is_none_or(|next| next.pinned_section != frames[at].pinned_section);
    (ends_section && frames[at].lane.1.is_some())
        || frames.get(at + 1).is_some_and(|next| {
            next.pinned_section == frames[at].pinned_section && next.lane != frames[at].lane
        })
}

fn tree(state: &BrowserState, window: &WindowId, replay: &Replay) -> Tree {
    let s = sections(state, window.as_str());
    let mut out = Vec::new();
    containers(&s.pinned, "pinned", &mut out, replay);
    containers(&s.unpinned, "list", &mut out, replay);
    let ctx = context(state, window, TabHold::Split);
    let mut frames = Vec::new();
    frames_of(&s.pinned, true, &ctx, &mut frames);
    frames_of(&s.unpinned, false, &ctx, &mut frames);
    Tree {
        tiles: ctx.tiles.to_vec(),
        containers: out,
        frames,
    }
}

fn sources(tree: &Tree) -> Vec<Source> {
    let mut out: Vec<Source> = tree.tiles.iter().cloned().map(Source::Tile).collect();
    for c in &tree.containers {
        for child in &c.children {
            out.push(match child {
                Child::Row { lead, key } if key != lead => Source::Split(key.clone()),
                Child::Row { lead, .. } => Source::Row(lead.clone()),
                Child::Group { group, .. } => Source::Group(group.clone()),
            });
        }
    }
    out
}

#[derive(Clone, Debug)]
struct Target {
    abstract_: Value,
    spot: Option<DropSpot>,
    hold: TabHold,
}

fn group_subtree(state: &BrowserState, group: &GroupId) -> HashSet<GroupId> {
    let mut out: HashSet<GroupId> = [group.clone()].into();
    let mut grew = true;
    while grew {
        grew = false;
        for g in state.groups.values() {
            if let Some(parent) = g.parent_id.as_ref()
                && out.contains(parent)
                && out.insert(g.id.clone())
            {
                grew = true;
            }
        }
    }
    out
}

fn child_label(child: &Child, replay: &Replay) -> Value {
    match child {
        Child::Row { lead, .. } => json!({"row": replay.label_of('t', lead.as_str())}),
        Child::Group { group, .. } => json!({"group": replay.label_of('g', group.as_str())}),
    }
}

fn targets(state: &BrowserState, tree: &Tree, source: &Source, replay: &Replay) -> Vec<Target> {
    let t = |id: &TabId| replay.label_of('t', id.as_str());
    let excluded_groups: HashSet<GroupId> = match source {
        Source::Group(g) => group_subtree(state, g),
        _ => HashSet::new(),
    };
    let source_key = match source {
        Source::Row(id) | Source::Tile(id) | Source::Split(id) => Some(id.clone()),
        Source::Group(_) => None,
    };
    let is_source = |child: &Child| match child {
        Child::Row { key, .. } => Some(key) == source_key.as_ref(),
        Child::Group { group, .. } => excluded_groups.contains(group),
    };
    let tab_drag = matches!(source, Source::Row(_) | Source::Tile(_));
    let members: HashSet<TabId> = excluded_groups
        .iter()
        .filter_map(|g| state.groups.get(g))
        .flat_map(|g| g.tab_ids.iter().cloned())
        .collect();
    let frames: Vec<Frame> = tree
        .frames
        .iter()
        .filter(|f| Some(&f.key) != source_key.as_ref() && !members.contains(&f.lead))
        .cloned()
        .collect();
    let mut out = Vec::new();
    let push = |out: &mut Vec<Target>, abstract_: Value, spot: DropSpot| {
        out.push(Target {
            abstract_,
            spot: Some(spot),
            hold: TabHold::Split,
        })
    };
    for c in &tree.containers {
        if let Some(g) = c.name.strip_prefix("g:")
            && excluded_groups
                .iter()
                .any(|x| replay.label_of('g', x.as_str()) == g)
        {
            continue;
        }
        let staying: Vec<&Child> = c.children.iter().filter(|ch| !is_source(ch)).collect();
        for i in 0..=staying.len() {
            let before = staying.get(i).map(|ch| child_label(ch, replay));
            let gap = json!({"in": c.name, "before": before});
            let found = out.len();
            if let Some(Child::Row { key, .. }) = staying.get(i) {
                push(
                    &mut out,
                    json!({"gap": gap, "via": "before"}),
                    DropSpot::BeforeRow(key.clone()),
                );
            }
            if let Some(Child::Row { key, .. }) = i.checked_sub(1).and_then(|p| staying.get(p))
                && seam_after(&frames, key)
            {
                push(
                    &mut out,
                    json!({"gap": gap, "via": "after"}),
                    DropSpot::AfterRow(key.clone()),
                );
            }
            if i == staying.len() && c.name == "list" {
                push(
                    &mut out,
                    json!({"gap": gap, "via": "rowsEnd"}),
                    DropSpot::RowsEnd,
                );
            }
            if i == staying.len() && c.name == "pinned" {
                push(
                    &mut out,
                    json!({"gap": gap, "via": "pinnedEnd"}),
                    DropSpot::PinnedEnd,
                );
            }
            if out.len() == found {
                out.push(Target {
                    abstract_: json!({"gap": gap, "via": "none"}),
                    spot: None,
                    hold: TabHold::Split,
                });
            }
        }
        if tab_drag {
            for child in &staying {
                if let Child::Row { key, lead } = child {
                    for (half, name) in [(SplitHalf::Left, "left"), (SplitHalf::Right, "right")] {
                        push(
                            &mut out,
                            json!({"split": t(lead), "side": name}),
                            DropSpot::Split(key.clone(), half),
                        );
                    }
                    out.push(Target {
                        abstract_: json!({"hold": t(lead)}),
                        spot: Some(DropSpot::Group(key.clone())),
                        hold: TabHold::Group,
                    });
                }
            }
        }
    }
    if tab_drag {
        let staying: Vec<&TabId> = tree
            .tiles
            .iter()
            .filter(|id| Some(*id) != source_key.as_ref())
            .collect();
        for i in 0..=staying.len() {
            let before = staying.get(i).map(|id| json!({"row": t(id)}));
            push(
                &mut out,
                json!({"gap": {"in": "tiles", "before": before}, "via": "tile"}),
                DropSpot::Tile(i),
            );
        }
        for (i, head) in staying.iter().enumerate() {
            push(
                &mut out,
                json!({"folder": t(head)}),
                DropSpot::Folder((*head).clone(), i),
            );
        }
    }
    out
}

fn drag_state(
    ctx: &DropContext,
    state: &BrowserState,
    source: &Source,
    target: &Target,
) -> (TabId, ActiveDrag) {
    let mut subject = DragSubject::Tab;
    let (tab, kind) = match source {
        Source::Row(id) | Source::Split(id) => (id.clone(), DragKind::Row),
        Source::Tile(id) => (id.clone(), DragKind::Tile),
        Source::Group(g) => {
            let group = state.groups.get(g).expect("group");
            let lead = ctx
                .order
                .iter()
                .find(|id| group.tab_ids.contains(id))
                .cloned()
                .expect("a member");
            subject = DragSubject::Group {
                id: g.clone(),
                members: Rc::new(group.tab_ids.iter().cloned().collect()),
                height: 0.0,
            };
            (lead, DragKind::Group)
        }
    };
    let mut s = ActiveDrag::for_test(tab.clone(), kind, ctx);
    s.subject = subject;
    s.grip.lift = LiftPhase::Lifted;
    s.tab_hold = target.hold;
    s.aim.spot = target.spot.clone();
    (tab, s)
}

fn reachable(source: &Source, target: &Target, s: &ActiveDrag) -> bool {
    let row = matches!(source, Source::Row(_));
    let split_ready = s.moving.len() < 2 && !matches!(source, Source::Split(_));
    match &target.spot {
        None => false,
        Some(DropSpot::Tile(_) | DropSpot::Folder(..)) => {
            !matches!(source, Source::Group(_) | Source::Split(_))
        }
        Some(DropSpot::Split(..)) => row && split_ready,
        Some(DropSpot::Group(_)) => row && s.tab_hold == TabHold::Group,
        Some(DropSpot::Pane(..)) => false,
        Some(
            DropSpot::BeforeRow(_)
            | DropSpot::AfterRow(_)
            | DropSpot::RowsEnd
            | DropSpot::PinnedEnd,
        ) => true,
    }
}

fn source_json(source: &Source, replay: &Replay, state: &BrowserState) -> Value {
    let t = |id: &TabId| replay.label_of('t', id.as_str());
    match source {
        Source::Row(id) => json!({"kind": "row", "t": t(id)}),
        Source::Tile(id) => json!({"kind": "tile", "t": t(id)}),
        Source::Split(key) => {
            let split = crate::sidebar::drag::split_row_id(key).unwrap_or_default();
            let lead = state
                .splits
                .get(split)
                .and_then(|s| s.tab_ids().first().cloned())
                .map(|id| t(&id));
            json!({"kind": "split", "t": lead, "s": replay.label_of('s', split)})
        }
        Source::Group(g) => json!({"kind": "group", "g": replay.label_of('g', g.as_str())}),
    }
}

fn describe(msg: &Msg, replay: &Replay) -> String {
    let mut out = format!("{msg:?}");
    let s = replay.store().snapshot();
    for id in s.tabs.keys() {
        out = out.replace(id.as_str(), &replay.label_of('t', id.as_str()));
    }
    for id in s.groups.keys() {
        out = out.replace(id.as_str(), &replay.label_of('g', id.as_str()));
    }
    out
}

fn apply(replay: &mut Replay, window: &WindowId, messages: Vec<Msg>) -> Vec<String> {
    let mut refused = Vec::new();
    let now = replay.now() + 1000;
    for msg in messages {
        match msg {
            Msg::Store(Action::PushToast { .. }) => refused.push("toast".to_owned()),
            Msg::Store(action) => {
                if let Err(e) = replay.store().dispatch_at(action, now) {
                    refused.push(format!("error:{e}"));
                }
            }
            Msg::DropTab {
                tab,
                before,
                group,
                pin,
            } => {
                let store = replay.store();
                let state = store.snapshot();
                drop_tab_actions(
                    &state,
                    window,
                    DroppedTab {
                        tab,
                        before,
                        group,
                        pin,
                    },
                    &mut |action| {
                        let _ = store.dispatch_at(action, now);
                    },
                    &|| store.snapshot(),
                );
            }
            other => refused.push(format!("unhandled:{other:?}")),
        }
    }
    replay.settle();
    refused
}

fn invariants(before: &BrowserState, after: &BrowserState) -> Vec<String> {
    let mut broken = Vec::new();
    let ids = |s: &BrowserState| s.tabs.keys().cloned().collect::<HashSet<TabId>>();
    if ids(before) != ids(after) {
        broken.push("tab set changed".to_owned());
    }
    let mut seen = HashSet::new();
    for w in after.windows.values() {
        for t in &w.tab_ids {
            if !seen.insert(t.clone()) {
                broken.push(format!("{} listed twice", t.as_str()));
            }
            if !after.tabs.contains_key(t) {
                broken.push(format!("{} listed but gone", t.as_str()));
            }
        }
    }
    if seen.len() != after.tabs.len() {
        broken.push("a tab is in no window".to_owned());
    }
    for g in after.groups.values() {
        if g.tab_ids.is_empty() {
            broken.push(format!("empty group {}", g.id.as_str()));
        }
        if let Some(parent) = g.parent_id.as_ref() {
            match after.groups.get(parent) {
                Some(p) if g.tab_ids.iter().all(|t| p.tab_ids.contains(t)) => {}
                Some(_) => broken.push(format!("{} not inside its parent", g.id.as_str())),
                None => broken.push(format!("{} has a missing parent", g.id.as_str())),
            }
        }
    }
    for s in after.splits.values() {
        if s.pane_count() > ardia_state::splits::MAX_SPLIT_PANES {
            broken.push("split over the pane limit".to_owned());
        }
        let lanes: HashSet<bool> = s
            .tab_ids()
            .iter()
            .filter_map(|t| after.tabs.get(t))
            .map(|t| matches!(t.pin, Some(TabPin::Row)))
            .collect();
        if lanes.len() > 1 {
            broken.push("split spans pinned and unpinned".to_owned());
        }
    }
    broken
}

fn run_cases() -> Vec<Value> {
    let mut out = Vec::new();
    for (scene, ops) in SCENES {
        let base = scene_replay(ops);
        let window = window_of(&base);
        let state = base.store().snapshot();
        let tree = tree(&state, &window, &base);
        for source in sources(&tree) {
            for target in targets(&state, &tree, &source, &base) {
                let mut replay = scene_replay(ops);
                let state = replay.store().snapshot();
                let ctx = context(&state, &window, target.hold);
                let (tab, drag) = drag_state(&ctx, &state, &source, &target);
                let reach = reachable(&source, &target, &drag);
                let source_value = source_json(&source, &replay, &state);
                let mut case = json!({
                    "scene": scene,
                    "ops": harness::ops(ops),
                    "source": source_value,
                    "target": target.abstract_,
                    "spot": format!("{:?}", target.spot),
                    "hold": format!("{:?}", target.hold),
                    "reach": reach,
                });
                if reach {
                    let messages = ctx.messages(&tab, &drag);
                    let said: Vec<String> = messages.iter().map(|m| describe(m, &replay)).collect();
                    let refused = apply(&mut replay, &window, messages);
                    let after = replay.store().snapshot();
                    case["msgs"] = json!(said);
                    case["refused"] = json!(refused);
                    case["broken"] = json!(invariants(&state, &after));
                    case["proj"] = replay.project();
                }
                out.push(case);
            }
        }
    }
    out
}

fn outcome(msgs: &Value) -> String {
    let said: Vec<&str> = msgs
        .as_array()
        .map(|m| m.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let has = |name: &str| said.iter().any(|m| m.contains(name));
    let kind = if said.is_empty() {
        "Refuse(nothing)"
    } else if has("PushToast") {
        "Refuse(toast)"
    } else if has("CreateGroup") {
        "Group(hold)"
    } else if has("MoveGroup") {
        "MoveGroup"
    } else if has("DropIntoSplit") {
        "JoinSplit"
    } else if has("SwapPanes") {
        "Swap"
    } else if has("AddToTileFolder") {
        "Folder"
    } else if has("pin: Some(true)") {
        "Pin(tile)"
    } else if has("pin: Some(Row)") {
        "Pin(row)"
    } else if has("DropTabsInProfile") {
        "OtherProfile"
    } else {
        "Reorder"
    };
    kind.to_owned()
}

#[test]
fn every_enumerated_drop_keeps_tabs_groups_and_splits_whole() {
    let cases = run_cases();
    let reached = cases.iter().filter(|c| c["reach"] == json!(true)).count();
    let broken: Vec<String> = cases
        .iter()
        .filter(|c| c["broken"].as_array().is_some_and(|b| !b.is_empty()))
        .map(|c| {
            format!(
                "{} {} {} {}",
                c["scene"], c["source"], c["target"], c["broken"]
            )
        })
        .collect();
    let mut outcomes: std::collections::BTreeMap<String, usize> = Default::default();
    for case in cases.iter().filter(|c| c["reach"] == json!(true)) {
        *outcomes.entry(outcome(&case["msgs"])).or_default() += 1;
    }
    println!(
        "drop cases: {} enumerated, {} reachable, outcomes {:?}",
        cases.len(),
        reached,
        outcomes
    );
    assert!(
        broken.is_empty(),
        "{} drops broke an invariant:\n{}",
        broken.len(),
        broken.join("\n")
    );
}

#[test]
#[ignore = "@mantrakp04 until 2027-02-28: opt-in, driven by tests/drop_cases/diff.mjs with DROP_CASES_OUT, #4901"]
fn dump_drop_cases() {
    let out = std::env::var("DROP_CASES_OUT").expect("DROP_CASES_OUT");
    std::fs::write(out, serde_json::to_string(&run_cases()).expect("json")).expect("write");
}

fn drop_once(scene: usize, source: &str, spot: &str) -> Value {
    let ops = SCENES[scene].1;
    let mut replay = scene_replay(ops);
    let window = window_of(&replay);
    let state = replay.store().snapshot();
    let id = |label: &str| TabId::from(replay.id_of('t', label).expect("tab").as_str());
    let source = match source.strip_prefix('T') {
        Some(tile) => Source::Tile(id(tile)),
        None => Source::Row(id(source)),
    };
    let spot = match spot.split_once(':') {
        Some(("before", t)) => DropSpot::BeforeRow(id(t)),
        Some(("after", t)) => DropSpot::AfterRow(id(t)),
        _ => DropSpot::RowsEnd,
    };
    let target = Target {
        abstract_: Value::Null,
        spot: Some(spot),
        hold: TabHold::Split,
    };
    let ctx = context(&state, &window, target.hold);
    let (tab, drag) = drag_state(&ctx, &state, &source, &target);
    let messages = ctx.messages(&tab, &drag);
    apply(&mut replay, &window, messages);
    replay.project()
}

#[test]
fn a_group_dragged_out_of_its_only_child_parent_is_promoted_to_root() {
    let ops = r#"[
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://nested.test/"},
        {"op":"group","ts":["t0"],"pinned":false},
        {"op":"groupInside","g":"g0","ts":["t0"]}
    ]"#;
    let mut replay = scene_replay(ops);
    let window = window_of(&replay);
    let state = replay.store().snapshot();
    let inner = state
        .groups
        .values()
        .find(|group| group.parent_id.is_some())
        .expect("the nested group")
        .id
        .clone();
    let target = Target {
        abstract_: Value::Null,
        spot: Some(DropSpot::RowsEnd),
        hold: TabHold::Split,
    };
    let ctx = context(&state, &window, target.hold);
    let source = Source::Group(inner);
    let (tab, drag) = drag_state(&ctx, &state, &source, &target);
    let refused = apply(&mut replay, &window, ctx.messages(&tab, &drag));
    assert!(
        refused.is_empty(),
        "the group drop was refused: {refused:?}"
    );
    let projection = replay.project();
    assert!(projection["groups"].get("g0").is_none());
    assert_eq!(projection["groups"]["g1"]["parent"], Value::Null);
    assert_eq!(projection["groups"]["g1"]["tabs"], json!(["t0"]));
}

fn order_of(proj: &Value) -> String {
    proj["windows"][0]["order"]["p0"]
        .as_array()
        .map(|o| {
            o.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

#[test]
fn a_tile_dropped_into_a_nested_group_leaves_the_rows_around_it_in_place() {
    let proj = drop_once(0, "Tt1", "before:t6");
    assert_eq!(order_of(&proj), "t2 t3 t4 t0 t5 t1 t6 t12 t7 t8 t9 t10 t11");
    assert_eq!(proj["groups"]["g1"]["tabs"], json!(["t1", "t6"]));
}

#[test]
fn a_row_dropped_on_the_seam_above_a_group_stays_outside_it() {
    let proj = drop_once(0, "t3", "after:t0");
    assert_eq!(order_of(&proj), "t1 t2 t4 t0 t3 t5 t6 t12 t7 t8 t9 t10 t11");
    assert_eq!(proj["groups"]["g0"]["tabs"], json!(["t5", "t6", "t12"]));
}

#[test]
fn a_row_dragged_out_of_a_nested_group_to_the_end_leaves_every_group() {
    let proj = drop_once(0, "t6", "end");
    assert_eq!(order_of(&proj), "t1 t2 t3 t4 t0 t5 t12 t7 t8 t9 t10 t11 t6");
    assert_eq!(proj["groups"]["g0"]["tabs"], json!(["t5", "t12"]));
    assert!(proj["groups"].get("g1").is_none());
}

#[test]
fn a_row_dropped_from_a_nested_group_into_its_parent_leaves_only_the_child() {
    let proj = drop_once(0, "t6", "before:t12");
    assert_eq!(proj["groups"]["g0"]["tabs"], json!(["t5", "t6", "t12"]));
    assert!(proj["groups"].get("g1").is_none());
}

#[test]
fn a_row_dropped_after_a_pinned_row_above_a_pinned_group_becomes_a_pinned_row() {
    let proj = drop_once(1, "t3", "after:t1");
    assert_eq!(order_of(&proj), "t1 t3 t2 t0 t4 t5 t6 t7");
    assert_eq!(proj["groups"]["g0"]["tabs"], json!(["t2"]));
}

fn window_order(state: &BrowserState, window: &WindowId) -> Vec<TabId> {
    state
        .window(window.as_str())
        .expect("window")
        .tab_ids
        .clone()
}

#[test]
fn a_folder_dropped_in_another_profiles_rows_moves_its_tabs_to_that_profile() {
    let mut replay = scene_replay(
        r#"[
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n1.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n2.test/"},
        {"op":"pin","t":"t1","as":"tile"},
        {"op":"pin","t":"t2","as":"tile"},
        {"op":"createProfile","name":"Work"},
        {"op":"switchProfile","w":"w0","p":"p1"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n3.test/"},
        {"op":"switchProfile","w":"w0","p":"p0"}
    ]"#,
    );
    let window = window_of(&replay);
    let id = |label: &str| TabId::from(replay.id_of('t', label).expect("tab").as_str());
    let (t1, t2, t3) = (id("t1"), id("t2"), id("t3"));
    let work = ProfileId::from(replay.id_of('p', "p1").expect("profile").as_str());
    let now = replay.now() + 1000;
    for action in [
        Action::AddToTileFolder {
            tabs: vec![t2.clone()],
            onto: t1.clone(),
            before: None,
        },
        Action::SwitchProfile {
            window: window.clone(),
            profile: work.clone(),
        },
    ] {
        replay.store().dispatch_at(action, now).expect("setup");
    }
    replay.settle();
    let state = replay.store().snapshot();
    let folder = state
        .tab(t1.as_str())
        .and_then(|t| t.pin.as_ref())
        .and_then(TabPin::folder)
        .map(|f| f.id.clone())
        .expect("a folder");
    let ctx = context(&state, &window, TabHold::Split);
    assert!(ctx.current && ctx.order.contains(&t3) && !ctx.pins.contains_key(&t1));
    let mut drag = ActiveDrag::for_test(t1.clone(), DragKind::Tile, &ctx);
    drag.grip.lift = LiftPhase::Lifted;
    drag.subject = DragSubject::Folder {
        id: folder,
        members: Rc::new(vec![t1.clone(), t2.clone()]),
    };
    drag.aim.spot = Some(DropSpot::BeforeRow(t3.clone()));
    let messages = ctx.messages(&t1, &drag);
    let refused = apply(&mut replay, &window, messages);
    assert!(refused.is_empty(), "{refused:?}");
    let after = replay.store().snapshot();
    for tab in [&t1, &t2] {
        assert_eq!(after.tab(tab.as_str()).expect("tab").profile_id, work);
    }
    let order: Vec<TabId> = window_order(&after, &window)
        .into_iter()
        .filter(|t| [&t1, &t2, &t3].contains(&t))
        .collect();
    assert_eq!(order, vec![t1, t2, t3]);
}

#[test]
fn a_row_dropped_above_a_collapsed_group_whose_first_tab_is_hidden_lands_above_the_group() {
    let mut replay = scene_replay(
        r#"[
        {"op":"newTab","w":"w0","bg":true,"opener":null},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n2.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n3.test/"},
        {"op":"group","ts":["t1","t2"],"pinned":false}
    ]"#,
    );
    let window = window_of(&replay);
    let id = |label: &str| TabId::from(replay.id_of('t', label).expect("tab").as_str());
    let (t1, t2, t3) = (id("t1"), id("t2"), id("t3"));
    let group = GroupId::new(replay.id_of('g', "g0").expect("group").as_str());
    let now = replay.now() + 1000;
    for action in [
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("newTabOpens", "commandBar"),
            from_sync: false,
        },
        Action::UpdateGroup {
            group: group.clone(),
            patch: GroupPatch {
                collapsed: Some(true),
                ..GroupPatch::default()
            },
        },
    ] {
        replay.store().dispatch_at(action, now).expect("setup");
    }
    replay.settle();
    let state = replay.store().snapshot();
    let ctx = context(&state, &window, TabHold::Split);
    assert!(!ctx.order.contains(&t1) && ctx.order.contains(&t2));
    let header = crate::sidebar::drag_motion::group_row_key(&group);
    let target = Target {
        abstract_: Value::Null,
        spot: Some(DropSpot::BeforeRow(header)),
        hold: TabHold::Split,
    };
    let (tab, drag) = drag_state(&ctx, &state, &Source::Row(t3.clone()), &target);
    let messages = ctx.messages(&tab, &drag);
    apply(&mut replay, &window, messages);
    let after = replay.store().snapshot();
    let order: Vec<TabId> = window_order(&after, &window)
        .into_iter()
        .filter(|t| [&t1, &t2, &t3].contains(&t))
        .collect();
    assert_eq!(order, vec![t3, t1.clone(), t2.clone()]);
    assert_eq!(
        after.groups.get(&group).expect("group").tab_ids,
        vec![t1, t2]
    );
}

#[test]
fn drops_above_a_group_led_by_a_reversed_split_land_above_the_whole_group() {
    let ops = r#"[
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n1.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n2.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n3.test/"},
        {"op":"group","ts":["t1","t2"],"pinned":false},
        {"op":"split","ts":["t1","t2"]}
    ]"#;
    let drop = |collapse: bool, dragged: &str| {
        let mut replay = scene_replay(ops);
        let window = window_of(&replay);
        let id = |label: &str| TabId::from(replay.id_of('t', label).expect("tab").as_str());
        let (t1, t2, t3) = (id("t1"), id("t2"), id("t3"));
        let tab = id(dragged);
        let group = GroupId::new(replay.id_of('g', "g0").expect("group").as_str());
        let split = SplitId::new(replay.id_of('s', "s0").expect("split").as_str());
        let now = replay.now() + 1000;
        replay
            .store()
            .dispatch_at(
                Action::ReverseSplit {
                    split: split.clone(),
                },
                now,
            )
            .expect("reverse");
        if collapse {
            let patch = GroupPatch {
                collapsed: Some(true),
                ..GroupPatch::default()
            };
            replay
                .store()
                .dispatch_at(
                    Action::UpdateGroup {
                        group: group.clone(),
                        patch,
                    },
                    now,
                )
                .expect("collapse");
        }
        replay.settle();
        let state = replay.store().snapshot();
        let ctx = context(&state, &window, TabHold::Split);
        let header = crate::sidebar::drag_motion::group_row_key(&group);
        let mut drag = ActiveDrag::for_test(tab.clone(), DragKind::Row, &ctx);
        drag.grip.lift = LiftPhase::Lifted;
        drag.aim.spot = Some(DropSpot::BeforeRow(header));
        if tab != t3 {
            let shown: Vec<TabId> = ctx
                .order
                .iter()
                .filter(|t| **t == t1 || **t == t2)
                .cloned()
                .collect();
            assert_eq!(shown, vec![t2.clone(), t1.clone()]);
            drag.subject = DragSubject::Pane {
                drag: PaneDrag {
                    split: split_row_key(split.as_str()),
                    panes: Rc::new(shown),
                    from: 1,
                    lead: 0.0,
                    content: 200.0,
                },
                slots: std::collections::HashMap::new(),
            };
        }
        let messages = ctx.messages(&tab, &drag);
        apply(&mut replay, &window, messages);
        let after = replay.store().snapshot();
        let order: Vec<TabId> = window_order(&after, &window)
            .into_iter()
            .filter(|t| [&t1, &t2, &t3].contains(&t))
            .collect();
        (
            order,
            after.group_of(tab.as_str()).map(|g| g.id.clone()),
            [t1, t2, t3],
        )
    };
    let (order, joined, [t1, t2, t3]) = drop(true, "t3");
    assert_eq!(order, vec![t3, t1, t2]);
    assert_eq!(joined, None);
    let (order, joined, [t1, t2, t3]) = drop(false, "t1");
    assert_eq!(order, vec![t1, t2, t3]);
    assert_eq!(joined, None);
}

#[test]
fn split_and_folder_drops_beside_flattened_tabs_stay_in_the_visible_parent() {
    let mut replay = scene_replay(
        r#"[
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n1.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n2.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n3.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n4.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n5.test/"},
        {"op":"newTab","w":"w0","bg":true,"opener":null,"url":"https://n6.test/"},
        {"op":"group","ts":["t1","t2","t3"],"pinned":false},
        {"op":"groupInside","g":"g0","ts":["t2","t3"]},
        {"op":"split","ts":["t4","t5"]},
        {"op":"group","ts":["t6"],"pinned":false}
    ]"#,
    );
    let window = window_of(&replay);
    let id = |label: &str| TabId::from(replay.id_of('t', label).unwrap().as_str());
    let [first, target, hidden, left, right, last] = ["t1", "t2", "t3", "t4", "t5", "t6"].map(id);
    let state = replay.store().snapshot();
    let inner = state.group_of(target.as_str()).unwrap();
    let outer = inner.parent_id.clone().unwrap();
    let split = state.split_of(left.as_str()).unwrap();
    let folder = state.group_of(last.as_str()).unwrap();
    let now = replay.now() + 1000;
    for action in [
        Action::ActivateTab {
            tab: target.clone(),
        },
        Action::UpdateGroup {
            group: outer.clone(),
            patch: GroupPatch {
                collapsed: Some(true),
                ..Default::default()
            },
        },
    ] {
        replay.store().dispatch_at(action, now).unwrap();
    }
    replay.settle();
    for (source, spot) in [
        (
            Source::Split(split_row_key(split.id.as_str())),
            DropSpot::AfterRow(target.clone()),
        ),
        (
            Source::Group(folder.id.clone()),
            DropSpot::BeforeRow(target.clone()),
        ),
    ] {
        let state = replay.store().snapshot();
        let ctx = context(&state, &window, TabHold::Split);
        let aim = Target {
            abstract_: Value::Null,
            spot: Some(spot),
            hold: TabHold::Split,
        };
        let (tab, drag) = drag_state(&ctx, &state, &source, &aim);
        assert!(apply(&mut replay, &window, ctx.messages(&tab, &drag)).is_empty());
    }
    let after = replay.store().snapshot();
    assert_eq!(after.groups[&folder.id].parent_id.as_ref(), Some(&outer));
    assert_eq!(after.groups[&inner.id].tab_ids, inner.tab_ids);
    assert_eq!(
        after.groups[&outer].tab_ids,
        [first, last, target, hidden, left, right]
    );
}
