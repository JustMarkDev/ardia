#[path = "../../../ardia-state/tests/common/model.rs"]
mod bounded;

use super::*;
use rayon::prelude::*;

#[derive(Clone)]
pub(super) struct State {
    peers: [Arc<Peer>; 2],
    files: Files,
    settled: bool,
    trace: Vec<Step>,
    required: BTreeSet<String>,
}

impl State {
    fn seeded(domain: Domain, launch: fn(&str) -> String) -> Self {
        let mut state = Self {
            peers: DEVICES.map(|d| Arc::new(Peer::new(domain, d, launch(d)))),
            files: Files::new(),
            settled: false,
            trace: Vec::new(),
            required: BTreeSet::new(),
        };
        state.settle(domain, 0);
        assert!(state.converged(domain));
        state.required = state.peers[0].objects(domain);
        state.settled = false;
        state
    }

    fn key(&self) -> impl Hash + Eq + '_ {
        (
            self.peers.each_ref().map(|p| {
                (
                    Peer::browser_identity(&p.browser),
                    p.sync_identity(),
                    p.edit,
                    p.followed_up,
                    p.delivery,
                )
            }),
            &self.files,
            &self.required,
            self.settled,
        )
    }

    fn sync(&mut self, i: usize, domain: Domain, delivery: Delivery) -> bool {
        let vault = Vault {
            files: Mutex::new(std::mem::take(&mut self.files)),
            delivery,
            fault: Mutex::new(false),
        };
        let peer = Arc::make_mut(&mut self.peers[i]);
        peer.sync(domain, &vault, peer.host(), Default::default());
        self.files = vault.files.into_inner();
        !matches!(delivery, Delivery::Delayed | Delivery::LostAck) || vault.fault.into_inner()
    }

    fn settle(&mut self, domain: Domain, first: usize) {
        let hosts = self.peers.each_ref().map(|p| p.host());
        let memory = hosts
            .each_ref()
            .map(|_| Arc::new(Mutex::new(adapters::AdapterMemory::default())));
        let vault = Vault {
            files: Mutex::new(std::mem::take(&mut self.files)),
            delivery: Delivery::Normal,
            fault: Mutex::new(false),
        };
        let round = |peers: &mut [Arc<Peer>; 2]| {
            for i in [first, 1 - first] {
                Arc::make_mut(&mut peers[i]).sync(
                    domain,
                    &vault,
                    hosts[i].clone(),
                    memory[i].clone(),
                );
            }
        };
        let count = || {
            vault
                .files
                .lock()
                .values()
                .map(BTreeMap::len)
                .sum::<usize>()
        };
        for _ in 0..MAX_ROUNDS {
            let n = count();
            let caught_up = self.converged(domain);
            round(&mut self.peers);
            if caught_up && n == count() && self.converged(domain) {
                break;
            }
        }
        let before = self
            .peers
            .each_ref()
            .map(|p| (p.browser.clone(), p.sync_identity()));
        let files = count();
        round(&mut self.peers);
        assert_eq!(
            files,
            count(),
            "vault grew after quiescence {:?}",
            self.trace
        );
        for ((browser, sync), peer) in before.into_iter().zip(&self.peers) {
            assert!(
                sync == peer.sync_identity(),
                "extra cycle changed sync {:?}",
                self.trace
            );
            if !Arc::ptr_eq(&browser, &peer.browser) {
                assert!(
                    Peer::browser_identity(&browser) == Peer::browser_identity(&peer.browser)
                        && browser.to_session_value() == peer.browser.to_session_value(),
                    "extra cycle changed browser {:?}",
                    self.trace
                );
            }
        }
        self.files = vault.files.into_inner();
        self.settled = true;
    }

    fn converged(&self, domain: Domain) -> bool {
        let [a, b] = &self.peers;
        a.app.records == b.app.records
            && a.data.records == b.data.records
            && a.view(domain) == b.view(domain)
            && self.peers.iter().all(|p| {
                let idle = |s: &ScopeState| {
                    s.outbox.is_empty()
                        && s.journal.is_none()
                        && s.unapplied.is_empty()
                        && s.pending == 0
                };
                idle(&p.app)
                    && idle(&p.data)
                    && (domain != Domain::SettingsTabs
                        || p.data
                            .records
                            .get(&format!("tabs:{}", p.device))
                            .is_some_and(|r| {
                                r.v == tabs::device_tabs_value(&p.browser, &profile(), p.device)
                            }))
            })
    }
}

