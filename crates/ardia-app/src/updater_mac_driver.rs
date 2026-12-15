use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_foundation::NSError;

use super::platform::{
    CHOICE_DISMISS, CHOICE_INSTALL, STAGE_DOWNLOADED, STAGE_INSTALLING, item_build, item_channel,
    item_version, newer_than_latest_from_error, skip_keeping_skips,
};
use super::{
    PendingUpdate, StagedAnswer, SwitchEvent, answer_for_staged, current_channel, note_later,
    pending_update, set_pending,
};

pub(crate) struct SendChoiceReply(pub(crate) block2::RcBlock<dyn Fn(isize)>);

unsafe impl Send for SendChoiceReply {}

impl SendChoiceReply {
    pub(crate) fn call(&self, choice: isize) {
        self.0.call((choice,));
    }

    pub(crate) fn skip_keeping_skips(&self) {
        skip_keeping_skips(&self.0);
    }

    pub(crate) fn answer_install(&self, outcome: crate::update_prewarm::InstallOutcome) {
        match outcome {
            crate::update_prewarm::InstallOutcome::Proceed => self.call(CHOICE_INSTALL),
            crate::update_prewarm::InstallOutcome::Reject => self.skip_keeping_skips(),
        }
    }
}

pub(crate) struct ReadyReply {
    pub(crate) build: String,
    pub(crate) channel: Option<String>,
    pub(crate) reply: SendChoiceReply,
}

