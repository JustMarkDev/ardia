use std::sync::Weak;

use ashpd::desktop::global_shortcuts::{BindShortcutsOptions, GlobalShortcuts, NewShortcut};
use ashpd::desktop::{CreateSessionOptions, Session};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::future::Either;
use futures::{FutureExt, Stream, StreamExt};

use super::{hop, pressed, revoked};
use crate::coordinator::AppCoordinator;
use crate::global_hotkey::registry::{GlobalShortcut, Presses};
use crate::global_hotkey::search::HotKeyRole;
use crate::global_hotkey::{self, Chord};

enum Op {
    Register {
        ticket: u64,
        role: HotKeyRole,
        chord: Chord,
    },
    Unregister {
        role: HotKeyRole,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeySignal {
    pub session: String,
    pub id: String,
    pub at: u64,
    pub down: bool,
    pub token: Option<String>,
}

struct Live {
    ticket: u64,
    path: String,
    session: Session<GlobalShortcuts>,
}

type Bound = Option<Live>;

fn session_path(session: &Session<GlobalShortcuts>) -> Option<String> {
    serde_json::to_value(session)
        .ok()?
        .as_str()
        .map(str::to_owned)
}

pub fn ticket_for(live: Option<(u64, &str)>, signal: &KeySignal) -> Option<u64> {
    let (ticket, path) = live?;
    (path == signal.session).then_some(ticket)
}

pub struct Portal {
    ops: UnboundedSender<Op>,
    next: u64,
}

impl Portal {
    pub fn start(coordinator: Weak<AppCoordinator>) -> Option<Self> {
        let (ops, waiting) = unbounded();
        let started = crate::counted::thread_under(
            "ardia-global-shortcuts",
            crate::counted::token(),
            move || async_io::block_on(serve(coordinator, waiting)),
        );
        if let Err(problem) = started {
            log::warn!("the global shortcut portal thread didn't start: {problem}");
            return None;
        }
        Some(Portal { ops, next: 0 })
    }
}

impl GlobalShortcut for Portal {
    type Handle = u64;

    fn register(&mut self, role: HotKeyRole, chord: Chord) -> Option<u64> {
        self.next += 1;
        let ticket = self.next;
        self.ops
            .unbounded_send(Op::Register {
                ticket,
                role,
                chord,
            })
            .ok()?;
        Some(ticket)
    }

    fn unregister(&mut self, role: HotKeyRole, _: u64) {
        if self.ops.unbounded_send(Op::Unregister { role }).is_err() {
            log::debug!("the global shortcut portal thread has stopped");
        }
    }
}

const fn shortcut_id(role: HotKeyRole) -> &'static str {
    match role {
        HotKeyRole::Little => "little-ardia",
        HotKeyRole::Search => "search-with-little-ardia",
    }
}

const fn description(role: HotKeyRole) -> &'static str {
    match role {
        HotKeyRole::Little => "New Little Ardia Window",
        HotKeyRole::Search => "Search with Little Ardia",
    }
}

fn role_of(id: &str) -> Option<HotKeyRole> {
    HotKeyRole::ALL
        .into_iter()
        .find(|role| shortcut_id(*role) == id)
}

fn key_name(keysym: u32) -> Option<String> {
    let name = xkeysym::Keysym::new(keysym).name()?;
    Some(name.strip_prefix("XK_").unwrap_or(name).to_owned())
}

pub fn trigger(chord: Chord) -> Option<String> {
    let has = |bit: u32| chord.modifiers & bit != 0;
    let mut parts: Vec<String> = [
        (global_hotkey::MOD_COMMAND, "CTRL"),
        (global_hotkey::MOD_OPTION, "ALT"),
        (global_hotkey::MOD_SHIFT, "SHIFT"),
        (global_hotkey::MOD_CONTROL, "LOGO"),
    ]
    .into_iter()
    .filter(|(bit, _)| has(*bit))
    .map(|(_, name)| name.to_owned())
    .collect();
    parts.push(key_name(chord.key_code)?);
    Some(parts.join("+"))
}