impl Hash for State {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.key().hash(h)
    }
}
impl PartialEq for State {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}
impl Eq for State {}
impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.trace.fmt(f)
    }
}

impl Domain {
    fn steps(self, s: &State, out: &mut Vec<Step>) {
        use Edit::*;
        let edits: &[Edit] = match self {
            Self::Pinned => &[
                Row,
                Tile,
                Group,
                Nest,
                Join,
                Leave,
                RenameGroup,
                Unpin,
                ClosePin,
            ],
            Self::Bookmarks => &[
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
            ],
            Self::SettingsTabs => &[Dark, Light, Open, Close],
        };
        for (i, p) in s.peers.iter().enumerate() {
            if p.edit.is_none() {
                out.extend(
                    edits
                        .iter()
                        .filter(|e| p.action(**e).is_some())
                        .map(|e| Step::Edit(i, *e)),
                );
            }
            if !p.followed_up {
                let follow = match p.edit {
                    Some(Row) => Some(Join),
                    Some(Group) => Some(RenameNewGroup),
                    Some(Url) => Some(MoveNewUrl),
                    Some(RenameFolder) => Some(MoveUrl),
                    Some(Dark | Light) => Some(Open),
                    _ => None,
                };
                if let Some(e) = follow.filter(|e| p.action(*e).is_some()) {
                    out.push(Step::Edit(i, e));
                }
            }
            if p.delivery.is_some() {
                continue;
            }
            let unread = [(APP, &p.app), (PROFILE, &p.data)]
                .iter()
                .any(|(name, scope)| {
                    s.files
                        .get(*name)
                        .is_some_and(|files| files.keys().any(|id| !scope.files.contains_key(id)))
                });
            if p.edit.is_some() || unread {
                out.push(Step::Sync(i, Delivery::Normal));
            }
            if p.edit.is_some() {
                out.push(Step::Sync(i, Delivery::LostAck));
            }
            if unread {
                out.push(Step::Sync(i, Delivery::Delayed));
                if p.edit.is_none() || self == Self::Bookmarks {
                    out.push(Step::Sync(i, Delivery::Rebase));
                }
            }
        }
        out.extend([Step::Quiesce(0), Step::Quiesce(1)]);
    }

    fn step(self, s: &State, action: Step) -> Option<State> {
        let mut next = s.clone();
        next.trace.push(action);
        match action {
            Step::Edit(i, e) => {
                let before = s.peers[i].objects(self);
                Arc::make_mut(&mut next.peers[i]).apply(e);
                let after = next.peers[i].objects(self);
                for key in before.difference(&after) {
                    next.required.remove(key);
                }
                next.required.extend(after.difference(&before).cloned());
            }
            Step::Sync(i, d) => {
                if !next.sync(i, self, d) {
                    return None;
                }
                Arc::make_mut(&mut next.peers[i]).delivery = Some(d);
            }
            Step::Quiesce(first) => next.settle(self, first),
        }
        Some(next)
    }
}

impl Model for Domain {
    type State = State;
    type Action = (Step, Option<State>);

    fn init_states(&self) -> Vec<State> {
        let mut states = vec![State::seeded(*self, |device| format!("{device}-seed"))];
        if *self == Self::Pinned {
            states.push(State::seeded(*self, |device| format!("seed-{device}")));
        }
        states
    }

    fn actions(&self, s: &State, out: &mut Vec<Self::Action>) {
        if s.settled {
            return;
        }
        let mut steps = vec![];
        self.steps(s, &mut steps);
        steps
            .into_par_iter()
            .map(|step| (step, self.step(s, step)))
            .collect_into_vec(out);
    }

    fn next_state(&self, _: &State, (_, next): Self::Action) -> Option<State> {
        next
    }