pub struct DriverIvars {
    standard: Retained<AnyObject>,
    pub(crate) shown_build: std::cell::RefCell<Option<String>>,
    pub(crate) shown_version: std::cell::RefCell<Option<String>>,
    pub(crate) shown_channel: std::cell::RefCell<Option<String>>,
    check_cancel: std::cell::RefCell<Option<block2::RcBlock<dyn Fn()>>>,
    download_cancel: std::cell::RefCell<Option<block2::RcBlock<dyn Fn()>>>,
    pub(crate) ready_reply: std::cell::RefCell<Option<ReadyReply>>,
    pub(crate) retry_termination: std::cell::RefCell<Option<block2::RcBlock<dyn Fn()>>>,
    pub(crate) superseded: std::cell::Cell<bool>,
    download: std::cell::RefCell<crate::updater_progress::DownloadThrottle>,
    extract: std::cell::RefCell<crate::updater_progress::ExtractThrottle>,
    showing_standard: std::cell::Cell<bool>,
    pub(crate) pending_install: crate::update_prewarm::PendingInstall,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "ArdiaGpuiUserDriver"]
    #[ivars = DriverIvars]
    pub(crate) struct QuietDriver;

    impl QuietDriver {
        #[unsafe(method(showUpdatePermissionRequest:reply:))]
        fn permission_request(&self, request: &AnyObject, reply: &AnyObject) {
            let _: () = unsafe {
                msg_send![&*self.ivars().standard, showUpdatePermissionRequest: request, reply: reply]
            };
        }

        #[unsafe(method(showUserInitiatedUpdateCheckWithCancellation:))]
        fn user_initiated_check(&self, cancellation: &block2::Block<dyn Fn()>) {
            self.ivars().showing_standard.set(false);
            self.ivars().superseded.set(false);
            *self.ivars().retry_termination.borrow_mut() = None;
            *self.ivars().check_cancel.borrow_mut() = Some(cancellation.copy());
            note_later(SwitchEvent::ManualStarted(current_channel()));
            super::settle_now();
            super::notify_updates();
        }

        #[unsafe(method(showUpdateFoundWithAppcastItem:state:reply:))]
        fn found(&self, item: &AnyObject, state: &AnyObject, reply: &block2::Block<dyn Fn(isize)>) {
            let stage: isize = unsafe { msg_send![state, stage] };
            let user: Bool = unsafe { msg_send![state, userInitiated] };
            let info_only: Bool = unsafe { msg_send![item, isInformationOnlyUpdate] };
            let channel = item_channel(item);
            let build = item_build(item);
            let version = item_version(item);
            *self.ivars().check_cancel.borrow_mut() = None;
            *self.ivars().retry_termination.borrow_mut() = None;
            *self.ivars().shown_build.borrow_mut() = (!build.is_empty()).then(|| build.clone());
            *self.ivars().shown_version.borrow_mut() = (!version.is_empty()).then(|| version.clone());
            *self.ivars().shown_channel.borrow_mut() = channel.clone();
            if stage != STAGE_INSTALLING
                && !super::on_channel(channel.as_deref(), current_channel())
            {
                self.ivars().superseded.set(true);
                if user.as_bool() {
                    note_later(SwitchEvent::Switched(current_channel()));
                }
                self.ivars().pending_install.reject();
                crate::update_prewarm::reject();
                return skip_keeping_skips(reply);
            }
            self.ivars().superseded.set(false);
            if info_only.as_bool() {
                self.ivars().showing_standard.set(true);
                let _: () = unsafe {
                    msg_send![&*self.ivars().standard, showUpdateFoundWithAppcastItem: item, state: state, reply: reply]
                };
                return;
            }
            if stage == STAGE_INSTALLING {
                match answer_for_staged(&build, &version, channel.as_deref(), user.as_bool()) {
                    StagedAnswer::Skip => {
                        self.ivars().pending_install.reject();
                        crate::update_prewarm::reject();
                        return skip_keeping_skips(reply);
                    }
                    StagedAnswer::Install => {
                        let reply = SendChoiceReply(reply.copy());
                        let hold =
                            crate::update_prewarm::before_install(&build, move |outcome| {
                                reply.answer_install(outcome);
                            });
                        self.ivars().pending_install.replace(Some(hold));
                        return;
                    }
                    StagedAnswer::Keep => {
                        crate::update_prewarm::warm(&build);
                        if !super::dropping(&build) {
                            set_pending(Some(PendingUpdate::ready(version)));
                        }
                        return reply.call((CHOICE_DISMISS,));
                    }
                    StagedAnswer::Ask if super::take_install_when_ready() => {
                        super::note_installing_build(build.clone());
                        set_pending(Some(PendingUpdate::ready(version.clone())));
                        note_later(SwitchEvent::Installing {
                            channel: current_channel(),
                            version: (!version.is_empty()).then_some(version),
                        });
                        super::settle_now();
                        super::notify_updates();
                        let reply = SendChoiceReply(reply.copy());
                        let hold =
                            crate::update_prewarm::before_install(&build, move |outcome| {
                                reply.answer_install(outcome);
                            });
                        self.ivars().pending_install.replace(Some(hold));
                        return;
                    }
                    StagedAnswer::Ask => {
                        crate::update_prewarm::warm_for_prompt(&build);
                        super::record_staged_ready(&build, &version, channel.as_deref());
                        note_later(SwitchEvent::Ready {
                            channel: current_channel(),
                            version: (!version.is_empty()).then_some(version),
                        });
                        super::settle_now();
                        super::notify_updates();
                        return reply.call((CHOICE_DISMISS,));
                    }
                }
            }
            if user.as_bool() {
                self.ivars().download.borrow_mut().reset();
                self.ivars().extract.borrow_mut().reset();
                let next = if stage == STAGE_DOWNLOADED {
                    PendingUpdate::extracting(version.clone(), None)
                } else {
                    PendingUpdate::downloading(version.clone(), 0, None)
                };
                set_pending(Some(next));
                let channel = current_channel();
                let shown = (!version.is_empty()).then_some(version);
                if stage == STAGE_DOWNLOADED {
                    note_later(SwitchEvent::Installing {
                        channel,
                        version: shown,
                    });
                } else {
                    note_later(SwitchEvent::Downloading {
                        channel,
                        version: shown,
                    });
                }
                super::settle_now();
                super::notify_updates();
                return reply.call((CHOICE_INSTALL,));
            }
            if pending_update().is_none_or(|pending| !pending.downloaded && !pending.in_progress())
            {
                set_pending(Some(PendingUpdate::available(version)));
            }
            reply.call((CHOICE_DISMISS,));
        }

        #[unsafe(method(showUpdateReleaseNotesWithDownloadData:))]
        fn release_notes(&self, data: &AnyObject) {
            if self.ivars().showing_standard.get() {
                let _: () = unsafe {
                    msg_send![&*self.ivars().standard, showUpdateReleaseNotesWithDownloadData: data]
                };
            }
        }

        #[unsafe(method(showUpdateReleaseNotesFailedToDownloadWithError:))]
        fn release_notes_failed(&self, error: &NSError) {
            if self.ivars().showing_standard.get() {
                let _: () = unsafe {
                    msg_send![&*self.ivars().standard, showUpdateReleaseNotesFailedToDownloadWithError: error]
                };
            }
        }

        #[unsafe(method(showUpdateNotFoundWithError:acknowledgement:))]
        fn update_not_found(&self, error: &NSError, acknowledgement: &block2::Block<dyn Fn()>) {
            *self.ivars().check_cancel.borrow_mut() = None;
            *self.ivars().download_cancel.borrow_mut() = None;
            *self.ivars().retry_termination.borrow_mut() = None;
            super::set_install_when_ready(false);
            if pending_update().is_some_and(|pending| !pending.downloaded) {
                set_pending(None);
            }
            note_later(SwitchEvent::NotFound {
                newer_than_latest: newer_than_latest_from_error(error),
            });
            super::settle_now();
            super::notify_updates();
            acknowledgement.call(());
        }

        #[unsafe(method(showUpdaterError:acknowledgement:))]
        fn updater_error(&self, error: &NSError, acknowledgement: &block2::Block<dyn Fn()>) {
            *self.ivars().check_cancel.borrow_mut() = None;
            *self.ivars().download_cancel.borrow_mut() = None;
            *self.ivars().ready_reply.borrow_mut() = None;
            *self.ivars().retry_termination.borrow_mut() = None;
            super::set_install_when_ready(false);
            log::warn!("[updater] {}", error.localizedDescription());
            if pending_update().is_some_and(|pending| {
                pending.in_progress() || (pending.downloaded && super::staged().is_none())
            }) {
                set_pending(None);
            }
            if super::staged().is_none() {
                note_later(SwitchEvent::RetireReady);
            }
            note_later(SwitchEvent::Finished {
                failed: true,
                session: None,
            });
            super::settle_now();
            super::notify_updates();
            acknowledgement.call(());
        }

        #[unsafe(method(showDownloadInitiatedWithCancellation:))]
        fn download_initiated(&self, cancellation: &block2::Block<dyn Fn()>) {
            *self.ivars().check_cancel.borrow_mut() = None;
            *self.ivars().download_cancel.borrow_mut() = Some(cancellation.copy());
            self.ivars().download.borrow_mut().reset();
            if !self.session_compatible() {
                return;
            }
            let version = self.active_version();
            set_pending(Some(PendingUpdate::downloading(version.clone(), 0, None)));
            note_later(SwitchEvent::Downloading {
                channel: current_channel(),
                version: (!version.is_empty()).then_some(version),
            });
            super::settle_now();
            super::notify_updates();
        }

        #[unsafe(method(showDownloadDidReceiveExpectedContentLength:))]
        fn download_expected_length(&self, expected_content_length: u64) {
            if !self.session_compatible() {
                return;
            }
            let (received, expected) = self.ivars().download.borrow_mut().set_expected(
                (expected_content_length > 0).then_some(expected_content_length),
                std::time::Instant::now(),
            );
            set_pending(Some(PendingUpdate::downloading(
                self.active_version(),
                received,
                expected,
            )));
        }

        #[unsafe(method(showDownloadDidReceiveDataOfLength:))]
        fn download_received_data(&self, length: u64) {
            if !self.session_compatible() {
                return;
            }
            let update = self
                .ivars()
                .download
                .borrow_mut()
                .add_bytes(length, std::time::Instant::now());
            if let Some((received, expected)) = update {
                set_pending(Some(PendingUpdate::downloading(
                    self.active_version(),
                    received,
                    expected,
                )));
            }
        }

        #[unsafe(method(showDownloadDidStartExtractingUpdate))]
        fn extraction_started(&self) {
            *self.ivars().download_cancel.borrow_mut() = None;
            self.ivars().extract.borrow_mut().reset();
            if !self.session_compatible() {
                return;
            }
            let version = self.active_version();
            set_pending(Some(PendingUpdate::extracting(version.clone(), None)));
            note_later(SwitchEvent::Installing {
                channel: current_channel(),
                version: (!version.is_empty()).then_some(version),
            });
            super::settle_now();
            super::notify_updates();
        }

        #[unsafe(method(showExtractionReceivedProgress:))]
        fn extraction_progress(&self, progress: f64) {
            if !self.session_compatible() {
                return;
            }
            let update = self
                .ivars()
                .extract
                .borrow_mut()
                .record(progress, std::time::Instant::now());
            if let Some(fraction) = update {
                set_pending(Some(PendingUpdate::extracting(
                    self.active_version(),
                    Some(fraction),
                )));
            }
        }

        #[unsafe(method(showReadyToInstallAndRelaunch:))]
        fn ready_to_install(&self, reply: &block2::Block<dyn Fn(isize)>) {
            *self.ivars().check_cancel.borrow_mut() = None;
            *self.ivars().download_cancel.borrow_mut() = None;
            *self.ivars().retry_termination.borrow_mut() = None;
            let build = self
                .ivars()
                .shown_build
                .borrow()
                .clone()
                .or_else(|| super::staged().map(|staged| staged.build))
                .filter(|build| !build.is_empty());
            let channel = self.active_channel();
            if self.ivars().superseded.get()
                || !super::on_channel(channel.as_deref(), current_channel())
            {
                if let Some(previous) = self.ivars().ready_reply.borrow_mut().take() {
                    previous.reply.call(CHOICE_DISMISS);
                }
                self.ivars().pending_install.reject();
                crate::update_prewarm::reject();
                super::clear_staged_for_skip(build.unwrap_or_default());
                skip_keeping_skips(reply);
                super::settle_now();
                super::notify_updates();
                return;
            }
            let version = self.active_version();
            if super::take_install_when_ready() {
                if let Some(previous) = self.ivars().ready_reply.borrow_mut().take() {
                    previous.reply.call(CHOICE_DISMISS);
                }
                super::note_installing_build(build.clone().unwrap_or_default());
                set_pending(Some(PendingUpdate::ready(version.clone())));
                note_later(SwitchEvent::Installing {
                    channel: current_channel(),
                    version: (!version.is_empty()).then_some(version),
                });
                super::settle_now();
                super::notify_updates();
                let reply = SendChoiceReply(reply.copy());
                if let Some(build) = build.as_deref() {
                    let hold = crate::update_prewarm::before_install(build, move |outcome| {
                        reply.answer_install(outcome);
                    });
                    self.ivars().pending_install.replace(Some(hold));
                } else {
                    reply.call(CHOICE_INSTALL);
                }
                return;
            }
            if let Some(build) = build.as_deref() {
                crate::update_prewarm::warm_for_prompt(build);
            }
            let previous = self.ivars().ready_reply.borrow_mut().replace(ReadyReply {
                build: build.unwrap_or_default(),
                channel,
                reply: SendChoiceReply(reply.copy()),
            });
            if let Some(previous) = previous {
                previous.reply.call(CHOICE_DISMISS);
            }
            set_pending(Some(PendingUpdate::ready(version.clone())));
            note_later(SwitchEvent::Ready {
                channel: current_channel(),
                version: (!version.is_empty()).then_some(version),
            });
            super::settle_now();
            super::notify_updates();
        }

        #[unsafe(method(showInstallingUpdateWithApplicationTerminated:retryTerminatingApplication:))]
        fn installing_update(
            &self,
            application_terminated: Bool,
            retry: &block2::Block<dyn Fn()>,
        ) {
            let version = self.active_version();
            let shown = (!version.is_empty()).then_some(version.clone());
            if application_terminated.as_bool() {
                *self.ivars().retry_termination.borrow_mut() = None;
                note_later(SwitchEvent::Installing {
                    channel: current_channel(),
                    version: shown,
                });
            } else {
                *self.ivars().retry_termination.borrow_mut() = Some(retry.copy());
                set_pending(Some(PendingUpdate::ready(version)));
                note_later(SwitchEvent::Ready {
                    channel: current_channel(),
                    version: shown,
                });
            }
            super::settle_now();
            super::notify_updates();
        }

        #[unsafe(method(showUpdateInstalledAndRelaunched:acknowledgement:))]
        fn installed_and_relaunched(
            &self,
            _relaunched: Bool,
            acknowledgement: &block2::Block<dyn Fn()>,
        ) {
            *self.ivars().retry_termination.borrow_mut() = None;
            acknowledgement.call(());
        }

        #[unsafe(method(showUpdateInFocus))]
        fn show_in_focus(&self) {
            if self.ivars().showing_standard.get() {
                let _: () = unsafe { msg_send![&*self.ivars().standard, showUpdateInFocus] };
            } else if self.ivars().retry_termination.borrow().is_some() {
                let version = self.active_version();
                set_pending(Some(PendingUpdate::ready(version.clone())));
                note_later(SwitchEvent::Ready {
                    channel: current_channel(),
                    version: (!version.is_empty()).then_some(version),
                });
                super::settle_now();
                super::notify_updates();
            }
        }

        #[unsafe(method(dismissUpdateInstallation))]
        fn dismiss_installation(&self) {
            super::set_install_when_ready(false);
            self.ivars().pending_install.clear();
            *self.ivars().ready_reply.borrow_mut() = None;
            *self.ivars().retry_termination.borrow_mut() = None;
            *self.ivars().check_cancel.borrow_mut() = None;
            *self.ivars().download_cancel.borrow_mut() = None;
            *self.ivars().shown_build.borrow_mut() = None;
            *self.ivars().shown_version.borrow_mut() = None;
            *self.ivars().shown_channel.borrow_mut() = None;
            self.ivars().superseded.set(false);
            self.ivars().download.borrow_mut().reset();
            self.ivars().extract.borrow_mut().reset();
            if pending_update().is_some_and(|pending| {
                pending.in_progress() || (pending.downloaded && super::staged().is_none())
            }) {
                set_pending(None);
            }
            if super::staged().is_none() {
                note_later(SwitchEvent::RetireReady);
            }
            if self.ivars().showing_standard.replace(false) {
                let _: () =
                    unsafe { msg_send![&*self.ivars().standard, dismissUpdateInstallation] };
            }
            super::settle_now();
            super::notify_updates();
        }
    }
);

