use std::path::{Path, PathBuf};
use std::sync::Arc;

use ardia_ui::host::UpdateChannel;

use crate::desktop_update_worker::{UpdateWorker, WorkerActivity};
use crate::net::Transport;
use crate::windows_updates::Failure;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checked<O> {
    UpToDate { newer_than_latest: bool },
    Offer(O),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Session<O, R> {
    UpToDate { newer_than_latest: bool },
    Found(O),
    Ready(R),
    Failed(Failure),
}

pub trait UpdateInstaller: Clone + Send + Sync + 'static {
    type Install: Clone + Send + 'static;
    type Offer: Clone + Send + 'static;
    type Ready: Clone + Send + 'static;

    const THREAD: &'static str;
    const START_FAILURE: &'static str;

    fn feed_url(&self, channel: UpdateChannel) -> String;

    fn install(&self) -> Self::Install;

    fn check(
        &self,
        transport: &dyn Transport,
        install: &Self::Install,
        channel: UpdateChannel,
    ) -> Result<Checked<Self::Offer>, Failure>;

    fn package_bytes(offer: &Self::Offer) -> Option<u64>;

    fn stage(
        &self,
        transport: &dyn Transport,
        offer: &Self::Offer,
        downloads: &Path,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Self::Ready, Failure>;

    fn version(offer: &Self::Offer) -> &str;

    fn staged_offer(ready: &Self::Ready) -> &Self::Offer;

    fn same_release(staged: &Self::Offer, offered: &Self::Offer) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProgressMeter {
    total: u64,
    reported: u64,
}

impl ProgressMeter {
    pub(crate) fn start(total: u64) -> Self {
        Self { total, reported: 0 }
    }

    pub(crate) fn advance(&mut self, received: u64) -> Option<(u64, u64)> {
        let received = received.min(self.total);
        if received < self.reported {
            return None;
        }
        self.reported = received;
        Some((received, self.total))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    Report,
    Stage(u64),
}

pub(crate) fn plan(fetch_package: bool, package_bytes: Option<u64>) -> Plan {
    match package_bytes {
        Some(total) if fetch_package => Plan::Stage(total),
        _ => Plan::Report,
    }
}

pub(crate) fn run_session<A: UpdateInstaller>(
    installer: &A,
    transport: &dyn Transport,
    install: &A::Install,
    downloads: &Path,
    channel: UpdateChannel,
    fetch_package: bool,
    progress: &mut dyn FnMut(&A::Offer, u64, u64),
) -> Session<A::Offer, A::Ready> {
    let offer = match installer.check(transport, install, channel) {
        Err(failure) => return Session::Failed(failure),
        Ok(Checked::UpToDate { newer_than_latest }) => {
            return Session::UpToDate { newer_than_latest };
        }
        Ok(Checked::Offer(offer)) => offer,
    };
    let Plan::Stage(total) = plan(fetch_package, A::package_bytes(&offer)) else {
        return Session::Found(offer);
    };
    let mut meter = ProgressMeter::start(total);
    progress(&offer, 0, total);
    let staged = installer.stage(transport, &offer, downloads, &mut |received, _| {
        if let Some((received, total)) = meter.advance(received) {
            progress(&offer, received, total);
        }
    });
    match staged {
        Ok(ready) => Session::Ready(ready),
        Err(failure) => Session::Failed(failure),
    }
}

pub(crate) fn settle_staged<O, R: Clone>(
    slot: &mut Option<(UpdateChannel, R)>,
    channel: UpdateChannel,
    session: &Session<O, R>,
    same_release: impl FnOnce(&R, &O) -> bool,
) {
    match session {
        Session::Ready(ready) => *slot = Some((channel, ready.clone())),
        Session::UpToDate { .. } => *slot = None,
        Session::Found(offer) => {
            slot.take_if(|(from, ready)| *from != channel || !same_release(ready, offer));
        }
        Session::Failed(_) => {}
    }
}

pub(crate) fn staged_for<R: Clone>(
    slot: &Option<(UpdateChannel, R)>,
    channel: UpdateChannel,
) -> Option<R> {
    slot.as_ref()
        .filter(|(from, _)| *from == channel)
        .map(|(_, ready)| ready.clone())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Gate {
    pub(crate) active: WorkerActivity,
    pub(crate) session: u64,
}

impl Gate {
    pub(crate) fn admit_check(&mut self) -> Option<u64> {
        if self.active != WorkerActivity::Idle {
            return None;
        }
        self.active = WorkerActivity::Checking;
        self.session = self.session.wrapping_add(1);
        Some(self.session)
    }

    pub(crate) fn unspawned_check(&mut self, session: u64) {
        if self.checking(session) {
            self.active = WorkerActivity::Idle;
            self.session = session.wrapping_sub(1);
        }
    }

    pub(crate) fn settle_check(&mut self, session: u64) -> bool {
        let settles = self.checking(session);
        if settles {
            self.active = WorkerActivity::Idle;
        }
        settles
    }

    pub(crate) fn checking_session(&self) -> Option<u64> {
        (self.active == WorkerActivity::Checking).then_some(self.session)
    }

    fn checking(&self, session: u64) -> bool {
        self.active == WorkerActivity::Checking && self.session == session
    }
}

pub struct DesktopBackend<A: UpdateInstaller> {
    pub(crate) installer: A,
    downloads: PathBuf,
    transport: Arc<dyn Transport>,
    pub(crate) worker: UpdateWorker<A::Ready>,
}

impl<A: UpdateInstaller> Clone for DesktopBackend<A> {
    fn clone(&self) -> Self {
        Self {
            installer: self.installer.clone(),
            downloads: self.downloads.clone(),
            transport: self.transport.clone(),
            worker: self.worker.clone(),
        }
    }
}

pub trait SessionBackend: Clone + Send + 'static {
    type Install: Clone + Send + 'static;
    type Offer: Clone + Send + 'static;
    type Ready: Clone + Send + 'static;

    fn busy(&self) -> bool;

    fn active_session(&self) -> Option<u64>;

    fn current_session(&self) -> u64;

    fn ready(&self, channel: UpdateChannel) -> Option<Self::Ready>;

    fn feed_url(&self, channel: UpdateChannel) -> String;

    fn offer_version(offer: &Self::Offer) -> &str;

    fn ready_offer(ready: &Self::Ready) -> &Self::Offer;

    fn same_release(staged: &Self::Offer, offered: &Self::Offer) -> bool;

    fn begin_with_progress(
        &self,
        channel: UpdateChannel,
        fetch_package: bool,
        progress: impl FnMut(&Self::Offer, u64, u64) + Send + 'static,
        finish: impl FnOnce(u64, Self::Install, Session<Self::Offer, Self::Ready>) + Send + 'static,
    ) -> Option<u64>;

    fn begin(
        &self,
        channel: UpdateChannel,
        fetch_package: bool,
        finish: impl FnOnce(Self::Install, Session<Self::Offer, Self::Ready>) + Send + 'static,
    ) -> bool {
        let done = move |_, install, session| finish(install, session);
        self.begin_with_progress(channel, fetch_package, |_, _, _| {}, done)
            .is_some()
    }
}

impl<A: UpdateInstaller> DesktopBackend<A> {
    pub(crate) fn with_installer(
        installer: A,
        downloads: PathBuf,
        transport: Arc<dyn Transport>,
    ) -> Self {
        Self {
            installer,
            downloads,
            transport,
            worker: UpdateWorker::default(),
        }
    }

    pub fn forget_ready_where(&self, channel: UpdateChannel, staged: impl FnOnce(&A::Offer) -> bool) {
        self.worker
            .forget_ready(|from, ready| from == channel && staged(A::staged_offer(ready)));
    }
}

impl<A: UpdateInstaller> SessionBackend for DesktopBackend<A> {
    type Install = A::Install;
    type Offer = A::Offer;
    type Ready = A::Ready;

    fn busy(&self) -> bool {
        self.worker.busy()
    }

    fn active_session(&self) -> Option<u64> {
        self.worker.active_session()
    }

    fn current_session(&self) -> u64 {
        self.worker.current_session()
    }

    fn ready(&self, channel: UpdateChannel) -> Option<A::Ready> {
        self.worker.ready(channel)
    }

    fn feed_url(&self, channel: UpdateChannel) -> String {
        self.installer.feed_url(channel)
    }

    fn offer_version(offer: &A::Offer) -> &str {
        A::version(offer)
    }

    fn ready_offer(ready: &A::Ready) -> &A::Offer {
        A::staged_offer(ready)
    }

    fn same_release(staged: &A::Offer, offered: &A::Offer) -> bool {
        A::same_release(staged, offered)
    }

    fn begin_with_progress(
        &self,
        channel: UpdateChannel,
        fetch_package: bool,
        mut progress: impl FnMut(&A::Offer, u64, u64) + Send + 'static,
        finish: impl FnOnce(u64, A::Install, Session<A::Offer, A::Ready>) + Send + 'static,
    ) -> Option<u64> {
        let me = self.clone();
        self.worker.begin(
            A::THREAD,
            A::START_FAILURE,
            move || {
                let install = me.installer.install();
                let session = run_session(
                    &me.installer,
                    &*me.transport,
                    &install,
                    &me.downloads,
                    channel,
                    fetch_package,
                    &mut progress,
                );
                (install, session)
            },
            move |(_, session), slot| {
                settle_staged(slot, channel, session, |ready, offer| {
                    A::same_release(A::staged_offer(ready), offer)
                })
            },
            move |id, (install, session)| finish(id, install, session),
        )
    }
}

#[cfg(any(test, kani))]
fn session_of(pick: u8, offer: u8, ready: u8) -> Session<u8, u8> {
    match pick % 4 {
        0 => Session::UpToDate {
            newer_than_latest: offer.is_multiple_of(2),
        },
        1 => Session::Found(offer),
        2 => Session::Ready(ready),
        _ => Session::Failed(Failure::Checksum),
    }
}

#[cfg(any(test, kani))]
fn channel_of(pick: bool) -> UpdateChannel {
    if pick {
        UpdateChannel::Nightly
    } else {
        UpdateChannel::Stable
    }
}

#[cfg(any(test, kani))]
fn check_staged_step(before: Option<(bool, u8)>, channel: bool, pick: u8, offer: u8, ready: u8) {
    let mut slot = before.map(|(from, staged)| (channel_of(from), staged));
    let session = session_of(pick, offer, ready);
    let channel = channel_of(channel);
    settle_staged(&mut slot, channel, &session, |staged, offered| {
        staged == offered
    });
    for asked in [UpdateChannel::Stable, UpdateChannel::Nightly] {
        if let Some(seen) = staged_for(&slot, asked) {
            assert!(slot == Some((asked, seen)));
        }
    }
    match session {
        Session::Ready(staged) => assert!(slot == Some((channel, staged))),
        Session::UpToDate { .. } => assert!(slot.is_none()),
        Session::Found(offered) => {
            let kept = before
                .map(|(from, staged)| (channel_of(from), staged))
                .filter(|(from, staged)| *from == channel && *staged == offered);
            assert!(slot == kept);
        }
        Session::Failed(_) => {
            assert!(slot == before.map(|(from, staged)| (channel_of(from), staged)));
        }
    }
}

#[cfg(any(test, kani))]
fn check_progress(total: u64, reports: [u64; 4]) {
    let mut meter = ProgressMeter::start(total);
    let mut last = 0;
    for received in reports {
        if let Some((shown, of)) = meter.advance(received) {
            assert!(of == total);
            assert!(shown >= last);
            assert!(shown <= total);
            last = shown;
        }
    }
}

#[cfg(any(test, kani))]
fn check_gate(events: [u8; 6]) {
    let mut gate = Gate::default();
    let mut admitted: Option<u64> = None;
    let mut settled_sessions = 0u64;
    for event in events {
        let before = gate;
        match event % 4 {
            0 => {
                let started = gate.admit_check();
                if before.active == WorkerActivity::Idle {
                    assert!(started == Some(before.session.wrapping_add(1)));
                    assert!(gate.checking_session() == started);
                    admitted = started;
                } else {
                    assert!(started.is_none() && gate == before);
                }
            }
            1 => {
                if let Some(session) = admitted.take() {
                    gate.unspawned_check(session);
                    assert!(gate.active == WorkerActivity::Idle);
                    assert!(gate.session == session.wrapping_sub(1));
                }
            }
            2 => {
                if let Some(session) = admitted.take() {
                    assert!(gate.settle_check(session));
                    assert!(gate.active == WorkerActivity::Idle && gate.session == session);
                    settled_sessions += 1;
                }
            }
            _ => {
                assert!(!gate.settle_check(gate.session.wrapping_sub(1)));
                assert!(gate == before);
            }
        }
        assert!(admitted.is_some() == (gate.active == WorkerActivity::Checking));
    }
    if let Some(session) = admitted {
        assert!(gate.settle_check(session));
    }
    assert!(gate.active == WorkerActivity::Idle);
    assert!(settled_sessions <= gate.session);
}

#[cfg(any(test, kani))]
fn check_plan(fetch_package: bool, package_bytes: Option<u64>) {
    match plan(fetch_package, package_bytes) {
        Plan::Stage(total) => assert!(fetch_package && package_bytes == Some(total)),
        Plan::Report => assert!(!fetch_package || package_bytes.is_none()),
    }
}

#[cfg(kani)]
#[kani::proof]
fn a_session_never_hands_one_channels_staged_update_to_another() {
    let before: Option<(bool, u8)> = kani::any();
    check_staged_step(before, kani::any(), kani::any(), kani::any(), kani::any());
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn progress_within_an_attempt_never_goes_backwards_or_past_the_total() {
    check_progress(kani::any(), kani::any());
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(7)]
fn every_admitted_check_ends_idle_and_spawn_failure_restores_the_session() {
    check_gate(kani::any());
}

#[cfg(kani)]
#[kani::proof]
fn only_a_requested_download_with_a_known_package_is_staged() {
    check_plan(kani::any(), kani::any());
}

#[cfg(test)]
#[path = "lifecycle_tests.rs"]
mod tests;
