use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use ardia_ui::host_data::HostTopics;
use ardia_ui::settings::data::SettingsQuery;
use parking_lot::Mutex;

use crate::control_approvals::StoredApproval;
#[cfg(not(windows))]
use crate::control_peer::Verdict;
use crate::control_peer::{ControlPeer, HALF_HOUR_SECONDS, PeerToken, Policy, plain};
use crate::coordinator::{AppCoordinator, ShellEffect};

pub const ASK_SECONDS: f64 = 60.0;
#[cfg(target_os = "linux")]
const LAUNCH_ONLY_ADMISSIONS: &str = "control_launch_only_admissions";
#[cfg(target_os = "linux")]
const LINUX_PEER_REFUSALS: &str = "control_linux_peer_refusals";
pub const MAX_WAITING: usize = 8;
pub const QUIET_AFTER_REFUSAL: f64 = 30.0;
pub const TICK: Duration = Duration::from_secs(1);
pub const APPROVALS_RECHECK: Duration = Duration::from_secs(15);
pub const TITLE: &str = "A program wants to control Ardia";
pub const WHAT_IT_CAN_DO: &str = "It could open, read and change your tabs and pages, with your logins, as the ardia command can.";
pub const ONLY_ONCE: &str =
    "Ardia can't recognize this program next time, so it can only be allowed once.";
pub const REMEMBER_CHOICES: &[(&str, Outcome)] = &[
    ("Allow Once", Outcome::Once),
    ("Allow for 30 Minutes", Outcome::HalfHour),
    ("Always Allow", Outcome::Always),
    ("Don't Allow", Outcome::Deny),
];
pub const ONCE_CHOICES: &[(&str, Outcome)] = &[
    ("Allow Once", Outcome::Once),
    ("Don't Allow", Outcome::Deny),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Once,
    HalfHour,
    Always,
    Deny,
    Unshown,
    Timeout,
    Left,
    Stopped,
    Full,
    Quiet,
    Unsaved,
    Off,
}

pub fn doorbell_outcome_field(outcome: Outcome) -> Option<&'static str> {
    Some(match outcome {
        Outcome::Once => "cli_socket_doorbell_once",
        Outcome::HalfHour => "cli_socket_doorbell_half_hour",
        Outcome::Always => "cli_socket_doorbell_always",
        Outcome::Deny => "cli_socket_doorbell_deny",
        Outcome::Unshown => "cli_socket_doorbell_unshown",
        Outcome::Timeout => "cli_socket_doorbell_timeout",
        Outcome::Left => "cli_socket_doorbell_left",
        Outcome::Stopped => "cli_socket_doorbell_stopped",
        Outcome::Unsaved => "cli_socket_doorbell_unsaved",
        Outcome::Full | Outcome::Quiet | Outcome::Off => return None,
    })
}

pub fn refusal(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Deny | Outcome::Quiet => {
            "You chose Don't Allow when Ardia asked whether this program may control it."
        }
        Outcome::Timeout => {
            "Ardia asked whether this program may control it, and nobody answered in time."
        }
        Outcome::Unshown => {
            "Ardia has to ask before this program may control it, and nobody can see the question (no Ardia window is on screen, or Ardia runs in the background)."
        }
        Outcome::Full => {
            "Too many programs are connected to Ardia or waiting to be let in. Try again in a minute."
        }
        Outcome::Stopped => "Control was turned off before anyone answered.",
        _ => "Ardia didn't let this program control it.",
    }
}

pub fn refusal_line(outcome: Outcome) -> serde_json::Value {
    if outcome == Outcome::Off {
        return serde_json::json!({ "id": null, "error": { "code": "failed", "message": crate::control_protocol::CONTROL_OFF } });
    }
    let code = if cfg!(windows) && outcome == Outcome::Full {
        "busy"
    } else {
        "refused"
    };
    serde_json::json!({ "id": null, "error": { "code": code, "message": refusal(outcome) } })
}

const CONTROLS: &[(char, char)] = &[
    ('\u{0000}', '\u{001f}'),
    ('\u{007f}', '\u{009f}'),
    ('\u{061c}', '\u{061c}'),
    ('\u{200b}', '\u{200f}'),
    ('\u{2028}', '\u{202e}'),
    ('\u{2060}', '\u{206f}'),
    ('\u{feff}', '\u{feff}'),
];