impl QuietDriver {
    pub(crate) fn new(standard: Retained<AnyObject>) -> Retained<QuietDriver> {
        let this = QuietDriver::alloc().set_ivars(DriverIvars {
            standard,
            shown_build: std::cell::RefCell::new(None),
            shown_version: std::cell::RefCell::new(None),
            shown_channel: std::cell::RefCell::new(None),
            check_cancel: std::cell::RefCell::new(None),
            download_cancel: std::cell::RefCell::new(None),
            ready_reply: std::cell::RefCell::new(None),
            retry_termination: std::cell::RefCell::new(None),
            superseded: std::cell::Cell::new(false),
            download: std::cell::RefCell::new(crate::updater_progress::DownloadThrottle::default()),
            extract: std::cell::RefCell::new(crate::updater_progress::ExtractThrottle::default()),
            showing_standard: std::cell::Cell::new(false),
            pending_install: crate::update_prewarm::PendingInstall::default(),
        });
        unsafe { msg_send![super(this), init] }
    }

    pub(crate) fn has_ready_or_retry(&self) -> bool {
        self.ivars().ready_reply.borrow().is_some()
            || self.ivars().retry_termination.borrow().is_some()
    }

    pub(crate) fn retry_termination(&self) -> bool {
        let Some(retry) = self.ivars().retry_termination.borrow_mut().take() else {
            return false;
        };
        let version = self.active_version();
        note_later(SwitchEvent::Installing {
            channel: current_channel(),
            version: (!version.is_empty()).then_some(version),
        });
        super::settle_now();
        super::notify_updates();
        retry.call(());
        true
    }