    fn properties(&self) -> Vec<Property<Self>> {
        use Edit::*;
        let witness = match self {
            Self::Pinned => Property::<Self>::sometimes("nested group and move", |_, s| {
                s.settled
                    && s.peers[0].edit == Some(Nest)
                    && s.peers[1].edit == Some(Join)
                    && s.peers.iter().all(|p| {
                        p.browser
                            .groups
                            .values()
                            .any(|g| g.pinned && g.parent_id.is_some())
                    })
            }),
            Self::Bookmarks => Property::<Self>::sometimes("opposing folder moves", |_, s| {
                s.settled
                    && s.peers[0].edit == Some(LeftUnderRight)
                    && s.peers[1].edit == Some(RightUnderLeft)
            }),
            Self::SettingsTabs => {
                Property::<Self>::sometimes("conflicting patches and new tabs", |_, s| {
                    s.settled
                        && s.peers[0].edit == Some(Dark)
                        && s.peers[1].edit == Some(Light)
                        && s.peers.iter().all(|p| {
                            p.followed_up
                                && p.app.records.contains_key("set:appearance")
                                && p.data.records.keys().any(|k| k.starts_with("otab:t:"))
                        })
                })
            }
        };
        vec![
            witness,
            Property::<Self>::always("no silent loss", |m, s| {
                !s.settled || s.peers.iter().all(|p| s.required.is_subset(&p.objects(*m)))
            }),
            Property::<Self>::sometimes("follow-up and sync", |_, s| {
                s.settled
                    && s.peers
                        .iter()
                        .any(|p| p.followed_up && p.delivery.is_some())
            }),
            Property::<Self>::always("converges", |m, s| !s.settled || s.converged(*m)),
            Property::<Self>::always("local settings stay private", |_, s| {
                s.peers.iter().all(|p| {
                    let changed = matches!(p.edit, Some(Edit::Dark | Edit::Light));
                    (p.browser.settings.default_profile_id != "default") == changed
                        && p.browser.settings.cli_control != changed
                        && ["defaultProfileId", "cliControl"]
                            .iter()
                            .all(|name| !p.app.records.contains_key(&settings::record_key(name)))
                })
            }),
            Property::<Self>::sometimes("both edited", |_, s| {
                s.peers
                    .iter()
                    .all(|p| p.edit.is_some() && p.delivery.is_none())
            }),
            Property::<Self>::sometimes("delayed read", |_, s| {
                s.peers
                    .iter()
                    .any(|p| p.delivery == Some(Delivery::Delayed))
            }),
            Property::<Self>::sometimes("lost ack recovered", |_, s| {
                s.settled
                    && s.peers
                        .iter()
                        .any(|p| p.delivery == Some(Delivery::LostAck))
            }),
            Property::<Self>::sometimes("rebase", |domain, s| {
                s.peers.iter().any(|p| {
                    let done = |scope: &ScopeState, prefix: &str| {
                        scope
                            .rebase
                            .as_ref()
                            .is_some_and(|done| done.iter().any(|k| k == prefix))
                    };
                    p.delivery == Some(Delivery::Rebase)
                        && match domain {
                            Domain::Pinned => done(&p.data, "pin"),
                            Domain::Bookmarks => p.data.rebase.is_some() && !done(&p.data, "bm:"),
                            Domain::SettingsTabs => done(&p.app, "set:"),
                        }
                })
            }),
        ]
    }
}

fn check(domain: Domain) {
    let start = Instant::now();
    let workers = if domain == Domain::Pinned { 12 } else { 4 };
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(workers));
    let (distinct, limit) = match domain {
        Domain::Pinned => (21_576, 28_118),
        Domain::Bookmarks => (11_633, 16_421),
        Domain::SettingsTabs => (3_538, 5_727),
    };
    let checker = bounded::explore(domain.checker().threads(threads), limit);
    assert_eq!(checker.unique_state_count(), distinct);
    assert_eq!(checker.state_count(), limit);
    eprintln!(
        "{domain:?} states={} unique={} depth={} elapsed={:?}",
        checker.state_count(),
        checker.unique_state_count(),
        checker.max_depth(),
        start.elapsed()
    );
}

#[test]
fn pinned_peers() {
    check(Domain::Pinned);
}

#[test]
fn bookmark_peers() {
    check(Domain::Bookmarks);
}

#[test]
fn settings_and_tabs_peers() {
    check(Domain::SettingsTabs);
}

#[test]
fn tied_rows_in_mirrored_windows() {
    tied_pins([Edit::Row, Edit::Row]);
}

fn tied_pins(edits: [Edit; 2]) {
    let mut state = State::seeded(Domain::Pinned, |device| format!("seed-{device}"));
    for (i, edit) in edits.into_iter().enumerate() {
        state = Domain::Pinned.step(&state, Step::Edit(i, edit)).unwrap();
    }
    state = Domain::Pinned.step(&state, Step::Quiesce(0)).unwrap();
    assert!(state.converged(Domain::Pinned));
}

#[test]
fn tied_tiles_in_mirrored_windows() {
    tied_pins([Edit::Tile, Edit::Tile]);
}

#[test]
fn tied_members_in_mirrored_windows() {
    tied_pins([Edit::Join, Edit::Join]);
}

#[test]
fn tied_nested_group_in_mirrored_windows() {
    tied_pins([Edit::Join, Edit::Nest]);
}