pub fn prompt_text(text: &str, limit: usize) -> String {
    let kept: Vec<char> = text
        .chars()
        .filter(|c| !CONTROLS.iter().any(|(lo, hi)| (lo..=hi).contains(&c)))
        .take(limit.saturating_add(1))
        .collect();
    if kept.len() > limit {
        let mut cut: String = kept[..limit.saturating_sub(1)].iter().collect();
        cut.push('…');
        cut
    } else {
        kept.into_iter().collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub ask: u64,
    pub name: String,
    pub signed_by: String,
    pub path: String,
    pub identifier: String,
    pub remember: bool,
    pub deadline: f64,
    pub(crate) asked_under: crate::counted::Carried,
}

impl Question {
    fn of(ask: &Ask) -> Self {
        Self {
            ask: ask.id,
            name: ask.peer.name(),
            signed_by: ask.peer.signed_by(),
            path: ask
                .peer
                .path
                .as_deref()
                .map(|p| plain(p, 300))
                .unwrap_or_default(),
            identifier: ask
                .peer
                .identifier
                .as_deref()
                .map(|i| plain(i, 120))
                .unwrap_or_default(),
            remember: ask.key.is_some(),
            deadline: ask.deadline,
            asked_under: ask.asked_under.clone(),
        }
    }

    pub fn choices(&self) -> &'static [(&'static str, Outcome)] {
        if self.remember {
            REMEMBER_CHOICES
        } else {
            ONCE_CHOICES
        }
    }

    pub fn titles(&self) -> Vec<&'static str> {
        self.choices().iter().map(|(title, _)| *title).collect()
    }

    pub fn cancel_choice(&self) -> usize {
        self.choices().len() - 1
    }

    pub fn message(&self) -> String {
        let who = format!(
            "“{}”: {}",
            prompt_text(&self.name, 64),
            prompt_text(&self.signed_by, 120)
        );
        let path = prompt_text(&self.path, 300);
        let who = if path.is_empty() {
            who
        } else {
            format!("{who}\n{path}")
        };
        let mut lines = vec![who, WHAT_IT_CAN_DO.to_owned()];
        if !self.remember {
            lines.push(ONLY_ONCE.to_owned());
        }
        lines.join("\n\n")
    }

    pub fn answer_for(&self, result: PromptResult) -> Option<Outcome> {
        match result {
            PromptResult::Unshown => Some(Outcome::Unshown),
            PromptResult::Chose(choice) => choice
                .and_then(|i| self.choices().get(i))
                .map(|(_, outcome)| *outcome),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptResult {
    Chose(Option<usize>),
    Unshown,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grant {
    pub key: Option<String>,
    pub until: Option<f64>,
    pub instance: bool,
    pub launch_only: bool,
}

#[derive(Clone, Debug)]
struct Ask {
    id: u64,
    key: Option<String>,
    process: String,
    peer: ControlPeer,
    token: PeerToken,
    deadline: f64,
    connections: BTreeSet<u64>,
    asked_under: crate::counted::Carried,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ended {
    pub ask: u64,
    pub outcome: Outcome,
    pub admit: bool,
    pub grant: Grant,
    pub connections: Vec<u64>,
    pub(crate) counted_under: crate::counted::Carried,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ring {
    Refused(Outcome),
    Joined(u64),
    Asked(Question),
}

#[derive(Debug, Default)]
pub struct Doorbell {
    asks: BTreeMap<u64, Ask>,
    waiting: HashMap<u64, u64>,
    quiet: HashMap<String, f64>,
    next: u64,
}

impl Doorbell {
    pub fn ring(
        &mut self,
        connection: u64,
        peer: &ControlPeer,
        key: Option<String>,
        token: PeerToken,
        now: f64,
    ) -> Ring {
        self.quiet.retain(|_, until| *until > now);
        if key.as_ref().is_some_and(|key| self.quiet.contains_key(key)) {
            return Ring::Refused(Outcome::Quiet);
        }
        if self.waiting.len() >= MAX_WAITING {
            return Ring::Refused(Outcome::Full);
        }
        let process = token.process();
        if let Some(shared) = self
            .asks
            .values_mut()
            .find(|a| a.process == process && a.key == key && &a.peer == peer)
        {
            shared.connections.insert(connection);
            self.waiting.insert(connection, shared.id);
            return Ring::Joined(shared.id);
        }
        self.next += 1;
        let ask = Ask {
            id: self.next,
            key,
            process,
            peer: peer.clone(),
            token,
            deadline: now + ASK_SECONDS,
            connections: BTreeSet::from([connection]),
            asked_under: crate::counted::carried(),
        };
        let question = Question::of(&ask);
        self.waiting.insert(connection, ask.id);
        self.asks.insert(ask.id, ask);
        Ring::Asked(question)
    }

    pub fn leave(&mut self, connection: u64) {
        if let Some(id) = self.waiting.remove(&connection)
            && let Some(ask) = self.asks.get_mut(&id)
        {
            ask.connections.remove(&connection);
        }
    }

    pub fn waiting_count(&self) -> usize {
        self.waiting.len()
    }

    pub fn open_asks(&self) -> Vec<u64> {
        self.asks.keys().copied().collect()
    }

    pub fn answer(
        &mut self,
        id: u64,
        outcome: Outcome,
        now: f64,
        alive: impl Fn(&PeerToken) -> bool,
        save: impl FnOnce(StoredApproval) -> bool,
    ) -> (bool, Vec<Ended>) {
        let mut out = Vec::new();
        let answerable = matches!(
            outcome,
            Outcome::Once | Outcome::HalfHour | Outcome::Always | Outcome::Deny | Outcome::Unshown
        );
        let Some(ask) = self.asks.get(&id).cloned().filter(|_| answerable) else {
            return (false, out);
        };
        if ask.connections.is_empty() || !alive(&ask.token) {
            out.extend(self.end(id, Outcome::Left, false, Grant::default()));
            return (false, out);
        }
        if ask.deadline <= now {
            out.extend(self.end(id, Outcome::Timeout, false, Grant::default()));
            self.quiet_all(ask.key.as_deref(), Outcome::Timeout, now, &mut out);
            return (false, out);
        }
        match outcome {
            Outcome::Deny => {
                out.extend(self.end(id, Outcome::Deny, false, Grant::default()));
                self.quiet_all(ask.key.as_deref(), Outcome::Deny, now, &mut out);
                return (true, out);
            }
            Outcome::Unshown => {
                out.extend(self.end(id, Outcome::Unshown, false, Grant::default()));
                return (true, out);
            }
            Outcome::Once => {
                out.extend(self.end(id, Outcome::Once, true, Grant::default()));
                return (true, out);
            }
            _ => {}
        }
        let until = (outcome == Outcome::HalfHour).then_some(now + HALF_HOUR_SECONDS);
        let saved = ask
            .key
            .as_deref()
            .filter(|key| save(ask.peer.approval(key, now, until)));
        let Some(key) = saved else {
            out.extend(self.end(id, Outcome::Unsaved, true, Grant::default()));
            return (true, out);
        };
        let grant = Grant {
            key: Some(key.to_owned()),
            until,
            ..Grant::default()
        };
        out.extend(self.end(id, outcome, true, grant.clone()));
        let others: Vec<u64> = self
            .asks
            .values()
            .filter(|a| a.key.as_deref() == Some(key))
            .map(|a| a.id)
            .collect();
        for other in others {
            let live = self
                .asks
                .get(&other)
                .is_some_and(|a| a.deadline > now && !a.connections.is_empty() && alive(&a.token));
            if live {
                out.extend(self.end(other, outcome, true, grant.clone()));
            } else if self.asks.get(&other).is_some_and(|a| a.deadline <= now) {
                out.extend(self.end(other, Outcome::Timeout, false, Grant::default()));
            } else {
                out.extend(self.end(other, Outcome::Left, false, Grant::default()));
            }
        }
        (true, out)
    }

    pub fn approval_for(
        &self,
        id: u64,
        outcome: Outcome,
        now: f64,
        alive: impl Fn(&PeerToken) -> bool,
    ) -> Option<StoredApproval> {
        if !matches!(outcome, Outcome::HalfHour | Outcome::Always) {
            return None;
        }
        let ask = self
            .asks
            .get(&id)
            .filter(|a| a.deadline > now && !a.connections.is_empty() && alive(&a.token))?;
        let key = ask.key.as_deref()?;
        let until = (outcome == Outcome::HalfHour).then_some(now + HALF_HOUR_SECONDS);
        Some(ask.peer.approval(key, now, until))
    }

    pub fn check(&mut self, now: f64, alive: impl Fn(&PeerToken) -> bool) -> Vec<Ended> {
        let mut out = Vec::new();
        let asks: Vec<Ask> = self.asks.values().cloned().collect();
        for ask in asks {
            if !self.asks.contains_key(&ask.id) {
                continue;
            }
            if ask.connections.is_empty() || !alive(&ask.token) {
                out.extend(self.end(ask.id, Outcome::Left, false, Grant::default()));
            } else if ask.deadline <= now {
                out.extend(self.end(ask.id, Outcome::Timeout, false, Grant::default()));
                self.quiet_all(ask.key.as_deref(), Outcome::Timeout, now, &mut out);
            }
        }
        out
    }

    pub fn stop(&mut self) -> Vec<Ended> {
        #[expect(
            clippy::needless_collect,
            reason = "the ids are copied so self.end can mutate the asks"
        )]
        let ids: Vec<u64> = self.asks.keys().copied().collect();
        let out = ids
            .into_iter()
            .filter_map(|id| self.end(id, Outcome::Stopped, false, Grant::default()))
            .collect();
        self.waiting.clear();
        self.quiet.clear();
        out
    }

    fn quiet_all(&mut self, key: Option<&str>, outcome: Outcome, now: f64, out: &mut Vec<Ended>) {
        let Some(key) = key else {
            return;
        };
        self.quiet.insert(key.to_owned(), now + QUIET_AFTER_REFUSAL);
        let same: Vec<u64> = self
            .asks
            .values()
            .filter(|a| a.key.as_deref() == Some(key))
            .map(|a| a.id)
            .collect();
        for id in same {
            out.extend(self.end(id, outcome, false, Grant::default()));
        }
    }

    fn end(&mut self, id: u64, outcome: Outcome, admit: bool, grant: Grant) -> Option<Ended> {
        let ask = self.asks.remove(&id)?;
        let counted_under = if ends_by_itself(outcome) {
            ask.asked_under.clone()
        } else {
            crate::counted::carried()
        };
        let connections: Vec<u64> = ask
            .connections
            .into_iter()
            .filter(|c| self.waiting.remove(c).is_some())
            .collect();
        Some(Ended {
            ask: id,
            outcome,
            admit,
            grant,
            connections,
            counted_under,
        })
    }
}

fn ends_by_itself(outcome: Outcome) -> bool {
    matches!(outcome, Outcome::Timeout | Outcome::Left | Outcome::Unshown)
}

#[derive(Debug, Default)]
pub struct PromptQueue {
    queued: VecDeque<Question>,
    showing: Option<Question>,
    ended: HashSet<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PromptStep {
    Show(Question),
    Dismiss(u64),
    Answer(u64, Outcome),
}

impl PromptQueue {
    pub fn asked(&mut self, question: Question, now: f64) -> Vec<PromptStep> {
        self.queued.push_back(question);
        self.pump(now)
    }

    pub fn ended(&mut self, ask: u64) -> Vec<PromptStep> {
        if let Some(at) = self.queued.iter().position(|q| q.ask == ask) {
            self.queued.remove(at);
            return Vec::new();
        }
        if self.showing.as_ref().is_some_and(|q| q.ask == ask) && self.ended.insert(ask) {
            return vec![PromptStep::Dismiss(ask)];
        }
        Vec::new()
    }

    pub fn answered(&mut self, ask: u64, result: PromptResult, now: f64) -> Vec<PromptStep> {
        let Some(question) = self.showing.take_if(|q| q.ask == ask) else {
            return Vec::new();
        };
        let mut steps = Vec::new();
        if !self.ended.remove(&ask)
            && let Some(outcome) = question.answer_for(result)
        {
            steps.push(PromptStep::Answer(ask, outcome));
        }
        steps.extend(self.pump(now));
        steps
    }

    pub fn showing(&self) -> Option<u64> {
        self.showing.as_ref().map(|q| q.ask)
    }

    fn pump(&mut self, now: f64) -> Vec<PromptStep> {
        if self.showing.is_some() {
            return Vec::new();
        }
        while let Some(next) = self.queued.pop_front() {
            if next.deadline <= now {
                continue;
            }
            self.showing = Some(next.clone());
            return vec![PromptStep::Show(next)];
        }
        Vec::new()
    }
}

pub enum Admission {
    Open(Grant),
    Refused(Outcome),
}

pub trait PeerSource: Send + Sync {
    #[cfg(unix)]
    fn identify(&self, fd: std::os::fd::RawFd) -> Option<(ControlPeer, PeerToken)>;
    fn alive(&self, token: &PeerToken) -> bool;
}

struct SystemPeers;

impl PeerSource for SystemPeers {
    #[cfg(unix)]
    fn identify(&self, fd: std::os::fd::RawFd) -> Option<(ControlPeer, PeerToken)> {
        let token = crate::control_peer::peer_token(fd)?;
        Some((crate::control_peer::resolve(&token), token))
    }

    fn alive(&self, token: &PeerToken) -> bool {
        crate::control_peer::alive(token)
    }
}

#[cfg(unix)]
type Stream = std::os::unix::net::UnixStream;

#[derive(Default)]
struct GateState {
    doorbell: Doorbell,
    senders: HashMap<u64, std::sync::mpsc::SyncSender<Admission>>,
    #[cfg(unix)]
    waiting_streams: HashMap<u64, Stream>,
    #[cfg(unix)]
    live: HashMap<u64, LiveConnection>,
    #[cfg(windows)]
    live_same_user: HashMap<u64, WindowsPeer>,
    prompts: PromptQueue,
}

#[cfg(windows)]
struct WindowsPeer {
    ardia: bool,
    pipe: crate::ipc::socket::Pipe,
    issued_token: bool,
}

#[cfg(unix)]
struct LiveConnection {
    key: Option<String>,
    until: Option<f64>,
    instance: bool,
    launch_only: bool,
    issued_token: bool,
    retired: bool,
    stream: Stream,
}

#[cfg(unix)]
impl LiveConnection {
    fn retire(&mut self) {
        self.retired = true;
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

pub struct ControlGate {
    policy: Mutex<Option<Arc<Policy>>>,
    peers: Mutex<Arc<dyn PeerSource>>,
    state: Mutex<GateState>,
    recheck_armed: AtomicBool,
    served_programs: AtomicBool,
    approvals_seen_ms: AtomicU64,
    approvals_changing: Mutex<()>,
}

impl Default for ControlGate {
    fn default() -> Self {
        Self {
            policy: Mutex::new(None),
            peers: Mutex::new(Arc::new(SystemPeers)),
            state: Mutex::new(GateState::default()),
            recheck_armed: AtomicBool::new(false),
            served_programs: AtomicBool::new(false),
            approvals_seen_ms: AtomicU64::new(0),
            approvals_changing: Mutex::new(()),
        }
    }
}

impl std::fmt::Debug for ControlGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControlGate").finish_non_exhaustive()
    }
}

fn now_seconds() -> f64 {
    ardia_state::store::now_ms() as f64 / 1000.0
}

#[cfg(unix)]
pub fn peer_left(stream: &Stream) -> bool {
    use std::os::fd::AsRawFd;
    let fd = stream.as_raw_fd();
    let mut probe = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    if unsafe { libc::poll(&mut probe, 1, 0) } > 0
        && probe.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
    {
        return true;
    }
    let mut byte = 0u8;
    let got = unsafe {
        libc::recv(
            fd,
            (&mut byte as *mut u8).cast(),
            1,
            libc::MSG_PEEK | libc::MSG_DONTWAIT,
        )
    };
    if got == 0 {
        return true;
    }
    if got > 0 {
        return false;
    }
    let error = std::io::Error::last_os_error().raw_os_error();
    !matches!(error, Some(libc::EAGAIN | libc::EINTR))
}

#[cfg(unix)]
pub fn peer_hung_up(stream: &Stream) -> bool {
    use std::os::fd::AsRawFd;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let flags = libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let flags = libc::MSG_DONTWAIT;
    let nothing = 0u8;
    let sent = unsafe { libc::send(stream.as_raw_fd(), (&nothing as *const u8).cast(), 0, flags) };
    sent < 0
        && matches!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::EPIPE | libc::ECONNRESET | libc::ENOTCONN)
        )
}

impl AppCoordinator {
    pub fn control_gate(&self) -> Arc<ControlGate> {
        self.bridge.lock().control_gate.clone()
    }

    pub fn control_policy(&self) -> Arc<Policy> {
        let gate = self.control_gate();
        let mut policy = gate.policy.lock();
        policy
            .get_or_insert_with(|| {
                let test = std::env::var(crate::control_peer::TEST_ENV).ok();
                Arc::new(Policy::for_launch(self.config.scratch, test.as_deref()))
            })
            .clone()
    }

    pub fn set_control_policy(&self, policy: Policy) {
        *self.control_gate().policy.lock() = Some(Arc::new(policy));
    }

    pub fn set_control_peers(&self, peers: Arc<dyn PeerSource>) {
        *self.control_gate().peers.lock() = peers;
    }

    pub(crate) fn control_doorbell_on(&self) -> bool {
        !self.control_policy().same_user_is_enough
    }

    fn deliver(&self, gate: &ControlGate, ended: Vec<Ended>) {
        if ended.is_empty() {
            return;
        }
        let mut state = gate.state.lock();
        let on = self.program_control_on();
        for end in &ended {
            let _counting = end.counted_under.enter();
            if let Some(field) = doorbell_outcome_field(end.outcome) {
                ardia_telemetry::counts::count(field);
            }
            if end.outcome != Outcome::Once && end.outcome != Outcome::Unsaved {
                log::info!("control: ask {} ended {:?}", end.ask, end.outcome);
            }
            let admit = end.admit && on;
            if end.admit && !on {
                ardia_telemetry::counts::count("cli_socket_admissions_after_off");
            }
            for connection in &end.connections {
                #[cfg(unix)]
                let waiting = state.waiting_streams.remove(connection);
                #[cfg(unix)]
                if admit && let Some(stream) = waiting {
                    gate.served_programs.store(true, Ordering::Release);
                    state.live.insert(
                        *connection,
                        LiveConnection {
                            key: end.grant.key.clone(),
                            until: end.grant.until,
                            instance: false,
                            launch_only: false,
                            issued_token: false,
                            retired: false,
                            stream,
                        },
                    );
                }
                if let Some(sender) = state.senders.remove(connection) {
                    let admission = if admit {
                        Admission::Open(end.grant.clone())
                    } else if end.admit {
                        Admission::Refused(Outcome::Off)
                    } else {
                        Admission::Refused(end.outcome)
                    };
                    let _ = sender.try_send(admission);
                }
            }
        }
        drop(state);
        let asks: Vec<u64> = ended.iter().map(|e| e.ask).collect();
        self.post(move |me| {
            for ask in asks {
                let steps = me.control_gate().state.lock().prompts.ended(ask);
                me.run_prompt_steps(steps);
            }
        });
    }

    fn prune_left(&self, gate: &ControlGate) {
        #[cfg(unix)]
        {
            let mut state = gate.state.lock();
            let left: Vec<u64> = state
                .waiting_streams
                .iter()
                .filter(|(_, stream)| peer_left(stream))
                .map(|(id, _)| *id)
                .collect();
            for connection in left {
                state.waiting_streams.remove(&connection);
                state.senders.remove(&connection);
                state.doorbell.leave(connection);
            }
        }
        #[cfg(not(unix))]
        let _ = gate;
    }

    #[cfg(unix)]
    pub fn admit_control_peer(
        &self,
        connection: u64,
        stream: &Stream,
        stop: &AtomicBool,
    ) -> Result<Grant, Option<Outcome>> {
        use std::os::fd::AsRawFd;
        let policy = self.control_policy();
        let gate = self.control_gate();
        let instance = Grant {
            instance: true,
            ..Grant::default()
        };
        if policy.same_user_is_enough {
            return self.register_live(&gate, connection, instance, stream);
        }
        let peers = gate.peers.lock().clone();
        let Some((peer, token)) = peers.identify(stream.as_raw_fd()) else {
            #[cfg(target_os = "linux")]
            ardia_telemetry::counts::count(LINUX_PEER_REFUSALS);
            return Err(None);
        };
        #[cfg(target_os = "linux")]
        if token.belongs_to_current_user()
            && peer.path.as_deref().is_some_and(|path| {
                policy.own_code.as_ref().and_then(|own| own.path.as_deref()) == Some(path)
                    || policy.own_executable.as_deref().is_some_and(|own| {
                        crate::control_peer::launched_from_own_install(own, path)
                    })
            })
        {
            ardia_telemetry::counts::count(LAUNCH_ONLY_ADMISSIONS);
            return self.register_live(
                &gate,
                connection,
                Grant {
                    launch_only: true,
                    ..instance
                },
                stream,
            );
        }
        let changing = gate.approvals_changing.lock();
        let now = now_seconds();
        let approvals = self
            .config
            .data_dir
            .as_deref()
            .map(|dir| crate::control_approvals::load(dir, now).entries)
            .unwrap_or_default();
        let key = match policy.verdict(&peer, &approvals, now) {
            Verdict::Ardia | Verdict::SameUser => {
                return self.register_live(&gate, connection, instance, stream);
            }
            _ if !self.program_control_on() => {
                #[cfg(target_os = "linux")]
                ardia_telemetry::counts::count(LINUX_PEER_REFUSALS);
                return Err(Some(Outcome::Off));
            }
            Verdict::Approved(key) => {
                let until = approvals
                    .iter()
                    .find(|a| a.key == key)
                    .and_then(|a| a.until);
                let grant = Grant {
                    key: Some(key),
                    until,
                    ..Grant::default()
                };
                return self.register_live(&gate, connection, grant, stream);
            }
            Verdict::Ask(key) => key,
        };
        drop(changing);
        log::info!(
            "control: asking whether {} ({}) may control Ardia",
            peer.name(),
            peer.signed_by()
        );
        let (sender, admitted) = std::sync::mpsc::sync_channel(1);
        let ring = {
            let mut state = gate.state.lock();
            if !self.program_control_on() {
                ardia_telemetry::counts::count("cli_socket_admissions_after_off");
                return Err(Some(Outcome::Off));
            }
            let ring = state.doorbell.ring(connection, &peer, key, token, now);
            if !matches!(ring, Ring::Refused(_)) {
                state.senders.insert(connection, sender);
                if let Ok(copy) = stream.try_clone() {
                    state.waiting_streams.insert(connection, copy);
                }
            }
            ring
        };
        match ring {
            Ring::Refused(outcome) => return Err(Some(outcome)),
            Ring::Joined(_) => {}
            Ring::Asked(question) => self.post(move |me| {
                let steps = me
                    .control_gate()
                    .state
                    .lock()
                    .prompts
                    .asked(question, now_seconds());
                me.run_prompt_steps(steps);
            }),
        }
        loop {
            match admitted.recv_timeout(TICK) {
                Ok(Admission::Open(grant)) => return Ok(grant),
                Ok(Admission::Refused(outcome)) => return Err(Some(outcome)),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(Some(Outcome::Left));
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
            if stop.load(Ordering::Acquire) {
                let mut state = gate.state.lock();
                state.senders.remove(&connection);
                state.waiting_streams.remove(&connection);
                state.doorbell.leave(connection);
                drop(state);
                self.control_check(&gate, &*peers);
                return Err(Some(Outcome::Stopped));
            }
            self.control_check(&gate, &*peers);
        }
    }

    #[cfg(not(windows))]
    fn control_check(&self, gate: &ControlGate, peers: &dyn PeerSource) {
        self.prune_left(gate);
        let ended = gate
            .state
            .lock()
            .doorbell
            .check(now_seconds(), |t| peers.alive(t));
        self.deliver(gate, ended);
    }

    pub fn answer_control_peer(&self, ask: u64, result: PromptResult) {
        let steps = self
            .control_gate()
            .state
            .lock()
            .prompts
            .answered(ask, result, now_seconds());
        self.run_prompt_steps(steps);
    }

    fn run_prompt_steps(&self, steps: Vec<PromptStep>) {
        for step in steps {
            match step {
                PromptStep::Show(question) => {
                    let _counting = question.asked_under.enter();
                    ardia_telemetry::counts::count("cli_socket_doorbells_shown");
                    let window = crate::ipc::control_window(&self.store().snapshot());
                    self.effect(ShellEffect::AskControlPeer { question, window });
                }
                PromptStep::Dismiss(ask) => self.effect(ShellEffect::DismissControlPeer { ask }),
                PromptStep::Answer(ask, outcome) => self.settle_control_ask_off_main(ask, outcome),
            }
        }
    }

    fn settle_control_ask_off_main(&self, ask: u64, outcome: Outcome) {
        let me = self.weak();
        let consent = ardia_telemetry::counts::consent_in_scope();
        let answered_under = consent.clone();
        let spawned = std::thread::Builder::new()
            .name("ardia-control-answer".into())
            .spawn(move || {
                if let Some(coordinator) = me.upgrade() {
                    ardia_telemetry::counts::counting_under(answered_under, || {
                        coordinator.settle_control_ask(ask, outcome)
                    });
                }
            });
        if spawned.is_err() {
            ardia_telemetry::counts::counting_under(consent, || {
                self.settle_control_ask(ask, outcome)
            });
        }
    }

    fn settle_control_ask(&self, ask: u64, outcome: Outcome) {
        let dir = self.config.data_dir.clone();
        let undo_dir = dir.clone();
        self.settle_with(
            ask,
            outcome,
            |approval| {
                dir.as_deref()
                    .and_then(|dir| crate::control_approvals::add(dir, approval, now_seconds()))
            },
            |approval| {
                if let Some(dir) = undo_dir.as_deref() {
                    let _ = crate::control_approvals::revoke(dir, &approval.key, now_seconds());
                }
            },
        );
    }

    fn settle_with(
        &self,
        ask: u64,
        outcome: Outcome,
        save: impl FnOnce(StoredApproval) -> Option<Vec<String>>,
        undo: impl FnOnce(&StoredApproval),
    ) {
        let gate = self.control_gate();
        let _changing = gate.approvals_changing.lock();
        let peers = gate.peers.lock().clone();
        self.prune_left(&gate);
        let now = now_seconds();
        let pending = gate
            .state
            .lock()
            .doorbell
            .approval_for(ask, outcome, now, |t| peers.alive(t));
        let evicted = pending.clone().and_then(save);
        let saved = evicted.is_some();
        let mut kept = false;
        let (_, ended) = gate.state.lock().doorbell.answer(
            ask,
            outcome,
            now,
            |t| peers.alive(t),
            |approval| {
                kept = saved && pending.as_ref() == Some(&approval);
                kept
            },
        );
        #[cfg(unix)]
        {
            let mut synced: Vec<(u64, Option<f64>)> = Vec::new();
            let mut revoked_ids: Vec<String> = Vec::new();
            {
                let mut state = gate.state.lock();
                if kept && let Some(approval) = &pending {
                    for (&conn, live) in &mut state.live {
                        if !live.retired && live.key.as_deref() == Some(approval.key.as_str()) {
                            live.until = approval.until;
                            if live.issued_token {
                                synced.push((conn, approval.until));
                            }
                        }
                    }
                }
                if let Some(evicted) = &evicted {
                    for key in evicted {
                        for (&conn, live) in &mut state.live {
                            if !live.instance && live.key.as_deref() == Some(key.as_str()) {
                                live.retire();
                                if std::mem::take(&mut live.issued_token) {
                                    revoked_ids.push(token_grant_for_connection(conn));
                                }
                            }
                        }
                    }
                }
            }
            if !synced.is_empty() || !revoked_ids.is_empty() {
                self.post(move |me| {
                    for (conn, until) in synced {
                        me.sync_devtools_grant(conn, until);
                    }
                    for id in revoked_ids {
                        me.revoke_devtools_grant(id);
                    }
                });
            }
        }
        if saved
            && !kept
            && let Some(orphan) = &pending
        {
            ardia_telemetry::counts::count("cli_socket_approvals_undone");
            undo(orphan);
        }
        let refresh = ended
            .iter()
            .any(|e| matches!(e.outcome, Outcome::HalfHour | Outcome::Always));
        self.deliver(&gate, ended);
        if refresh {
            self.post(|me| me.refresh_settings_values(vec![SettingsQuery::ControlApprovals]));
        }
    }

    #[cfg(unix)]
    fn register_live(
        &self,
        gate: &ControlGate,
        connection: u64,
        grant: Grant,
        stream: &Stream,
    ) -> Result<Grant, Option<Outcome>> {
        let stream = stream.try_clone().map_err(|_| None)?;
        let mut state = gate.state.lock();
        if !grant.instance && !self.program_control_on() {
            ardia_telemetry::counts::count("cli_socket_admissions_after_off");
            return Err(Some(Outcome::Off));
        }
        gate.served_programs.store(true, Ordering::Release);
        state.live.insert(
            connection,
            LiveConnection {
                key: grant.key.clone(),
                until: grant.until,
                instance: grant.instance,
                launch_only: grant.launch_only,
                issued_token: false,
                retired: false,
                stream,
            },
        );
        Ok(grant)
    }

    #[cfg(unix)]
    pub(crate) fn control_closed(&self, connection: u64) {
        let closed = self.control_gate().state.lock().live.remove(&connection);
        if closed.is_some_and(|live| !live.instance && live.issued_token) {
            let id = token_grant_for_connection(connection);
            self.post(move |me| me.revoke_devtools_grant(id));
        }
    }

    pub(crate) fn claim_control_token_scope(&self, connection: u64) -> Option<TokenScope> {
        if connection == 0 {
            return Some(TokenScope::Server);
        }
        #[cfg(unix)]
        {
            let gate = self.control_gate();
            let mut revoke = None;
            let scope = {
                let mut state = gate.state.lock();
                let live = state
                    .live
                    .get_mut(&connection)
                    .filter(|live| !live.retired && !live.launch_only)?;
                let expired =
                    live.key.is_some() && live.until.is_some_and(|until| until <= now_seconds());
                if expired {
                    ardia_telemetry::counts::count("cli_socket_expired_while_waiting");
                    live.retire();
                    if std::mem::take(&mut live.issued_token) {
                        revoke = Some(token_grant_for_connection(connection));
                    }
                    None
                } else {
                    if !live.instance {
                        live.issued_token = true;
                    }
                    Some(token_scope(
                        live.instance,
                        live.key.as_deref(),
                        live.until,
                        connection,
                    ))
                }
            };
            if let Some(id) = revoke {
                self.post(move |me| me.revoke_devtools_grant(id));
            }
            scope
        }
        #[cfg(windows)]
        {
            let gate = self.control_gate();
            let mut state = gate.state.lock();
            if !self.program_control_on() {
                return None;
            }
            let peer = state.live_same_user.get_mut(&connection)?;
            peer.issued_token = true;
            Some(token_scope(false, None, None, connection))
        }
        #[cfg(not(any(unix, windows)))]
        {
            None
        }
    }

    #[cfg(unix)]
    pub(crate) fn sync_devtools_grant(&self, connection: u64, until: Option<f64>) {
        let still_live = self
            .control_gate()
            .state
            .lock()
            .live
            .get(&connection)
            .is_some_and(|live| !live.retired && live.issued_token);
        if !still_live {
            return;
        }
        let Some(engine) = self.engine() else {
            return;
        };
        let id = token_grant_for_connection(connection);
        let call = engine.call_service_secret(
            crate::control_methods::DEVTOOLS_ENDPOINT_CALL,
            "",
            zeroize::Zeroizing::new(
                serde_json::json!({ "grant": id, "until": until, "updateOnly": true }).to_string(),
            ),
        );
        self.spawn(async move {
            if let Err(problem) = call.await {
                log::warn!("control: the engine didn't update a DevTools grant: {problem}");
            }
        });
    }

    pub(crate) fn revoke_devtools_grant(&self, id: String) {
        self.revoke_devtools_grant_attempt(id, 0);
    }

    fn revoke_devtools_grant_attempt(&self, id: String, attempt: u8) {
        let Some(engine) = self.engine() else {
            return;
        };
        let call = engine.call_service(
            crate::control_methods::DEVTOOLS_REVOKE_CALL,
            "",
            &serde_json::json!({ "grant": id }).to_string(),
        );
        let weak = self.weak();
        let token = crate::counted::token();
        let consent = ardia_telemetry::counts::consent_in_scope();
        self.spawn(async move {
            match call.await {
                Ok(reply) => {
                    let took = reply
                        .get("revoked")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false)
                        || reply
                            .get("closed")
                            .and_then(serde_json::Value::as_i64)
                            .is_some_and(|n| n > 0);
                    if took {
                        ardia_telemetry::counts::counting_under(consent, || {
                            ardia_telemetry::counts::count("cli_socket_devtools_grants_revoked");
                        });
                    }
                }
                Err(problem) => {
                    if attempt < 2
                        && let Some(coordinator) = weak.upgrade()
                    {
                        let delay = Duration::from_millis(if attempt == 0 { 200 } else { 1000 });
                        let _ = coordinator.later_or_else_under(
                            "ardia-devtools-revoke",
                            token,
                            delay,
                            move |me| me.revoke_devtools_grant_attempt(id, attempt + 1),
                            || {},
                        );
                    } else {
                        log::warn!("control: the engine didn't revoke a DevTools grant: {problem}");
                    }
                }
            }
        });
    }

    #[cfg(windows)]
    pub(crate) fn admit_same_user_peer(
        &self,
        connection: u64,
        ardia: bool,
        pipe: crate::ipc::socket::Pipe,
    ) -> Result<(), Outcome> {
        let gate = self.control_gate();
        let mut state = gate.state.lock();
        if !ardia && !self.program_control_on() {
            ardia_telemetry::counts::count("cli_socket_admissions_after_off");
            return Err(Outcome::Off);
        }
        gate.served_programs.store(true, Ordering::Release);
        state.live_same_user.insert(
            connection,
            WindowsPeer {
                ardia,
                pipe,
                issued_token: false,
            },
        );
        Ok(())
    }

    #[cfg(windows)]
    pub(crate) fn control_closed(&self, connection: u64) {
        let closed = self
            .control_gate()
            .state
            .lock()
            .live_same_user
            .remove(&connection);
        if closed.is_some_and(|peer| peer.issued_token) {
            let id = token_grant_for_connection(connection);
            self.post(move |me| me.revoke_devtools_grant(id));
        }
    }

    #[cfg(not(any(unix, windows)))]
    pub(crate) fn control_closed(&self, connection: u64) {
        let _ = connection;
    }

    pub(crate) fn control_connection_live(&self, connection: u64) -> bool {
        #[cfg(unix)]
        {
            if connection == 0 {
                return true;
            }
            let gate = self.control_gate();
            let mut revoke = None;
            let live_ok = {
                let mut state = gate.state.lock();
                let Some(live) = state.live.get_mut(&connection) else {
                    return false;
                };
                if live.retired {
                    return false;
                }
                let expired =
                    live.key.is_some() && live.until.is_some_and(|until| until <= now_seconds());
                if expired {
                    ardia_telemetry::counts::count("cli_socket_expired_while_waiting");
                    live.retire();
                    if std::mem::take(&mut live.issued_token) {
                        revoke = Some(token_grant_for_connection(connection));
                    }
                    false
                } else if crate::ipc::socket::peer_hung_up(&live.stream) {
                    ardia_telemetry::counts::count("cli_socket_left_while_served");
                    live.retire();
                    false
                } else {
                    true
                }
            };
            if let Some(id) = revoke {
                self.post(move |me| me.revoke_devtools_grant(id));
            }
            live_ok
        }
        #[cfg(windows)]
        {
            connection == 0
                || self
                    .control_gate()
                    .state
                    .lock()
                    .live_same_user
                    .contains_key(&connection)
        }
        #[cfg(not(any(unix, windows)))]
        {
            connection == 0
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn control_connection_launch_only(&self, connection: u64) -> bool {
        self.control_gate()
            .state
            .lock()
            .live
            .get(&connection)
            .is_some_and(|live| live.launch_only)
    }

    pub(crate) fn control_connection_instance(&self, connection: u64) -> bool {
        #[cfg(unix)]
        {
            self.control_gate()
                .state
                .lock()
                .live
                .get(&connection)
                .is_some_and(|live| live.instance && !live.retired)
        }
        #[cfg(windows)]
        {
            self.control_gate()
                .state
                .lock()
                .live_same_user
                .get(&connection)
                .is_some_and(|peer| peer.ardia)
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = connection;
            false
        }
    }

    pub(crate) fn retire_control_programs(&self) {
        self.clear_file_arms();
        self.end_all_handoffs();
        let gate = self.control_gate();
        #[cfg(any(unix, windows))]
        let mut revoking: Vec<String> = Vec::new();
        #[cfg(windows)]
        let mut windows_connections: Vec<u64> = Vec::new();
        #[cfg(windows)]
        let mut closing = Vec::new();
        let ended = {
            let mut state = gate.state.lock();
            #[cfg(windows)]
            windows_connections.extend(state.live_same_user.keys().copied());
            #[cfg(unix)]
            for (&conn, live) in &mut state.live {
                if !live.instance {
                    live.retire();
                    if std::mem::take(&mut live.issued_token) {
                        revoking.push(token_grant_for_connection(conn));
                    }
                }
            }
            #[cfg(windows)]
            state.live_same_user.retain(|&connection, peer| {
                if std::mem::take(&mut peer.issued_token) {
                    revoking.push(token_grant_for_connection(connection));
                }
                if !peer.ardia {
                    closing.push(peer.pipe.clone());
                }
                peer.ardia
            });
            state.doorbell.stop()
        };
        #[cfg(windows)]
        for pipe in closing {
            crate::ipc::socket::hang_up(&pipe);
        }
        #[cfg(any(unix, windows))]
        if !revoking.is_empty() {
            self.post(move |me| {
                for id in revoking {
                    me.revoke_devtools_grant(id);
                }
            });
        }
        self.deliver(&gate, ended);
        #[cfg(unix)]
        let connections: Vec<u64> = gate.state.lock().live.keys().copied().collect();
        #[cfg(windows)]
        let connections: Vec<u64> = windows_connections;
        #[cfg(not(any(unix, windows)))]
        let connections: Vec<u64> = Vec::new();
        for connection in &connections {
            crate::control_events::retire_connection(*connection);
            crate::control_decide::drop_responder(*connection);
        }
        let served = gate.served_programs.swap(false, Ordering::AcqRel);
        if served || !connections.is_empty() {
            crate::control_tabs::release_program_holds(&connections, served);
            let _ = self.push_cli_holds();
        }
    }

    pub(crate) fn revoke_control_key(
        &self,
        dir: &std::path::Path,
        key: &str,
    ) -> Result<bool, String> {
        let gate = self.control_gate();
        let _changing = gate.approvals_changing.lock();
        let revoked = crate::control_approvals::revoke(dir, key, now_seconds());
        #[cfg(unix)]
        {
            let mut revoking: Vec<String> = Vec::new();
            for (&conn, live) in &mut gate.state.lock().live {
                if !live.instance && live.key.as_deref() == Some(key) {
                    live.retire();
                    if std::mem::take(&mut live.issued_token) {
                        revoking.push(token_grant_for_connection(conn));
                    }
                }
            }
            if !revoking.is_empty() {
                self.post(move |me| {
                    for id in revoking {
                        me.revoke_devtools_grant(id);
                    }
                });
            }
        }
        revoked
    }

    pub fn control_still_approved(&self, grant: &mut Grant) -> bool {
        let now = now_seconds();
        let (Some(key), Some(until)) = (&grant.key, grant.until) else {
            return true;
        };
        if until > now {
            return true;
        }
        let live = self.config.data_dir.as_deref().and_then(|dir| {
            crate::control_approvals::load(dir, now)
                .entries
                .into_iter()
                .find(|a| &a.key == key && a.live(now))
        });
        match live {
            Some(approval) => {
                grant.until = approval.until;
                true
            }
            None => false,
        }
    }

    pub(crate) fn note_approvals_seen(&self) {
        self.control_gate()
            .approvals_seen_ms
            .store(ardia_state::store::now_ms() as u64, Ordering::Relaxed);
    }

    pub(crate) fn arm_approvals_recheck(&self, approvals: &serde_json::Value) {
        if !timed_approvals(approvals) {
            return;
        }
        let gate = self.control_gate();
        if gate.recheck_armed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.recheck_approvals_later(gate);
    }

    fn recheck_approvals_later(&self, gate: Arc<ControlGate>) {
        let disarm = Arc::clone(&gate);
        let started = self.later_or_else_under(
            "ardia-approvals-recheck",
            crate::counted::token(),
            APPROVALS_RECHECK,
            move |me| me.recheck_approvals(gate),
            move || disarm.recheck_armed.store(false, Ordering::Release),
        );
        if !started {
            self.control_gate()
                .recheck_armed
                .store(false, Ordering::Release);
        }
    }

    fn recheck_approvals(&self, gate: Arc<ControlGate>) {
        let now_ms = ardia_state::store::now_ms() as f64;
        let seen = gate.approvals_seen_ms.load(Ordering::Relaxed) as f64;
        let cached = self.cached_settings_value(&SettingsQuery::ControlApprovals);
        let shown = now_ms - seen <= APPROVALS_RECHECK.as_millis() as f64 * 2.0;
        let Some(approvals) = cached.filter(|v| shown && timed_approvals(v)) else {
            gate.recheck_armed.store(false, Ordering::Release);
            return;
        };
        if expired_approvals(&approvals, now_ms) {
            self.refresh_settings_values(vec![SettingsQuery::ControlApprovals]);
        }
        self.signal.emit(HostTopics::SYNC);
        self.recheck_approvals_later(gate);
    }
}

fn approval_untils(approvals: &serde_json::Value) -> impl Iterator<Item = Option<f64>> + '_ {
    approvals
        .get("approvals")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .map(|a| a.get("until").and_then(serde_json::Value::as_f64))
}

#[derive(Clone, Debug, PartialEq)]
pub enum TokenScope {
    Server,
    Grant { id: String, until: Option<f64> },
}

pub fn token_grant_for_connection(connection: u64) -> String {
    format!("c{connection}")
}

pub fn token_scope(
    instance: bool,
    _key: Option<&str>,
    until: Option<f64>,
    connection: u64,
) -> TokenScope {
    if instance {
        TokenScope::Server
    } else {
        TokenScope::Grant {
            id: token_grant_for_connection(connection),
            until,
        }
    }
}

pub fn timed_approvals(approvals: &serde_json::Value) -> bool {
    approval_untils(approvals).any(|until| until.is_some())
}

pub fn expired_approvals(approvals: &serde_json::Value, now_ms: f64) -> bool {
    approval_untils(approvals).any(|until| until.is_some_and(|until| until <= now_ms))
}

pub fn shown_window_unavailable(background: bool, policy: &Policy) -> bool {
    background && !policy.shown_in_background
}

#[cfg(target_os = "macos")]
pub use present::{dismiss, present};

#[cfg(not(target_os = "macos"))]
struct OpenPrompt {
    coordinator: std::sync::Weak<AppCoordinator>,
    window: gpui::AnyWindowHandle,
    fallback: Option<gpui::EntityId>,
}

#[cfg(not(target_os = "macos"))]
thread_local! {
    static OPEN_PROMPTS: std::cell::RefCell<HashMap<u64, OpenPrompt>> =
        std::cell::RefCell::new(HashMap::new());
}

#[cfg(not(target_os = "macos"))]
fn settle_open_prompt(ask: u64, result: PromptResult) {
    let opened = OPEN_PROMPTS.with(|open| open.borrow_mut().remove(&ask));
    if let Some(coordinator) = opened.and_then(|open| open.coordinator.upgrade()) {
        coordinator.answer_control_peer(ask, result);
    }
}

#[cfg(not(target_os = "macos"))]
fn prompt_buttons(question: &Question) -> Vec<gpui::PromptButton> {
    let cancel = question.cancel_choice();
    question
        .titles()
        .into_iter()
        .enumerate()
        .map(|(index, title)| {
            if index == cancel {
                gpui::PromptButton::cancel(title)
            } else {
                gpui::PromptButton::new(title)
            }
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
pub fn present(
    coordinator: &Arc<AppCoordinator>,
    question: Question,
    window: Option<ardia_state::WindowId>,
    cx: &mut gpui::App,
) {
    let ask = question.ask;
    let policy = coordinator.control_policy();
    let parent = (!shown_window_unavailable(coordinator.config().background, &policy))
        .then_some(window)
        .flatten()
        .and_then(|window| coordinator.gpui_window(&window));
    let buttons = prompt_buttons(&question);
    let message = question.message();
    let asked = parent.and_then(|handle| {
        handle
            .update(cx, |_, window, cx| {
                let previous = window.active_prompt_id();
                let answer = window.prompt(
                    gpui::PromptLevel::Warning,
                    TITLE,
                    Some(&message),
                    &buttons,
                    cx,
                );
                let fallback = window.active_prompt_id().filter(|id| Some(*id) != previous);
                (answer, handle, fallback)
            })
            .ok()
    });
    let Some((answer, window, fallback)) = asked else {
        let _counting = question.asked_under.enter();
        coordinator.answer_control_peer(ask, PromptResult::Unshown);
        return;
    };
    OPEN_PROMPTS.with(|open| {
        open.borrow_mut().insert(
            ask,
            OpenPrompt {
                coordinator: Arc::downgrade(coordinator),
                window,
                fallback,
            },
        );
    });
    let count = buttons.len();
    let carried = question.asked_under;
    cx.spawn(async move |_| {
        let choice = answer.await.ok().filter(|index| *index < count);
        let _counting = carried.enter();
        settle_open_prompt(ask, PromptResult::Chose(choice));
    })
    .detach();
}

#[cfg(not(target_os = "macos"))]
pub fn dismiss(ask: u64, cx: &mut gpui::App) {
    if let Some(open) = OPEN_PROMPTS.with(|prompts| prompts.borrow_mut().remove(&ask)) {
        if let Some(id) = open.fallback {
            let _ = open
                .window
                .update(cx, |_, window, cx| window.dismiss_prompt(id, cx));
        }
        if let Some(coordinator) = open.coordinator.upgrade() {
            coordinator.answer_control_peer(ask, PromptResult::Chose(None));
        }
    }
}

#[cfg(target_os = "macos")]
mod present {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::Arc;

    use ardia_state::WindowId;
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    use super::{PromptResult, Question, shown_window_unavailable};
    use crate::coordinator::AppCoordinator;

    const FIRST_BUTTON: isize = 1000;
    const ESCAPE: &str = "\u{1b}";

    struct ShownSheet {
        alert: Retained<AnyObject>,
        parent: Retained<AnyObject>,
    }

    thread_local! {
        static SHOWN: RefCell<HashMap<u64, ShownSheet>> = RefCell::new(HashMap::new());
    }

    use crate::mouse_shortcuts::ns_window_of;

    fn visible(window: &AnyObject) -> bool {
        unsafe {
            let shown: bool = msg_send![window, isVisible];
            let minimized: bool = msg_send![window, isMiniaturized];
            shown && !minimized
        }
    }

    pub fn present(
        coordinator: &Arc<AppCoordinator>,
        question: Question,
        window: Option<WindowId>,
        cx: &mut gpui::App,
    ) {
        let ask = question.ask;
        let policy = coordinator.control_policy();
        let parent = (!shown_window_unavailable(coordinator.config().background, &policy))
            .then_some(window)
            .flatten()
            .and_then(|window| coordinator.gpui_window(&window))
            .and_then(|handle| handle.update(cx, |_, window, _| ns_window_of(window)).ok())
            .flatten()
            .filter(|window| visible(window));
        let Some(parent) = parent else {
            let _counting = question.asked_under.enter();
            coordinator.answer_control_peer(ask, PromptResult::Unshown);
            return;
        };
        let alert = unsafe { build(&question) };
        let weak = Arc::downgrade(coordinator);
        let count = question.choices().len() as isize;
        let block = RcBlock::new(move |response: isize| {
            SHOWN.with(|shown| shown.borrow_mut().remove(&ask));
            let index = response - FIRST_BUTTON;
            let choice = (0..count).contains(&index).then_some(index as usize);
            if let Some(coordinator) = weak.upgrade() {
                coordinator.answer_control_peer(ask, PromptResult::Chose(choice));
            }
        });
        SHOWN.with(|shown| {
            shown.borrow_mut().insert(
                ask,
                ShownSheet {
                    alert: alert.clone(),
                    parent: parent.clone(),
                },
            )
        });
        let hidden = coordinator.config().background;
        unsafe {
            if hidden {
                let _: () = msg_send![&*alert, layout];
                let sheet: *mut AnyObject = msg_send![&*alert, window];
                let _: () = msg_send![&*parent, beginSheet: sheet, completionHandler: &*block];
            } else {
                let _: () = msg_send![&*alert, beginSheetModalForWindow: &*parent, completionHandler: &*block];
            }
        }
    }

    unsafe fn build(question: &Question) -> Retained<AnyObject> {
        unsafe {
            let alert: Retained<AnyObject> = msg_send![class!(NSAlert), new];
            let title = NSString::from_str(super::TITLE);
            let message = NSString::from_str(&question.message());
            let _: () = msg_send![&*alert, setMessageText: &*title];
            let _: () = msg_send![&*alert, setInformativeText: &*message];
            let cancel = question.cancel_choice();
            let mut cancel_button: *mut AnyObject = std::ptr::null_mut();
            for (index, title) in question.titles().into_iter().enumerate() {
                let title = NSString::from_str(title);
                let button: *mut AnyObject = msg_send![&*alert, addButtonWithTitle: &*title];
                if index == 0 {
                    let none = NSString::from_str("");
                    let _: () = msg_send![button, setKeyEquivalent: &*none];
                }
                if index == cancel {
                    let escape = NSString::from_str(ESCAPE);
                    let _: () = msg_send![button, setKeyEquivalent: &*escape];
                    cancel_button = button;
                }
            }
            if !cancel_button.is_null() {
                let window: *mut AnyObject = msg_send![&*alert, window];
                let _: () = msg_send![window, setInitialFirstResponder: cancel_button];
            }
            alert
        }
    }

    pub fn dismiss(ask: u64, _: &mut gpui::App) {
        let shown = SHOWN.with(|shown| {
            shown
                .borrow()
                .get(&ask)
                .map(|sheet| (sheet.alert.clone(), sheet.parent.clone()))
        });
        if let Some((alert, parent)) = shown {
            unsafe {
                let sheet: *mut AnyObject = msg_send![&*alert, window];
                let _: () = msg_send![&*parent, endSheet: sheet, returnCode: 0isize];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_peer::Signer;

    #[test]
    #[cfg(unix)]
    fn a_closed_write_half_has_left_but_only_a_full_close_has_hung_up() {
        let (ours, theirs) = Stream::pair().expect("a socket pair");
        assert!(!peer_left(&ours) && !peer_hung_up(&ours));
        theirs
            .shutdown(std::net::Shutdown::Write)
            .expect("shut the write half");
        assert!(peer_left(&ours), "the request is all in");
        assert!(!peer_hung_up(&ours), "it still waits for the answer");
        drop(theirs);
        assert!(peer_left(&ours));
        assert!(peer_hung_up(&ours), "nobody is left to answer");
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn the_desktop_prompt_offers_the_mac_choices_with_the_last_one_as_cancel() {
        for remember in [true, false] {
            let question = Question {
                ask: 1,
                name: "ardia".into(),
                signed_by: "Not signed".into(),
                path: "/usr/bin/ardia".into(),
                identifier: "ardia".into(),
                remember,
                deadline: 0.0,
                asked_under: crate::counted::carried(),
            };
            let buttons = prompt_buttons(&question);
            let labels: Vec<&str> = buttons.iter().map(|b| b.label().as_ref()).collect();
            assert_eq!(labels, question.titles());
            let cancels: Vec<usize> = (0..buttons.len())
                .filter(|&index| buttons[index].is_cancel())
                .collect();
            assert_eq!(cancels, vec![question.cancel_choice()]);
        }
    }

    fn peer(identifier: &str) -> ControlPeer {
        ControlPeer {
            pid: 7,
            path: Some(format!("/opt/{identifier}")),
            identifier: Some(identifier.into()),
            signer: Signer::Team("T1".into()),
            developer: Some("Dev".into()),
            cdhash: Some("ff".into()),
            hardened: false,
            bundle_name: None,
        }
    }

    fn token(pid: u32) -> PeerToken {
        PeerToken([0, 0, 0, 0, 0, pid, 0, 1])
    }

    fn asked(ring: Ring) -> Question {
        match ring {
            Ring::Asked(question) => question,
            other => panic!("expected an ask, got {other:?}"),
        }
    }

    #[test]
    fn the_prompt_copy_matches_the_old_doorbell() {
        let mut bell = Doorbell::default();
        let p = peer("com.example.agent");
        let q = asked(bell.ring(1, &p, p.approval_key(), token(7), 0.0));
        assert_eq!(TITLE, "A program wants to control Ardia");
        assert_eq!(
            q.message(),
            "“com.example.agent”: Signed by Dev (T1)\n/opt/com.example.agent\n\nIt could open, read and change your tabs and pages, with your logins, as the ardia command can."
        );
        assert_eq!(
            q.titles(),
            vec![
                "Allow Once",
                "Allow for 30 Minutes",
                "Always Allow",
                "Don't Allow"
            ]
        );
        assert_eq!(q.cancel_choice(), 3);
        assert_eq!(q.deadline, ASK_SECONDS);
        let anon = ControlPeer::unknown(9);
        let q = asked(bell.ring(2, &anon, None, token(9), 0.0));
        assert!(!q.remember);
        assert_eq!(q.titles(), vec!["Allow Once", "Don't Allow"]);
        assert_eq!(
            q.message(),
            format!(
                "“An unknown program”: Not signed by an identified developer\n\n{WHAT_IT_CAN_DO}\n\n{ONLY_ONCE}"
            )
        );
        assert_eq!(
            q.answer_for(PromptResult::Chose(Some(1))),
            Some(Outcome::Deny)
        );
        assert_eq!(q.answer_for(PromptResult::Chose(None)), None);
        assert_eq!(q.answer_for(PromptResult::Chose(Some(5))), None);
        assert_eq!(q.answer_for(PromptResult::Unshown), Some(Outcome::Unshown));
        assert_eq!(prompt_text("a\u{2028}b", 5), "ab");
    }

    #[test]
    fn allowing_saves_with_the_old_expiry_and_admits_every_waiter() {
        let mut bell = Doorbell::default();
        let p = peer("agent");
        let key = p.approval_key();
        let q = asked(bell.ring(1, &p, key.clone(), token(7), 100.0));
        assert_eq!(
            bell.ring(2, &p, key.clone(), token(7), 101.0),
            Ring::Joined(q.ask)
        );
        let other_process = asked(bell.ring(3, &p, key, token(8), 101.0));
        let mut saved = None;
        let (ok, ended) = bell.answer(
            q.ask,
            Outcome::HalfHour,
            110.0,
            |_| true,
            |a| {
                saved = Some(a);
                true
            },
        );
        assert!(ok);
        let saved = saved.expect("saved");
        assert_eq!(saved.until, Some(110.0 + HALF_HOUR_SECONDS));
        assert_eq!(saved.added, 110.0);
        assert_eq!(ended.len(), 2);
        assert_eq!(ended[0].connections, vec![1, 2]);
        assert!(
            ended
                .iter()
                .all(|e| e.admit && e.outcome == Outcome::HalfHour)
        );
        assert_eq!(ended[1].ask, other_process.ask);
        assert_eq!(ended[0].grant.until, Some(110.0 + HALF_HOUR_SECONDS));
        assert_eq!(bell.waiting_count(), 0);
    }

    #[test]
    fn always_has_no_expiry_and_unsaved_still_admits_once() {
        let mut bell = Doorbell::default();
        let p = peer("agent");
        let q = asked(bell.ring(1, &p, p.approval_key(), token(7), 0.0));
        let (_, ended) = bell.answer(q.ask, Outcome::Always, 1.0, |_| true, |a| a.until.is_none());
        assert_eq!(ended[0].grant.until, None);
        assert_eq!(ended[0].outcome, Outcome::Always);
        let q = asked(bell.ring(2, &p, p.approval_key(), token(7), 2.0));
        let (_, ended) = bell.answer(q.ask, Outcome::Always, 3.0, |_| true, |_| false);
        assert_eq!(ended[0].outcome, Outcome::Unsaved);
        assert!(ended[0].admit);
        assert_eq!(ended[0].grant, Grant::default());
    }

    #[test]
    fn denying_refuses_and_keeps_the_program_quiet_for_30_seconds() {
        let mut bell = Doorbell::default();
        let p = peer("agent");
        let key = p.approval_key();
        let q = asked(bell.ring(1, &p, key.clone(), token(7), 0.0));
        let twin = asked(bell.ring(2, &p, key.clone(), token(8), 0.0));
        let (ok, ended) = bell.answer(q.ask, Outcome::Deny, 5.0, |_| true, |_| true);
        assert!(ok);
        assert_eq!(ended.len(), 2);
        assert!(ended.iter().all(|e| !e.admit && e.outcome == Outcome::Deny));
        assert_eq!(ended[1].ask, twin.ask);
        assert_eq!(
            bell.ring(3, &p, key.clone(), token(7), 34.0),
            Ring::Refused(Outcome::Quiet)
        );
        assert!(matches!(
            bell.ring(4, &p, key, token(7), 35.0),
            Ring::Asked(_)
        ));
        assert_eq!(
            refusal(Outcome::Quiet),
            "You chose Don't Allow when Ardia asked whether this program may control it."
        );
    }

    #[test]
    fn asks_time_out_after_a_minute_and_end_when_the_program_leaves() {
        let mut bell = Doorbell::default();
        let p = peer("agent");
        let q = asked(bell.ring(1, &p, p.approval_key(), token(7), 0.0));
        assert!(bell.check(59.0, |_| true).is_empty());
        let ended = bell.check(60.0, |_| true);
        assert_eq!(ended[0].outcome, Outcome::Timeout);
        assert_eq!(ended[0].connections, vec![1]);
        assert_eq!(
            bell.ring(2, &p, p.approval_key(), token(7), 61.0),
            Ring::Refused(Outcome::Quiet)
        );
        let (ok, _) = bell.answer(q.ask, Outcome::Once, 61.0, |_| true, |_| true);
        assert!(!ok);
        let anon = ControlPeer::unknown(1);
        let q = asked(bell.ring(3, &anon, None, token(1), 0.0));
        bell.leave(3);
        let (ok, ended) = bell.answer(q.ask, Outcome::Once, 1.0, |_| true, |_| true);
        assert!(!ok);
        assert_eq!(ended[0].outcome, Outcome::Left);
        let q = asked(bell.ring(4, &anon, None, token(1), 0.0));
        let ended = bell.check(1.0, |_| false);
        assert_eq!(ended[0].ask, q.ask);
        assert_eq!(ended[0].outcome, Outcome::Left);
    }

    #[test]
    fn at_most_eight_programs_wait_and_stop_refuses_them_all() {
        let mut bell = Doorbell::default();
        for n in 0..MAX_WAITING as u64 {
            let p = peer(&format!("agent{n}"));
            assert!(matches!(
                bell.ring(n, &p, p.approval_key(), token(n as u32), 0.0),
                Ring::Asked(_)
            ));
        }
        let p = peer("late");
        assert_eq!(
            bell.ring(99, &p, p.approval_key(), token(99), 0.0),
            Ring::Refused(Outcome::Full)
        );
        let ended = bell.stop();
        assert_eq!(ended.len(), MAX_WAITING);
        assert!(ended.iter().all(|e| e.outcome == Outcome::Stopped));
        assert_eq!(
            refusal(Outcome::Unshown),
            "Ardia has to ask before this program may control it, and nobody can see the question (no Ardia window is on screen, or Ardia runs in the background)."
        );
    }

    #[test]
    fn an_ask_stopped_by_turning_control_off_counts_under_the_consent_of_that_write() {
        let lab = crate::race_lab::Lab::new(crate::race_lab::LabOptions {
            telemetry: true,
            ..crate::race_lab::LabOptions::default()
        });
        lab.sharing(false);
        let written_under = crate::counted::token();
        let gate = lab.app.control_gate();
        let a = peer("a");
        let _ = asked(gate.state.lock().doorbell.ring(
            1,
            &a,
            a.approval_key(),
            token(1),
            now_seconds(),
        ));
        lab.sharing(true);
        let field = doorbell_outcome_field(Outcome::Stopped).expect("stops are counted");
        let stopped = || {
            ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
                .get(field)
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        };
        let _ = stopped();
        let engine = lab.app.engine().expect("an engine");
        lab.app.send_control(
            &engine,
            crate::program_control::ControlSend {
                args: serde_json::json!({ "on": false }),
                request: 1,
                on: false,
                consent: written_under,
            },
        );
        assert!(gate.state.lock().doorbell.open_asks().is_empty());
        assert_eq!(stopped(), 0, "control was turned off while sharing was off");
    }

    #[test]
    fn an_ask_that_times_out_is_counted_under_the_consent_it_was_asked_under() {
        let lab = crate::race_lab::Lab::new(crate::race_lab::LabOptions {
            telemetry: true,
            ..crate::race_lab::LabOptions::default()
        });
        lab.sharing(false);
        let mut bell = Doorbell::default();
        let a = peer("a");
        let _ = asked(bell.ring(1, &a, a.approval_key(), token(1), 0.0));
        lab.sharing(true);
        let field = doorbell_outcome_field(Outcome::Timeout).expect("timeouts are counted");
        let timeouts = || {
            ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
                .get(field)
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        };
        let _ = timeouts();
        let ended = bell.check(ASK_SECONDS + 1.0, |_| true);
        assert_eq!(ended.len(), 1);
        lab.app.deliver(&lab.app.control_gate(), ended);
        assert_eq!(timeouts(), 0, "the ask began while sharing was off");
    }

    #[test]
    fn a_queued_question_is_counted_shown_under_the_consent_it_was_asked_under() {
        let lab = crate::race_lab::Lab::new(crate::race_lab::LabOptions {
            telemetry: true,
            ..crate::race_lab::LabOptions::default()
        });
        lab.sharing(false);
        let mut bell = Doorbell::default();
        let a = peer("a");
        let b = peer("b");
        let qa = asked(bell.ring(1, &a, a.approval_key(), token(1), 0.0));
        let qb = Question {
            deadline: f64::MAX,
            ..asked(bell.ring(2, &b, b.approval_key(), token(2), 0.0))
        };
        let gate = lab.app.control_gate();
        assert_eq!(gate.state.lock().prompts.asked(qa.clone(), 0.0).len(), 1);
        assert!(gate.state.lock().prompts.asked(qb, 0.0).is_empty());
        lab.sharing(true);
        let shown = || {
            ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
                .get("cli_socket_doorbells_shown")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        };
        let _ = shown();
        lab.app
            .answer_control_peer(qa.ask, PromptResult::Chose(None));
        assert_eq!(gate.state.lock().prompts.showing(), Some(2));
        assert_eq!(
            shown(),
            0,
            "the queued question was asked while sharing was off"
        );
    }

    #[test]
    fn the_prompt_queue_shows_one_question_at_a_time() {
        let mut bell = Doorbell::default();
        let a = peer("a");
        let b = peer("b");
        let qa = asked(bell.ring(1, &a, a.approval_key(), token(1), 0.0));
        let qb = asked(bell.ring(2, &b, b.approval_key(), token(2), 0.0));
        let mut queue = PromptQueue::default();
        assert_eq!(
            queue.asked(qa.clone(), 0.0),
            vec![PromptStep::Show(qa.clone())]
        );
        assert!(queue.asked(qb.clone(), 0.0).is_empty());
        assert_eq!(
            queue.answered(qa.ask, PromptResult::Chose(Some(2)), 1.0),
            vec![
                PromptStep::Answer(qa.ask, Outcome::Always),
                PromptStep::Show(qb.clone())
            ]
        );
        assert_eq!(queue.ended(qb.ask), vec![PromptStep::Dismiss(qb.ask)]);
        assert!(queue.ended(qb.ask).is_empty());
        assert!(
            queue
                .answered(qb.ask, PromptResult::Chose(None), 2.0)
                .is_empty()
        );
        let late = Question {
            deadline: 5.0,
            ..qa.clone()
        };
        assert!(queue.asked(late, 6.0).is_empty());
        assert_eq!(queue.showing(), None);
        assert!(queue.asked(qa.clone(), 0.0).len() == 1);
        assert!(queue.asked(qb.clone(), 0.0).is_empty());
        assert!(queue.ended(qb.ask).is_empty());
        assert_eq!(
            queue.answered(qa.ask, PromptResult::Unshown, 1.0),
            vec![PromptStep::Answer(qa.ask, Outcome::Unshown)]
        );
    }

    #[test]
    fn the_15_second_recheck_sees_timed_and_expired_approvals() {
        let wire = serde_json::json!({ "approvals": [
            { "key": "a", "until": 5_000.0 },
            { "key": "b" }
        ] });
        assert!(timed_approvals(&wire));
        assert!(!expired_approvals(&wire, 4_999.0));
        assert!(expired_approvals(&wire, 5_000.0));
        let forever = serde_json::json!({ "approvals": [{ "key": "b" }] });
        assert!(!timed_approvals(&forever));
        assert!(!timed_approvals(&serde_json::json!({})));
        assert_eq!(APPROVALS_RECHECK, Duration::from_secs(15));
    }

    struct AlivePeers;

    impl PeerSource for AlivePeers {
        #[cfg(unix)]
        fn identify(&self, _: std::os::fd::RawFd) -> Option<(ControlPeer, PeerToken)> {
            None
        }

        fn alive(&self, _: &PeerToken) -> bool {
            true
        }
    }

    #[test]
    fn saving_an_approval_leaves_the_gate_free_for_main_thread_checks() {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};

        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("s13"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        let gate = app.control_gate();
        *gate.peers.lock() = Arc::new(AlivePeers);
        let p = peer("agent");
        let q = asked(gate.state.lock().doorbell.ring(
            1,
            &p,
            p.approval_key(),
            token(7),
            now_seconds(),
        ));
        let mut free = None;
        app.settle_with(
            q.ask,
            Outcome::Always,
            |_| {
                free = Some(gate.state.try_lock().is_some());
                Some(Vec::new())
            },
            |_| {},
        );
        assert_eq!(
            free,
            Some(true),
            "the approval is saved without the gate held"
        );
        assert!(gate.state.lock().doorbell.open_asks().is_empty());
    }

    fn settling_rig() -> (Arc<AppCoordinator>, Arc<ControlGate>) {
        settling_rig_in(None)
    }

    fn settling_rig_in(
        data_dir: Option<std::path::PathBuf>,
    ) -> (Arc<AppCoordinator>, Arc<ControlGate>) {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};

        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("s24"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let config = crate::CoordinatorConfig {
            data_dir,
            ..crate::CoordinatorConfig::default()
        };
        let app = AppCoordinator::new(store, engine, config);
        let gate = app.control_gate();
        *gate.peers.lock() = Arc::new(AlivePeers);
        (app, gate)
    }

    type AskEnding = fn(&AppCoordinator, &ControlGate);

    #[test]
    fn an_ask_that_ends_while_its_approval_saves_leaves_no_approval_behind() {
        let endings: [(&str, AskEnding); 3] = [
            ("timed out", |_, gate| {
                let ended = gate
                    .state
                    .lock()
                    .doorbell
                    .check(now_seconds() + ASK_SECONDS + 1.0, |_| true);
                assert_eq!(ended.len(), 1);
            }),
            ("left", |_, gate| gate.state.lock().doorbell.leave(1)),
            ("stopped", |app, _| app.retire_control_programs()),
        ];
        for (how, end) in endings {
            let (app, gate) = settling_rig();
            let p = peer("agent");
            let q = asked(gate.state.lock().doorbell.ring(
                1,
                &p,
                p.approval_key(),
                token(7),
                now_seconds(),
            ));
            let file: Mutex<Vec<StoredApproval>> = Mutex::new(Vec::new());
            app.settle_with(
                q.ask,
                Outcome::Always,
                |approval| {
                    file.lock().push(approval);
                    end(&app, &gate);
                    Some(Vec::new())
                },
                |approval| file.lock().retain(|kept| kept.key != approval.key),
            );
            assert!(
                file.lock().is_empty(),
                "an ask that {how} while saving keeps no approval"
            );
            assert!(gate.state.lock().doorbell.open_asks().is_empty());
        }
        let (app, gate) = settling_rig();
        let p = peer("agent");
        let q = asked(gate.state.lock().doorbell.ring(
            1,
            &p,
            p.approval_key(),
            token(7),
            now_seconds(),
        ));
        let file: Mutex<Vec<StoredApproval>> = Mutex::new(Vec::new());
        app.settle_with(
            q.ask,
            Outcome::Always,
            |approval| {
                file.lock().push(approval);
                Some(Vec::new())
            },
            |approval| file.lock().retain(|kept| kept.key != approval.key),
        );
        assert_eq!(file.lock().len(), 1, "an answered ask keeps its approval");
    }

    #[cfg(unix)]
    fn live_with(gate: &ControlGate, connection: u64, key: &str, until: f64) -> Stream {
        let (stream, other) = Stream::pair().expect("a socket pair");
        gate.state.lock().live.insert(
            connection,
            LiveConnection {
                key: Some(key.to_owned()),
                until: Some(until),
                instance: false,
                launch_only: false,
                issued_token: false,
                retired: false,
                stream,
            },
        );
        other
    }

    #[cfg(unix)]
    #[test]
    fn an_expired_connection_is_judged_from_memory_and_a_new_approval_renews_it() {
        let dir = tempfile::tempdir().expect("a data folder");
        let (app, gate) = settling_rig_in(Some(dir.path().to_owned()));
        let p = peer("agent");
        let key = p.approval_key().expect("a key");
        let now = now_seconds();
        assert!(
            crate::control_approvals::add(dir.path(), p.approval(&key, now, None), now).is_some()
        );
        let _expired = live_with(&gate, 5, &key, now - 1.0);
        assert!(
            !app.control_connection_live(5),
            "a grant that ran out ends without the approvals file being read"
        );
        let (app, gate) = settling_rig();
        let _waiting = live_with(&gate, 6, &key, now_seconds() - 1.0);
        let q = asked(
            gate.state
                .lock()
                .doorbell
                .ring(1, &p, Some(key), token(7), now_seconds()),
        );
        app.settle_with(q.ask, Outcome::Always, |_| Some(Vec::new()), |_| {});
        assert!(
            app.control_connection_live(6),
            "a fresh Always reaches the program already connected under that key"
        );
    }

    fn coordinator_with_control(
        on: bool,
    ) -> (Arc<AppCoordinator>, Arc<ardia_engine::MockBrowserEngine>) {
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("s2"),
        ));
        let engine = Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine.clone(), crate::CoordinatorConfig::default());
        app.dispatch_action(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("cliControl", on),
            from_sync: false,
        })
        .expect("settings");
        (app, engine)
    }

    #[cfg(not(windows))]
    fn program_grant() -> Grant {
        Grant {
            key: Some("agent".into()),
            ..Grant::default()
        }
    }

    #[test]
    #[cfg(windows)]
    fn windows_devtools_requires_both_engine_services_before_returning_a_grant() {
        use crate::control_methods::{DEVTOOLS_ENDPOINT_CALL, DEVTOOLS_REVOKE_CALL, UNREADABLE};
        use ardia_engine::mock::MockCall;
        use serde_json::json;

        for (issuer, revoker) in [(false, false), (true, false), (false, true), (true, true)] {
            let (app, engine) = coordinator_with_control(true);
            app.admit_same_user_peer(
                51,
                false,
                crate::ipc::socket::Pipe::from(std::os::windows::io::OwnedHandle::from(
                    tempfile::tempfile().unwrap(),
                )),
            )
            .expect("a live Windows peer");
            engine.take_calls();
            if issuer {
                engine.set_service_handler(DEVTOOLS_ENDPOINT_CALL, |_, args| {
                    assert_eq!(args["grant"], "c51");
                    Ok(json!({
                        "grant": "c51",
                        "token": "example-token-for-c51",
                        "port": 9222,
                        "generation": 1,
                    }))
                });
            }
            if revoker {
                engine.set_service_handler(DEVTOOLS_REVOKE_CALL, |_, args| {
                    assert_eq!(args["grant"], token_grant_for_connection(0));
                    Ok(json!({"revoked": false, "closed": 0}))
                });
            }

            let (send, receive) = std::sync::mpsc::channel();
            app.read_devtools_endpoint(51, move |answer| send.send(answer).unwrap());
            app.poll_parked();
            let answer = receive.try_recv().expect("the DevTools endpoint reply");
            if issuer && revoker {
                assert_eq!(answer.unwrap()["token"], "example-token-for-c51");
            } else {
                assert_eq!(answer.unwrap_err().message, UNREADABLE);
            }
            let calls: Vec<_> = engine
                .take_calls()
                .into_iter()
                .filter_map(|call| match call {
                    MockCall::Service { name, .. }
                        if matches!(
                            name.as_str(),
                            DEVTOOLS_REVOKE_CALL | DEVTOOLS_ENDPOINT_CALL | "ac_cli_control"
                        ) =>
                    {
                        Some(name)
                    }
                    _ => None,
                })
                .collect();
            if revoker {
                assert_eq!(calls, [DEVTOOLS_REVOKE_CALL, DEVTOOLS_ENDPOINT_CALL]);
            } else {
                assert_eq!(calls, [DEVTOOLS_REVOKE_CALL]);
            }
        }
    }

    #[test]
    #[cfg(windows)]
    fn an_abandoned_revoker_probe_never_issues_a_devtools_grant() {
        use crate::control_methods::{DEVTOOLS_ENDPOINT_CALL, DEVTOOLS_REVOKE_CALL};
        use std::sync::atomic::{AtomicBool, Ordering};

        let (app, engine) = coordinator_with_control(true);
        let pipe = std::os::windows::io::OwnedHandle::from(tempfile::tempfile().unwrap());
        app.admit_same_user_peer(61, false, crate::ipc::socket::Pipe::from(pipe))
            .expect("a live Windows peer");
        engine.set_service_handler(DEVTOOLS_REVOKE_CALL, |_, _| {
            Ok(serde_json::json!({"revoked": false, "closed": 0}))
        });
        engine.gate().hold_services(&[DEVTOOLS_REVOKE_CALL]);
        let abandoned = Arc::new(AtomicBool::new(false));
        let ticket = crate::request_ticket::Ticket::admitted(
            app.clock(),
            Duration::from_secs(3),
            abandoned.clone(),
        );
        let (send, receive) = std::sync::mpsc::channel();
        crate::request_ticket::under(Some(ticket), || {
            app.read_devtools_endpoint(61, move |answer| send.send(answer).unwrap());
        });
        let held = engine.gate().held();
        assert_eq!(held.len(), 1);
        abandoned.store(true, Ordering::Release);
        assert!(engine.gate().release(held[0].id));
        app.poll_parked();

        assert_eq!(
            receive.try_recv().unwrap().unwrap_err().message,
            crate::control_protocol::NO_ANSWER_IN_TIME
        );
        assert!(!engine.take_calls().iter().any(|call| matches!(call,
            ardia_engine::mock::MockCall::Service { name, .. } if name == DEVTOOLS_ENDPOINT_CALL
        )));
    }

    #[test]
    #[cfg(windows)]
    fn windows_devtools_grants_end_when_the_pipe_closes_or_control_turns_off() {
        use ardia_engine::mock::MockCall;
        use serde_json::json;

        let (app, engine) = coordinator_with_control(true);
        engine.set_service_handler(crate::control_methods::DEVTOOLS_REVOKE_CALL, |_, _| {
            Ok(json!({"revoked": true}))
        });
        let devtools_grant = |id| TokenScope::Grant {
            id: token_grant_for_connection(id),
            until: None,
        };
        for (id, ardia) in [(41, false), (42, false), (43, true)] {
            app.admit_same_user_peer(
                id,
                ardia,
                crate::ipc::socket::Pipe::from(std::os::windows::io::OwnedHandle::from(
                    tempfile::tempfile().unwrap(),
                )),
            )
            .expect("a live Windows peer");
            assert_eq!(app.claim_control_token_scope(id), Some(devtools_grant(id)));
        }
        app.admit_same_user_peer(
            44,
            false,
            crate::ipc::socket::Pipe::from(std::os::windows::io::OwnedHandle::from(
                tempfile::tempfile().unwrap(),
            )),
        )
        .expect("a Windows peer that did not request a grant");
        app.control_closed(41);
        assert_eq!(app.claim_control_token_scope(41), None);
        app.stop_program_control_now();
        app.retire_control_programs();
        assert_eq!(app.claim_control_token_scope(42), None);
        assert!(app.control_connection_live(43));
        assert_eq!(app.claim_control_token_scope(43), None);
        app.control_closed(43);
        app.pump();

        let mut revoked: Vec<_> = engine
            .take_calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::Service { name, args, .. }
                    if name == crate::control_methods::DEVTOOLS_REVOKE_CALL =>
                {
                    args["grant"].as_str().map(str::to_owned)
                }
                _ => None,
            })
            .collect();
        revoked.sort();
        assert_eq!(revoked, [41, 42, 43].map(token_grant_for_connection));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_linux_relaunch_can_open_links_without_program_access() {
        for control_on in [false, true] {
            let (app, _) = coordinator_with_control(control_on);
            app.set_control_policy(Policy {
                own_code: Some(crate::control_peer::resolve_self()),
                ..Policy::default()
            });
            let (stream, _peer) = Stream::pair().expect("pair");
            let grant = app
                .admit_control_peer(40, &stream, &AtomicBool::new(false))
                .expect("the second launch can hand off links");
            assert!(grant.launch_only);
            assert_eq!(
                app.answer_control_from(
                    40,
                    "open_url",
                    &serde_json::json!({"url": "https://a.test"})
                )
                .expect("a launch link opens"),
                serde_json::json!({"opened": true})
            );
            assert_eq!(
                app.answer_control_from(
                    40,
                    "open_urls",
                    &serde_json::json!({"urls": ["https://b.test", "https://a.test"]})
                )
                .expect("a launch's links open as one batch"),
                serde_json::json!({"opened": 2})
            );
            assert!(app.control_admits(40, "open_window").is_ok());
            for method in ["status", "subscribe", "quit"] {
                assert!(app.control_admits(40, method).is_err(), "{method}");
            }
            assert_eq!(app.claim_control_token_scope(40), None);
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_linux_launch_after_an_update_replaced_the_running_browser_still_hands_off_links() {
        let me = std::fs::read_link("/proc/self/exe")
            .expect("own executable")
            .into_os_string()
            .into_string()
            .expect("utf-8 path");
        let folder = std::path::Path::new(&me)
            .parent()
            .expect("folder")
            .display()
            .to_string();
        for (own, admitted) in [
            (format!("{me} (deleted)"), true),
            (format!("{folder}/chrome (deleted)"), false),
            ("/usr/lib/ardia/ardia (deleted)".to_owned(), false),
        ] {
            let (app, _) = coordinator_with_control(false);
            app.set_control_policy(Policy {
                own_code: Some(crate::control_peer::ControlPeer::unknown(1)),
                own_executable: Some(own.clone()),
                ..Policy::default()
            });
            let (stream, _peer) = Stream::pair().expect("pair");
            let grant = app.admit_control_peer(40, &stream, &AtomicBool::new(false));
            assert_eq!(
                grant.as_ref().is_ok_and(|grant| grant.launch_only),
                admitted,
                "{own}"
            );
        }
    }

    #[cfg(target_os = "linux")]
    struct RunningProgram(PeerToken);

    #[cfg(target_os = "linux")]
    impl PeerSource for RunningProgram {
        fn identify(&self, _: std::os::fd::RawFd) -> Option<(ControlPeer, PeerToken)> {
            Some((crate::control_peer::resolve(&self.0), self.0))
        }

        fn alive(&self, token: &PeerToken) -> bool {
            crate::control_peer::alive(token)
        }
    }

    #[cfg(target_os = "linux")]
    fn linux_rig(data: &std::path::Path) -> Arc<AppCoordinator> {
        let (app, _) = settling_rig_in(Some(data.to_owned()));
        app.set_waker(|| {});
        app.start();
        app.dispatch_action(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("cliControl", true),
            from_sync: false,
        })
        .expect("settings");
        app.pump();
        app.set_control_policy(Policy::default());
        app
    }

    #[cfg(target_os = "linux")]
    fn admit_answering(
        app: &Arc<AppCoordinator>,
        connection: u64,
        choice: usize,
    ) -> (Result<Grant, Option<Outcome>>, Option<Question>) {
        let (stream, other) = Stream::pair().expect("pair");
        let admitting = {
            let app = app.clone();
            std::thread::spawn(move || {
                let _other = other;
                app.admit_control_peer(connection, &stream, &AtomicBool::new(false))
            })
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let mut asked = None;
        while !admitting.is_finished() {
            app.pump();
            for effect in app.take_effects() {
                if let ShellEffect::AskControlPeer { question, .. } = effect {
                    app.answer_control_peer(question.ask, PromptResult::Chose(Some(choice)));
                    asked = Some(question);
                }
            }
            assert!(std::time::Instant::now() < deadline, "no admission");
            std::thread::sleep(Duration::from_millis(5));
        }
        (admitting.join().expect("admitting"), asked)
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_linux_program_can_be_remembered_and_its_changed_file_is_asked_about_again() {
        use crate::control_peer::tests::programs;
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().expect("data");
        let folder = tempfile::tempdir().expect("folder");
        let path = programs::install(folder.path());
        let shown = path.to_str().expect("utf-8").to_owned();
        let app = linux_rig(data.path());
        let first = programs::run(&path);
        app.set_control_peers(Arc::new(RunningProgram(first.token)));
        let (granted, asked) = admit_answering(&app, 1, 2);
        let asked = asked.expect("the first connection is asked about");
        assert!(asked.remember);
        assert_eq!(
            asked.titles(),
            REMEMBER_CHOICES
                .iter()
                .map(|(title, _)| *title)
                .collect::<Vec<_>>()
        );
        assert_eq!(asked.path, shown);
        let key = format!("code:{}:{shown}", programs::hash_of(&path));
        assert_eq!(
            granted.expect("Always Allow lets it in").key.as_deref(),
            Some(key.as_str())
        );
        let saved = crate::control_approvals::load(data.path(), now_seconds()).entries;
        assert_eq!(
            saved
                .iter()
                .map(|a| (a.key.as_str(), a.until))
                .collect::<Vec<_>>(),
            vec![(key.as_str(), None)]
        );
        let (again, asked_again) = admit_answering(&app, 2, 3);
        assert_eq!(asked_again, None, "a remembered program isn't asked again");
        assert_eq!(
            again.expect("let straight back in").key.as_deref(),
            Some(key.as_str())
        );
        drop(first);
        programs::change(&path);
        let changed = programs::run(&path);
        app.set_control_peers(Arc::new(RunningProgram(changed.token)));
        let before = now_seconds();
        let (granted, asked) = admit_answering(&app, 3, 1);
        assert!(asked.expect("the changed file is asked about").remember);
        let changed_key = format!("code:{}:{shown}", programs::hash_of(&path));
        assert_ne!(changed_key, key);
        assert_eq!(
            granted
                .expect("Allow for 30 Minutes lets it in")
                .key
                .as_deref(),
            Some(changed_key.as_str())
        );
        let saved = crate::control_approvals::load(data.path(), now_seconds()).entries;
        let until = saved
            .iter()
            .find(|a| a.key == changed_key)
            .and_then(|a| a.until)
            .expect("a timed approval");
        assert!(
            until >= before + HALF_HOUR_SECONDS - 1.0
                && until <= now_seconds() + HALF_HOUR_SECONDS + 1.0
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_deleted_linux_program_is_only_offered_allow_once_and_nothing_is_saved() {
        use crate::control_peer::tests::programs;
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().expect("data");
        let folder = tempfile::tempdir().expect("folder");
        let path = programs::install(folder.path());
        let app = linux_rig(data.path());
        let running = programs::run(&path);
        std::fs::remove_file(&path).expect("remove");
        app.set_control_peers(Arc::new(RunningProgram(running.token)));
        let (granted, asked) = admit_answering(&app, 1, 0);
        let asked = asked.expect("asked");
        assert!(!asked.remember);
        assert_eq!(asked.titles(), vec!["Allow Once", "Don't Allow"]);
        assert_eq!(granted.expect("Allow Once lets it in").key, None);
        assert!(
            crate::control_approvals::load(data.path(), now_seconds())
                .entries
                .is_empty()
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_program_approved_as_control_turns_off_is_never_admitted() {
        let (app, _) = coordinator_with_control(true);
        let gate = app.control_gate();
        let (stream, _peer) = Stream::pair().expect("pair");
        app.dispatch_action(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("cliControl", false),
            from_sync: false,
        })
        .expect("off");
        app.retire_control_programs();
        assert_eq!(
            app.register_live(&gate, 41, program_grant(), &stream),
            Err(Some(Outcome::Off))
        );
        assert!(!app.control_connection_live(41));
        let instance = Grant {
            instance: true,
            ..Grant::default()
        };
        assert!(app.register_live(&gate, 42, instance, &stream).is_ok());
    }

    #[test]
    #[cfg(unix)]
    fn an_answer_that_lands_after_control_turned_off_refuses_the_waiters() {
        let (app, _) = coordinator_with_control(true);
        let gate = app.control_gate();
        let (stream, _peer) = Stream::pair().expect("pair");
        let (sender, admitted) = std::sync::mpsc::sync_channel(1);
        {
            let mut state = gate.state.lock();
            state.senders.insert(43, sender);
            state
                .waiting_streams
                .insert(43, stream.try_clone().expect("copy"));
        }
        let ended = vec![Ended {
            ask: 1,
            outcome: Outcome::Always,
            admit: true,
            grant: program_grant(),
            connections: vec![43],
            counted_under: crate::counted::carried(),
        }];
        app.dispatch_action(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("cliControl", false),
            from_sync: false,
        })
        .expect("off");
        app.retire_control_programs();
        app.deliver(&gate, ended);
        assert!(matches!(
            admitted.try_recv(),
            Ok(Admission::Refused(Outcome::Off))
        ));
        assert!(!app.control_connection_live(43));
    }

    #[test]
    fn background_instances_only_show_the_question_when_a_test_asks() {
        let policy = Policy::default();
        assert!(shown_window_unavailable(true, &policy));
        assert!(!shown_window_unavailable(false, &policy));
        let shown = Policy {
            shown_in_background: true,
            ..Policy::default()
        };
        assert!(!shown_window_unavailable(true, &shown));
    }
}