async fn bind(
    portal: &GlobalShortcuts,
    role: HotKeyRole,
    chord: Chord,
) -> ashpd::Result<Option<Session<GlobalShortcuts>>> {
    let session = portal
        .create_session(CreateSessionOptions::default())
        .await?;
    let preferred = trigger(chord);
    let shortcut = NewShortcut::new(shortcut_id(role), description(role))
        .preferred_trigger(preferred.as_deref());
    let answer = portal
        .bind_shortcuts(&session, &[shortcut], None, BindShortcutsOptions::default())
        .await?
        .response();
    let bound = answer.is_ok_and(|bound| {
        bound
            .shortcuts()
            .iter()
            .any(|shortcut| shortcut.id() == shortcut_id(role))
    });
    if bound {
        return Ok(Some(session));
    }
    close(&session).await;
    Ok(None)
}

async fn close(session: &Session<GlobalShortcuts>) {
    if let Err(problem) = session.close().await {
        log::debug!("the global shortcut portal didn't close a session: {problem}");
    }
}

async fn release(bound: &mut Bound) {
    if let Some(live) = bound.take() {
        close(&live.session).await;
    }
}

fn millis(at: std::time::Duration) -> u64 {
    u64::try_from(at.as_millis()).unwrap_or(u64::MAX)
}

fn activation_token(
    options: &std::collections::HashMap<String, ashpd::zvariant::OwnedValue>,
) -> Option<String> {
    let token = <&str>::try_from(options.get("activation_token")?).ok()?;
    (!token.is_empty()).then(|| token.to_owned())
}

pub fn ready_in_order<S: Stream<Item = KeySignal> + Unpin>(
    first: KeySignal,
    signals: &mut S,
) -> Vec<KeySignal> {
    let mut batch = vec![first];
    while let Some(Some(signal)) = signals.next().now_or_never() {
        batch.push(signal);
    }
    batch.sort_by_key(|signal| signal.at);
    batch
}

pub fn admit(presses: &mut Presses, role: HotKeyRole, signal: &KeySignal) -> bool {
    if signal.down {
        presses.pressed(role, signal.at)
    } else {
        presses.released(role, signal.at);
        false
    }
}

async fn refuse_everything(coordinator: &Weak<AppCoordinator>, mut waiting: UnboundedReceiver<Op>) {
    while let Some(op) = waiting.next().await {
        if let Op::Register { ticket, role, .. } = op {
            hop(coordinator, move |app| revoked(app, role, ticket));
        }
    }
}

async fn serve(coordinator: Weak<AppCoordinator>, waiting: UnboundedReceiver<Op>) {
    let portal = match GlobalShortcuts::new().await {
        Ok(portal) => portal,
        Err(problem) => {
            log::info!("the desktop has no global shortcuts portal: {problem}");
            return refuse_everything(&coordinator, waiting).await;
        }
    };
    let signals = futures::try_join!(portal.receive_activated(), portal.receive_deactivated());
    let (activated, deactivated) = match signals {
        Ok(signals) => signals,
        Err(problem) => {
            log::info!("the global shortcuts portal didn't report presses: {problem}");
            return refuse_everything(&coordinator, waiting).await;
        }
    };
    let presses_in = activated
        .map(|press| KeySignal {
            session: press.session_handle().as_str().to_owned(),
            id: press.shortcut_id().to_owned(),
            at: millis(press.timestamp()),
            down: true,
            token: activation_token(press.options()),
        })
        .boxed_local();
    let releases_in = deactivated
        .map(|release| KeySignal {
            session: release.session_handle().as_str().to_owned(),
            id: release.shortcut_id().to_owned(),
            at: millis(release.timestamp()),
            down: false,
            token: None,
        })
        .boxed_local();
    let mut keys = futures::stream::select(presses_in, releases_in);
    let mut waiting = waiting;
    let mut sessions: [Bound; 2] = [None, None];
    let mut presses = Presses::default();
    loop {
        let signals = match futures::future::select(waiting.next(), keys.next()).await {
            Either::Left((Some(op), _)) => {
                apply(&portal, &coordinator, &mut sessions, &mut presses, op).await;
                continue;
            }
            Either::Right((Some(first), _)) => ready_in_order(first, &mut keys),
            Either::Left((None, _)) | Either::Right((None, _)) => return,
        };
        for signal in signals {
            let Some(role) = role_of(&signal.id) else {
                continue;
            };
            let live = sessions[role.index()]
                .as_ref()
                .map(|live| (live.ticket, live.path.as_str()));
            let Some(ticket) = ticket_for(live, &signal) else {
                continue;
            };
            if admit(&mut presses, role, &signal) {
                let token = signal.token;
                hop(&coordinator, move |app| pressed(app, role, ticket, token));
            }
        }
    }
}

