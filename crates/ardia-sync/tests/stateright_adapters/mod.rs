mod invariants;
mod model;

use super::common;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Instant;

use ardia_state::actions::{Action, GroupPatch, NewTab};
use ardia_state::bookmarks::BookmarkTree;
use ardia_state::ids::IdGen;
use ardia_state::model::TabPin;
use ardia_state::persistence::session::{LoadOptions, session_from_doc};
use ardia_state::settings::SettingsPatch;
use ardia_state::sync::{ProfileLink, SyncDoc};
use ardia_state::sync_engine::Clock;
use ardia_state::sync_engine::scope::{
    Adapter, Listing, ScopeOptions, ScopeState, SyncScopeArgs, Transport, TransportError,
    start_rebase, sync_scope,
};
use ardia_state::{BrowserState, BrowserStore, ProfileId, WindowId};
use ardia_sync::adapters::{
    self, CycleContext, CycleView, FromSession, bookmarks, pinned, settings, tabs,
};
use ardia_sync::host::SyncHost;
use ardia_sync::pin_choices;
use common::{T0, World, check_invariants};
use invariants::{pins, verify};
use parking_lot::Mutex;
use serde_json::{Value, json};
use stateright::{Checker, Model, Property};

const DEVICES: [&str; 2] = ["alice", "bob"];
const NOW: i64 = T0 + 100_000;
const MAX_ROUNDS: usize = 10;
const PROFILE: &str = "p:shared";
const APP: &str = "app";
const ROW: &str = "https://row.test/";
const FIRST: &str = "https://first.test/";
const SECOND: &str = "https://second.test/";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Domain {
    Pinned,
    Bookmarks,
    SettingsTabs,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Edit {
    Row,
    Tile,
    Group,
    Nest,
    Join,
    Leave,
    RenameGroup,
    Unpin,
    ClosePin,
    Folder,
    Url,
    MoveUrl,
    LeftUnderRight,
    RightUnderLeft,
    RenameFolder,
    RenameUrl,
    DeleteFolder,
    DeleteUrl,
    MoveNewUrl,
    RenameNewGroup,
    Dark,
    Light,
    Open,
    Close,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Delivery {
    Normal,
    Delayed,
    LostAck,
    Rebase,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Edit(usize, Edit),
    Sync(usize, Delivery),
    Quiesce(usize),
}

type Files = BTreeMap<String, BTreeMap<String, String>>;

struct Vault {
    files: Mutex<Files>,
    delivery: Delivery,
    fault: Mutex<bool>,
}

impl Transport for Vault {
    fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
        let mut all = self.files.lock();
        let files = all.entry(scope.into()).or_default();
        let id = format!("F{:025}", files.len() + 1);
        files.insert(id.clone(), payload.into());
        if self.delivery == Delivery::LostAck && !std::mem::replace(&mut *self.fault.lock(), true) {
            return Err(TransportError::Failed("lost acknowledgement".into()));
        }
        Ok(id)
    }

    fn read(&self, scope: &str, known: &[String]) -> Result<Listing, TransportError> {
        let mut listing = Listing::default();
        for (id, payload) in self.files.lock().get(scope).into_iter().flatten() {
            if !known.contains(id) {
                if self.delivery == Delivery::Delayed {
                    *self.fault.lock() = true;
                    continue;
                }
                listing.files.push((id.clone(), payload.clone()));
            }
            listing.present.push(id.clone());
        }
        Ok(listing)
    }

    fn remove(&self, _: &str, _: &[String]) -> Result<(), TransportError> {
        panic!("unexpected compaction within the model bound")
    }
}

fn profile() -> ProfileId {
    ProfileId::default_profile()
}

fn tree(s: &BrowserState) -> &BookmarkTree {
    s.bookmarks_of(&profile()).unwrap()
}

#[derive(Clone)]
struct Peer {
    device: &'static str,
    browser: Arc<BrowserState>,
    doc: SyncDoc,
    app: ScopeState,
    data: ScopeState,
    clock: Clock,
    edit: Option<Edit>,
    followed_up: bool,
    delivery: Option<Delivery>,
}

impl Peer {
    fn new(domain: Domain, device: &'static str, launch: String) -> Self {
        let mut world = World::new();
        world.ids = IdGen::with_launch(launch);
        let w = world.open();
        let types: &[&str] = match domain {
            Domain::Pinned => {
                world.open_tab(&w, &format!("https://{device}.test/"));
                world.open();
                if device == DEVICES[0] {
                    let tab = world.open_tab(&w, ROW);
                    world.act(Action::SetPin {
                        tab,
                        pin: Some(TabPin::Row),
                    });
                    let tabs = vec![world.open_tab(&w, FIRST), world.open_tab(&w, SECOND)];
                    world.act(Action::GroupTabs {
                        tabs,
                        name: "shared".into(),
                        pinned: true,
                    });
                }
                &["pinned"]
            }
            Domain::Bookmarks => {
                let engine = world.state.engine_profile(&profile());
                let mut t = BookmarkTree::new(&engine, T0);
                if device == DEVICES[0] {
                    let left = t
                        .add_folder(&world.ids, &t.bar(), None, "left", T0)
                        .unwrap();
                    t.add_folder(&world.ids, &t.bar(), None, "right", T0)
                        .unwrap();
                    let inner = t.add_folder(&world.ids, &left, None, "inner", T0).unwrap();
                    t.add_url(&world.ids, &inner, None, "leaf", FIRST, T0)
                        .unwrap();
                }
                Arc::make_mut(&mut world.state.bookmarks).insert(engine, Arc::new(t));
                &["bookmarks"]
            }
            Domain::SettingsTabs => {
                world.act(Action::CreateProfile {
                    name: "local".into(),
                    color: None,
                    icon: None,
                });
                Arc::make_mut(
                    Arc::make_mut(&mut world.state.profiles)
                        .get_mut(&profile())
                        .unwrap(),
                )
                .sync_tabs = true;
                world.open_tab(&w, &format!("https://{device}.test/"));
                &["settings", "tabs"]
            }
        };
        let mut doc = SyncDoc {
            enabled: true,
            device_id: Some(device.into()),
            types: types.iter().map(|t| (t.to_string(), true)).collect(),
            ..Default::default()
        };
        doc.profiles.insert(
            profile().to_string(),
            ProfileLink {
                sync_id: "shared".into(),
                enabled: true,
                extra: Default::default(),
            },
        );
        verify(&world.state);
        Self {
            device,
            browser: Arc::new(world.state),
            doc,
            app: ScopeState::default(),
            data: ScopeState::default(),
            clock: Clock::with_now(device, None, || NOW),
            edit: None,
            followed_up: false,
            delivery: None,
        }
    }

    fn action(&self, edit: Edit) -> Option<Action> {
        use Edit::*;
        let s = &self.browser;
        let window = s.window_order[0].clone();
        let tab = |url: &str| {
            s.windows[&window]
                .tab_ids
                .iter()
                .find(|id| s.tabs[*id].url == url)
                .cloned()
        };
        let local = || tab(&format!("https://{}.test/", self.device));
        let group = || s.group_of(tab(FIRST)?.as_str()).map(|g| g.id.clone());
        let node = |name: &str| {
            tree(s)
                .nodes()
                .find(|n| n.title() == name)
                .map(|n| n.id().clone())
        };
        let profile = profile();
        let name = self.device.to_string();
        Some(match edit {
            Row | Tile => Action::SetPin {
                tab: local()?,
                pin: Some(if edit == Row {
                    TabPin::Row
                } else {
                    TabPin::TILE
                }),
            },
            Group => Action::GroupTabs {
                tabs: vec![local()?],
                name,
                pinned: true,
            },
            Nest => Action::NewNestedGroup { parent: group()? },
            Join => Action::DropIntoGroup {
                tabs: vec![local()?],
                group: group()?,
            },
            Leave => Action::RemoveFromGroups {
                tabs: vec![tab(SECOND)?],
            },
            RenameGroup | RenameNewGroup => Action::UpdateGroup {
                group: if edit == RenameGroup {
                    group()?
                } else {
                    s.group_of(local()?.as_str())?.id.clone()
                },
                patch: GroupPatch {
                    name: Some(format!("renamed-{name}")),
                    ..Default::default()
                },
            },
            Unpin => Action::SetPin {
                tab: tab(ROW)?,
                pin: None,
            },
            ClosePin => Action::CloseTabs {
                tabs: vec![tab(ROW)?],
                last_closes_window: false,
            },
            Folder => Action::AddBookmarkFolder {
                profile,
                parent: Some(node("inner")?),
                title: name,
                index: None,
            },
            Url => Action::AddBookmark {
                profile,
                parent: Some(node("inner")?),
                title: name,
                url: format!("https://{}.test/", self.device),
            },
            MoveUrl | MoveNewUrl | LeftUnderRight | RightUnderLeft => {
                let (id, parent) = match edit {
                    MoveUrl => ("leaf", "right"),
                    MoveNewUrl => (self.device, "right"),
                    LeftUnderRight => ("left", "right"),
                    _ => ("right", "left"),
                };
                let (id, parent) = (node(id)?, node(parent)?);
                if tree(s).ancestors(parent.as_str()).contains(&id) {
                    return None;
                }
                Action::MoveBookmark {
                    profile,
                    id,
                    parent,
                    index: None,
                }
            }
            RenameFolder | RenameUrl => Action::RenameBookmark {
                profile,
                id: node(if edit == RenameFolder {
                    "inner"
                } else {
                    "leaf"
                })?,
                title: format!("renamed-{name}"),
            },
            DeleteFolder | DeleteUrl => Action::RemoveBookmark {
                profile,
                id: node(if edit == DeleteFolder {
                    "inner"
                } else {
                    "leaf"
                })?,
            },
            Dark | Light => Action::UpdateSettings {
                patch: SettingsPatch::new()
                    .set(
                        "defaultProfileId",
                        s.profile_order.iter().find(|p| **p != profile)?.as_str(),
                    )
                    .set("appearance", if edit == Dark { "dark" } else { "light" })
                    .set(settings::CLEAN_UP_KEY, if edit == Dark { 90 } else { 120 })
                    .set("cliControl", false),
                from_sync: false,
            },
            Open => Action::NewTab {
                window,
                tab: NewTab {
                    url: Some(format!("https://new-{name}.test/")),
                    ..Default::default()
                },
            },
            Close => Action::CloseTabs {
                tabs: vec![local()?],
                last_closes_window: false,
            },
        })
    }

    fn apply(&mut self, edit: Edit) {
        let action = self.action(edit).unwrap();
        let mut next = (*self.browser).clone();
        let ids = if self.edit.is_some() {
            IdGen::with_launch(format!("{}-next", self.device))
        } else {
            IdGen::with_launch(self.device)
        };
        next.apply(action, NOW, &ids).unwrap();
        let marks = pin_choices::choice_marks(&self.browser, &next);
        if let Some(marked) = pin_choices::with_marks(&next, &marks, &mut || self.clock.tick()) {
            next = marked;
        }
        let closes = pinned::open_tabs::closed_open_tabs(&self.browser, &next, false);
        tabs::record_open_tab_closes(&mut self.doc, &closes);
        self.browser = Arc::new(next);
        self.followed_up = self.edit.is_some();
        self.edit.get_or_insert(edit);
        verify(&self.browser);
    }

    fn host(&self) -> SyncHost {
        let launch = format!("{}-sync-{}", self.device, self.data.files.len());
        SyncHost::detached(Arc::new(BrowserStore::in_memory_with_clock(
            (*self.browser).clone(),
            IdGen::with_launch(launch),
            || NOW,
        )))
    }

    fn sync(
        &mut self,
        domain: Domain,
        vault: &Vault,
        host: SyncHost,
        memory: Arc<Mutex<adapters::AdapterMemory>>,
    ) {
        let cx = CycleContext {
            view: CycleView::new(&host, host.state()),
            host,
            device_id: self.device.into(),
            device_name: self.device.into(),
            doc: Arc::new(Mutex::new(self.doc.clone())),
            app_records: Arc::new(self.app.records.clone()),
            memory,
            details: Default::default(),
            removed_profile_keys: Default::default(),
            removed_device_keys: Default::default(),
            keys: None,
        };
        let mut run = |scope: &str, state: &mut ScopeState, mut adapters: Vec<Box<dyn Adapter>>| {
            if vault.delivery == Delivery::Rebase {
                start_rebase(state, Some("recovery".into()));
            }
            let before = cx.host.state();
            let result = sync_scope(SyncScopeArgs {
                scope,
                state,
                adapters: &mut adapters,
                device: self.device,
                clock: &mut self.clock,
                now: &|| NOW,
                transport: vault,
                options: ScopeOptions {
                    launch: self.device.into(),
                    monotonic: || 1.0,
                    ..Default::default()
                },
            });
            match result {
                Err(TransportError::Failed(e)) if e == "lost acknowledgement" => {
                    assert_eq!(vault.delivery, Delivery::LostAck)
                }
                r => {
                    let result = r.unwrap();
                    assert!(!result.compacted);
                }
            }
            let after = cx.host.state();
            if !Arc::ptr_eq(&before, &after) {
                verify(&after);
            }
        };
        if domain == Domain::SettingsTabs {
            run(
                APP,
                &mut self.app,
                vec![Box::new(FromSession(settings::adapter(&cx)))],
            );
            cx.view.refresh();
        }
        pinned::prepare_scope(&cx, &profile(), &mut self.data);
        run(
            PROFILE,
            &mut self.data,
            adapters::profile_adapters(&cx, &profile(), false, false),
        );
        self.doc = cx.doc.lock().clone();
        self.browser = cx.host.state();
    }

    fn view(&self, domain: Domain) -> Value {
        let s = &self.browser;
        match domain {
            Domain::Pinned => json!(pins(s, &s.window_order[0])),
            Domain::Bookmarks => json!(bookmarks::extract_values(tree(s), &|_| None)),
            Domain::SettingsTabs => {
                let open: BTreeMap<_, _> = pinned::open_tabs::local_open_tabs(s, &profile())
                    .synced
                    .into_iter()
                    .map(|(k, t)| (k, t.url.clone()))
                    .collect();
                let shared: BTreeMap<_, _> = settings::synced_settings()
                    .map(|k| (k, s.settings.get(k)))
                    .collect();
                json!([shared, open])
            }
        }
    }

    fn objects(&self, domain: Domain) -> BTreeSet<String> {
        let s = &self.browser;
        match domain {
            Domain::Pinned => pins(s, &s.window_order[0]).into_keys().collect(),
            Domain::Bookmarks => tree(s).nodes().map(|n| n.id().to_string()).collect(),
            Domain::SettingsTabs => pinned::open_tabs::local_open_tabs(s, &profile())
                .synced
                .into_iter()
                .map(|(key, _)| key)
                .collect(),
        }
    }

    fn browser_identity(s: &BrowserState) -> Vec<u8> {
        let windows: Vec<_> = s
            .window_order
            .iter()
            .map(|w| {
                let tabs: Vec<_> = s.windows[w]
                    .tab_ids
                    .iter()
                    .map(|id| {
                        let t = &s.tabs[id];
                        (
                            &t.id,
                            t.pin_key(),
                            t.page.is_asleep(),
                            t.last_active_at,
                            &t.url,
                            &t.title,
                            &t.pin,
                            &t.pinned_url,
                            s.group_of(id.as_str()).map(|g| g.pin_key()),
                            s.windows[w].active_tab_ids.values().any(|a| a == id),
                        )
                    })
                    .collect();
                (tabs, pins(s, w))
            })
            .collect();
        serde_json::to_vec(&(
            windows,
            s.settings.to_value(),
            &s.settings_meta,
            &s.persisted.pin_choices,
            &s.persisted.pin_sync,
            s.bookmarks_of(&profile()).map(|t| t.to_value()),
        ))
        .unwrap()
    }

    fn sync_identity(&self) -> Vec<u8> {
        serde_json::to_vec(&(&self.doc, self.clock.last(), &self.app, &self.data)).unwrap()
    }
}