    pub(crate) fn dismiss_for_channel_switch(&self, next_channel: super::UpdateChannel) {
        let ready = self.ivars().ready_reply.borrow_mut().take();
        if let Some(ready) = ready {
            if !super::on_channel(ready.channel.as_deref(), next_channel) {
                self.ivars().superseded.set(true);
                self.ivars().pending_install.reject();
                crate::update_prewarm::reject();
                *self.ivars().retry_termination.borrow_mut() = None;
                super::clear_staged_for_skip(ready.build);
                ready.reply.skip_keeping_skips();
            } else {
                ready.reply.call(CHOICE_DISMISS);
            }
            return;
        }
        if !self.active_on_channel(next_channel) {
            self.ivars().superseded.set(true);
            self.ivars().pending_install.reject();
            crate::update_prewarm::reject();
            *self.ivars().retry_termination.borrow_mut() = None;
            if pending_update().is_some() {
                set_pending(None);
            }
        }
    }

    fn active_channel(&self) -> Option<String> {
        self.ivars()
            .shown_channel
            .borrow()
            .clone()
            .or_else(|| super::staged().and_then(|staged| staged.channel))
    }

    fn active_on_channel(&self, channel: super::UpdateChannel) -> bool {
        super::on_channel(self.active_channel().as_deref(), channel)
    }

    fn session_compatible(&self) -> bool {
        !self.ivars().superseded.get() && self.active_on_channel(current_channel())
    }

    fn active_version(&self) -> String {
        self.ivars()
            .shown_version
            .borrow()
            .clone()
            .or_else(|| super::staged().map(|staged| staged.shown))
            .or_else(|| pending_update().map(|pending| pending.version))
            .unwrap_or_default()
    }
}