async fn apply(
    portal: &GlobalShortcuts,
    coordinator: &Weak<AppCoordinator>,
    sessions: &mut [Bound; 2],
    presses: &mut Presses,
    op: Op,
) {
    match op {
        Op::Register {
            ticket,
            role,
            chord,
        } => {
            release(&mut sessions[role.index()]).await;
            presses.forget(role);
            match bind(portal, role, chord).await {
                Ok(Some(session)) => match session_path(&session) {
                    Some(path) => {
                        sessions[role.index()] = Some(Live {
                            ticket,
                            path,
                            session,
                        })
                    }
                    None => {
                        close(&session).await;
                        hop(coordinator, move |app| revoked(app, role, ticket));
                    }
                },
                Ok(None) => hop(coordinator, move |app| revoked(app, role, ticket)),
                Err(problem) => {
                    log::info!("the global shortcuts portal refused a shortcut: {problem}");
                    hop(coordinator, move |app| revoked(app, role, ticket));
                }
            }
        }
        Op::Unregister { role } => {
            release(&mut sessions[role.index()]).await;
            presses.forget(role);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        KeySignal, activation_token, admit, ready_in_order, role_of, shortcut_id, ticket_for,
    };
    use crate::global_hotkey::registry::Presses;
    use crate::global_hotkey::search::HotKeyRole;
    use ashpd::zvariant::{OwnedValue, Str};
    use futures::{FutureExt, StreamExt};

    fn signal(role: HotKeyRole, at: u64, down: bool) -> KeySignal {
        KeySignal {
            session: "/org/freedesktop/portal/desktop/session/1_7/new".to_owned(),
            id: shortcut_id(role).to_owned(),
            at,
            down,
            token: None,
        }
    }

    #[test]
    fn overlapping_presses_replay_in_order_before_the_held_key_gate() {
        use HotKeyRole::{Little, Search};
        let downs = futures::stream::iter([signal(Little, 1, true), signal(Search, 2, true)]);
        let ups = futures::stream::iter([signal(Search, 3, false), signal(Little, 4, false)]);
        let mut keys = futures::stream::select(downs, ups);
        let first = keys
            .next()
            .now_or_never()
            .flatten()
            .expect("a signal is ready");
        let batch = ready_in_order(first, &mut keys);
        assert_eq!(
            batch.iter().map(|signal| signal.at).collect::<Vec<_>>(),
            [1, 2, 3, 4]
        );
        let mut presses = Presses::default();
        let fired: Vec<_> = batch
            .iter()
            .filter(|signal| {
                admit(
                    &mut presses,
                    role_of(&signal.id).expect("our shortcut"),
                    signal,
                )
            })
            .map(|signal| signal.at)
            .collect();
        assert_eq!(fired, [1, 2]);
        assert!(
            admit(&mut presses, Search, &signal(Search, 5, true)),
            "Search's next real press still fires after both keys were released"
        );
    }

    #[test]
    fn a_signal_from_a_replaced_session_never_reaches_the_new_binding() {
        let current = signal(HotKeyRole::Little, 7, true);
        let live = Some((9, current.session.as_str()));
        assert_eq!(ticket_for(live, &current), Some(9));
        let stale = KeySignal {
            session: "/org/freedesktop/portal/desktop/session/1_7/old".to_owned(),
            ..current.clone()
        };
        assert_eq!(
            ticket_for(live, &stale),
            None,
            "a buffered press from the old session must not open Little Ardia"
        );
        assert_eq!(ticket_for(None, &current), None);
    }

    #[test]
    fn the_activation_token_is_read_from_the_press_options() {
        let options = std::collections::HashMap::from([(
            "activation_token".to_owned(),
            OwnedValue::from(Str::from("xdg-token")),
        )]);
        assert_eq!(activation_token(&options).as_deref(), Some("xdg-token"));
        let empty = std::collections::HashMap::from([(
            "activation_token".to_owned(),
            OwnedValue::from(Str::from("")),
        )]);
        assert_eq!(activation_token(&empty), None);
        assert_eq!(activation_token(&std::collections::HashMap::new()), None);
    }
}
