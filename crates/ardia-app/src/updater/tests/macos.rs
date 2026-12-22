use crate::updater::SwitchEvent as E;
use crate::updater::platform::driver;
use crate::updater::staging::INSTALLING;
use crate::updater::tests::{CleanState, NIGHTLY, STABLE, phase, reset, stage};
use crate::updater::*;
use ardia_ui::host::SwitchPhase as P;

#[test]
fn the_updaters_tests_cant_reach_this_macs_own_preferences() {
    assert!(crate::updater::platform::defaults().is_none());
}

#[test]
fn quiet_driver_streams_progress_and_installs_ready_reply_without_sparkle_modal() {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{AnyThread, DefinedClass, msg_send};

    reset();
    let _clean = CleanState;
    NOTED.with(|noted| noted.borrow_mut().clear());
    CHANNEL.with(|channel| channel.set(STABLE));

    let dummy_standard: Retained<AnyObject> =
        unsafe { Retained::cast_unchecked(msg_send![NSObject::alloc(), init]) };
    let driver = driver::QuietDriver::new(dummy_standard);

    let cancel = block2::RcBlock::new(|| {});
    unsafe {
        let _: () = msg_send![&*driver, showUserInitiatedUpdateCheckWithCancellation: &*cancel];
    }
    assert!(NOTED.with(|noted| noted.borrow().contains(&E::ManualStarted(STABLE))));

    *driver.ivars().shown_version.borrow_mut() = Some("0.2.53".into());
    *driver.ivars().shown_build.borrow_mut() = Some("9999".into());
    unsafe {
        let _: () = msg_send![&*driver, showDownloadInitiatedWithCancellation: &*cancel];
        let _: () = msg_send![&*driver, showDownloadDidReceiveExpectedContentLength: 10_000_000u64];
        let _: () = msg_send![&*driver, showDownloadDidReceiveDataOfLength: 4_200_000u64];
    }
    assert_eq!(
        pending_update(),
        Some(PendingUpdate::downloading(
            "0.2.53",
            4_200_000,
            Some(10_000_000)
        ))
    );

    unsafe {
        let _: () = msg_send![&*driver, showDownloadDidStartExtractingUpdate];
    }
    assert_eq!(
        pending_update(),
        Some(PendingUpdate::extracting("0.2.53", None))
    );
    unsafe {
        let _: () = msg_send![&*driver, showExtractionReceivedProgress: 0.65f64];
    }
    assert_eq!(
        pending_update(),
        Some(PendingUpdate::extracting("0.2.53", Some(0.65)))
    );

    let choice = std::sync::Arc::new(std::sync::atomic::AtomicIsize::new(-1));
    let chosen = choice.clone();
    let reply = block2::RcBlock::new(move |answer: isize| {
        chosen.store(answer, std::sync::atomic::Ordering::SeqCst);
    });
    unsafe {
        let _: () = msg_send![&*driver, showReadyToInstallAndRelaunch: &*reply];
    }
    assert_eq!(pending_update(), Some(PendingUpdate::ready("0.2.53")));
    assert!(driver.ivars().ready_reply.borrow().is_some());
    assert_eq!(choice.load(std::sync::atomic::Ordering::SeqCst), -1);

    let ready = driver
        .ivars()
        .ready_reply
        .borrow_mut()
        .take()
        .expect("ready reply held");
    ready.reply.call(platform::CHOICE_INSTALL);
    assert_eq!(
        choice.load(std::sync::atomic::Ordering::SeqCst),
        platform::CHOICE_INSTALL
    );

    set_pending(Some(PendingUpdate::downloading("0.2.53", 50, Some(100))));
    unsafe {
        let _: () = msg_send![&*driver, dismissUpdateInstallation];
    }
    assert_eq!(pending_update(), None);
    NOTED.with(|noted| noted.borrow_mut().clear());
}

#[test]
fn clicking_update_while_downloading_arms_auto_install_on_ready() {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{AnyThread, DefinedClass, msg_send};

    reset();
    let _clean = CleanState;
    NOTED.with(|noted| noted.borrow_mut().clear());
    CHANNEL.with(|channel| channel.set(STABLE));

    let dummy_standard: Retained<AnyObject> =
        unsafe { Retained::cast_unchecked(msg_send![NSObject::alloc(), init]) };
    let driver = driver::QuietDriver::new(dummy_standard);

    *driver.ivars().shown_version.borrow_mut() = Some("0.2.53".into());
    set_pending(Some(PendingUpdate::downloading("0.2.53", 42, Some(100))));
    let mut updater = Updater::new(true, false);
    updater.install_now();
    assert!(install_when_ready());

    let choice = std::sync::Arc::new(std::sync::atomic::AtomicIsize::new(-1));
    let chosen = choice.clone();
    let reply = block2::RcBlock::new(move |answer: isize| {
        chosen.store(answer, std::sync::atomic::Ordering::SeqCst);
    });
    unsafe {
        let _: () = msg_send![&*driver, showReadyToInstallAndRelaunch: &*reply];
    }
    assert!(!install_when_ready());
    assert!(driver.ivars().ready_reply.borrow().is_none());
    assert_eq!(
        choice.load(std::sync::atomic::Ordering::SeqCst),
        platform::CHOICE_INSTALL
    );
    assert_eq!(pending_update(), Some(PendingUpdate::ready("0.2.53")));

    set_install_when_ready(true);
    unsafe {
        let _: () = msg_send![&*driver, dismissUpdateInstallation];
    }
    assert!(!install_when_ready());
    NOTED.with(|noted| noted.borrow_mut().clear());
}

#[test]
fn obsolete_channel_ready_reply_and_progress_are_rejected_while_compatible_stays() {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{AnyThread, DefinedClass, msg_send};

    reset();
    let _clean = CleanState;
    NOTED.with(|noted| noted.borrow_mut().clear());

    let dummy_standard: Retained<AnyObject> =
        unsafe { Retained::cast_unchecked(msg_send![NSObject::alloc(), init]) };
    let driver = driver::QuietDriver::new(dummy_standard);

    CHANNEL.with(|channel| channel.set(NIGHTLY));
    *driver.ivars().shown_build.borrow_mut() = Some("9001".into());
    *driver.ivars().shown_version.borrow_mut() = Some("0.2.53 Nightly 1".into());
    *driver.ivars().shown_channel.borrow_mut() = Some("nightly".into());
    unsafe {
        let _: () = msg_send![&*driver, showDownloadDidStartExtractingUpdate];
        let _: () = msg_send![&*driver, showExtractionReceivedProgress: 0.4f64];
    }
    assert_eq!(
        pending_update(),
        Some(PendingUpdate::extracting("0.2.53 Nightly 1", Some(0.4)))
    );

    CHANNEL.with(|channel| channel.set(STABLE));
    driver.dismiss_for_channel_switch(STABLE);
    assert_eq!(pending_update(), None);
    unsafe {
        let _: () = msg_send![&*driver, showExtractionReceivedProgress: 0.8f64];
    }
    assert_eq!(pending_update(), None);

    let choice = std::sync::Arc::new(std::sync::atomic::AtomicIsize::new(-1));
    let chosen = choice.clone();
    let reply = block2::RcBlock::new(move |answer: isize| {
        chosen.store(answer, std::sync::atomic::Ordering::SeqCst);
    });
    set_install_when_ready(true);
    unsafe {
        let _: () = msg_send![&*driver, showReadyToInstallAndRelaunch: &*reply];
    }
    assert_eq!(
        choice.load(std::sync::atomic::Ordering::SeqCst),
        platform::CHOICE_SKIP
    );
    assert!(!install_when_ready());
    assert!(driver.ivars().ready_reply.borrow().is_none());
    assert_eq!(pending_update(), None);

    driver.ivars().superseded.set(false);
    let choice_idle = std::sync::Arc::new(std::sync::atomic::AtomicIsize::new(-1));
    let chosen_idle = choice_idle.clone();
    let reply_idle = block2::RcBlock::new(move |answer: isize| {
        chosen_idle.store(answer, std::sync::atomic::Ordering::SeqCst);
    });
    unsafe {
        let _: () = msg_send![&*driver, showReadyToInstallAndRelaunch: &*reply_idle];
    }
    assert_eq!(
        choice_idle.load(std::sync::atomic::Ordering::SeqCst),
        platform::CHOICE_SKIP
    );
    assert!(driver.ivars().ready_reply.borrow().is_none());
    assert_eq!(pending_update(), None);

    unsafe {
        let _: () = msg_send![&*driver, dismissUpdateInstallation];
    }
    CHANNEL.with(|channel| channel.set(STABLE));
    *driver.ivars().shown_build.borrow_mut() = Some("9002".into());
    *driver.ivars().shown_version.borrow_mut() = Some("0.2.53".into());
    *driver.ivars().shown_channel.borrow_mut() = None;
    unsafe {
        let _: () = msg_send![&*driver, showDownloadDidStartExtractingUpdate];
        let _: () = msg_send![&*driver, showExtractionReceivedProgress: 0.3f64];
    }
    CHANNEL.with(|channel| channel.set(NIGHTLY));
    driver.dismiss_for_channel_switch(NIGHTLY);
    assert_eq!(
        pending_update(),
        Some(PendingUpdate::extracting("0.2.53", Some(0.3)))
    );
    unsafe {
        let _: () = msg_send![&*driver, showExtractionReceivedProgress: 0.7f64];
    }
    assert_eq!(
        pending_update(),
        Some(PendingUpdate::extracting("0.2.53", Some(0.7)))
    );
    let choice2 = std::sync::Arc::new(std::sync::atomic::AtomicIsize::new(-1));
    let chosen2 = choice2.clone();
    let reply2 = block2::RcBlock::new(move |answer: isize| {
        chosen2.store(answer, std::sync::atomic::Ordering::SeqCst);
    });
    unsafe {
        let _: () = msg_send![&*driver, showReadyToInstallAndRelaunch: &*reply2];
    }
    assert!(driver.ivars().ready_reply.borrow().is_some());
    assert_eq!(choice2.load(std::sync::atomic::Ordering::SeqCst), -1);
    assert_eq!(pending_update(), Some(PendingUpdate::ready("0.2.53")));
    NOTED.with(|noted| noted.borrow_mut().clear());
}

#[test]
fn termination_retry_is_retained_and_failed_install_clears_orphan_ready() {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool, NSObject};
    use objc2::{AnyThread, DefinedClass, msg_send};

    reset();
    let _clean = CleanState;
    NOTED.with(|noted| noted.borrow_mut().clear());
    CHANNEL.with(|channel| channel.set(STABLE));

    let dummy_standard: Retained<AnyObject> =
        unsafe { Retained::cast_unchecked(msg_send![NSObject::alloc(), init]) };
    let driver = driver::QuietDriver::new(dummy_standard);
    *driver.ivars().shown_build.borrow_mut() = Some("9100".into());
    *driver.ivars().shown_version.borrow_mut() = Some("0.2.53".into());

    let retried = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = retried.clone();
    let retry = block2::RcBlock::new(move || {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    unsafe {
        let _: () = msg_send![
            &*driver,
            showInstallingUpdateWithApplicationTerminated: Bool::NO,
            retryTerminatingApplication: &*retry
        ];
    }
    assert!(driver.has_ready_or_retry());
    assert_eq!(pending_update(), Some(PendingUpdate::ready("0.2.53")));
    assert!(driver.retry_termination());
    assert_eq!(retried.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(!driver.has_ready_or_retry());
    assert!(!driver.retry_termination());

    unsafe {
        let _: () = msg_send![
            &*driver,
            showInstallingUpdateWithApplicationTerminated: Bool::NO,
            retryTerminatingApplication: &*retry
        ];
        let _: () = msg_send![
            &*driver,
            showInstallingUpdateWithApplicationTerminated: Bool::YES,
            retryTerminatingApplication: &*retry
        ];
    }
    assert!(!driver.has_ready_or_retry());

    let mut up = Updater::new(true, true);
    set_pending(Some(PendingUpdate::ready("0.2.53")));
    up.switch.handle(E::Ready {
        channel: STABLE,
        version: Some("0.2.53".into()),
    });
    assert!(up.state().switch_check.is_none());
    INSTALLING.with(|slot| *slot.borrow_mut() = Some("9100".into()));
    up.cycle_finished(true, None);
    assert_eq!(pending_update(), None);
    assert_eq!(phase(&up.switch), None);

    stage("9200", "0.2.54", None);
    set_pending(Some(PendingUpdate::ready("0.2.54")));
    up.switch.handle(E::Ready {
        channel: STABLE,
        version: Some("0.2.54".into()),
    });
    assert_eq!(up.state().switch_check.map(|r| r.phase), Some(P::Ready));
    INSTALLING.with(|slot| *slot.borrow_mut() = Some("9100".into()));
    up.cycle_finished(true, None);
    assert_eq!(pending_update(), Some(PendingUpdate::ready("0.2.54")));
    assert_eq!(phase(&up.switch), Some(P::Ready));
    NOTED.with(|noted| noted.borrow_mut().clear());
}

#[test]
fn cancelling_pending_install_answers_sparkle_reply_once_with_skip() {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{AnyThread, DefinedClass, msg_send};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};

    reset();
    let _clean = CleanState;
    NOTED.with(|noted| noted.borrow_mut().clear());

    let dummy_standard: Retained<AnyObject> =
        unsafe { Retained::cast_unchecked(msg_send![NSObject::alloc(), init]) };
    let driver = driver::QuietDriver::new(dummy_standard);

    let make_reply = || {
        let choice = Arc::new(AtomicIsize::new(-1));
        let calls = Arc::new(AtomicUsize::new(0));
        let c = choice.clone();
        let n = calls.clone();
        let block = block2::RcBlock::new(move |answer: isize| {
            c.store(answer, Ordering::SeqCst);
            n.fetch_add(1, Ordering::SeqCst);
        });
        (choice, calls, block)
    };

    CHANNEL.with(|channel| channel.set(NIGHTLY));
    *driver.ivars().shown_build.borrow_mut() = Some("9501".into());
    *driver.ivars().shown_version.borrow_mut() = Some("0.2.54 Nightly 1".into());
    *driver.ivars().shown_channel.borrow_mut() = Some("nightly".into());
    set_pending(Some(PendingUpdate::ready("0.2.54 Nightly 1")));

    let (choice1, calls1, block1) = make_reply();
    let reply1 = driver::SendChoiceReply(block1);
    driver
        .ivars()
        .pending_install
        .replace(Some(crate::update_prewarm::hold_for_test(move |outcome| {
            reply1.answer_install(outcome);
        })));
    CHANNEL.with(|channel| channel.set(STABLE));
    driver.dismiss_for_channel_switch(STABLE);
    assert_eq!(choice1.load(Ordering::SeqCst), platform::CHOICE_SKIP);
    assert_eq!(calls1.load(Ordering::SeqCst), 1);
    assert_eq!(pending_update(), None);

    let (choice2, calls2, block2) = make_reply();
    let reply2 = driver::SendChoiceReply(block2);
    driver
        .ivars()
        .pending_install
        .replace(Some(crate::update_prewarm::hold_for_test(move |outcome| {
            reply2.answer_install(outcome);
        })));
    let (ready_choice, ready_calls, ready_block) = make_reply();
    *driver.ivars().ready_reply.borrow_mut() = Some(driver::ReadyReply {
        build: "9502".into(),
        channel: Some("nightly".into()),
        reply: driver::SendChoiceReply(ready_block),
    });
    driver.dismiss_for_channel_switch(STABLE);
    assert_eq!(choice2.load(Ordering::SeqCst), platform::CHOICE_SKIP);
    assert_eq!(calls2.load(Ordering::SeqCst), 1);
    assert_eq!(ready_choice.load(Ordering::SeqCst), platform::CHOICE_SKIP);
    assert_eq!(ready_calls.load(Ordering::SeqCst), 1);

    let (choice3, calls3, block3) = make_reply();
    let reply3 = driver::SendChoiceReply(block3);
    driver
        .ivars()
        .pending_install
        .replace(Some(crate::update_prewarm::hold_for_test(move |outcome| {
            reply3.answer_install(outcome);
        })));
    let (incoming_choice, incoming_calls, incoming_block) = make_reply();
    unsafe {
        let _: () = msg_send![&*driver, showReadyToInstallAndRelaunch: &*incoming_block];
    }
    assert_eq!(choice3.load(Ordering::SeqCst), platform::CHOICE_SKIP);
    assert_eq!(calls3.load(Ordering::SeqCst), 1);
    assert_eq!(
        incoming_choice.load(Ordering::SeqCst),
        platform::CHOICE_SKIP
    );
    assert_eq!(incoming_calls.load(Ordering::SeqCst), 1);

    let (dismissed_choice, dismissed_calls, dismissed_block) = make_reply();
    let dismissed_reply = driver::SendChoiceReply(dismissed_block);
    driver
        .ivars()
        .pending_install
        .replace(Some(crate::update_prewarm::hold_for_test(move |outcome| {
            dismissed_reply.answer_install(outcome);
        })));
    unsafe {
        let _: () = msg_send![&*driver, dismissUpdateInstallation];
    }
    assert_eq!(dismissed_choice.load(Ordering::SeqCst), -1);
    assert_eq!(dismissed_calls.load(Ordering::SeqCst), 0);
    NOTED.with(|noted| noted.borrow_mut().clear());
}

#[test]
fn incompatible_channel_switch_clears_termination_retry_and_blocks_focus_republish() {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool, NSObject};
    use objc2::{AnyThread, DefinedClass, msg_send};

    reset();
    let _clean = CleanState;
    NOTED.with(|noted| noted.borrow_mut().clear());
    CHANNEL.with(|channel| channel.set(NIGHTLY));

    let dummy_standard: Retained<AnyObject> =
        unsafe { Retained::cast_unchecked(msg_send![NSObject::alloc(), init]) };
    let driver = driver::QuietDriver::new(dummy_standard);
    *driver.ivars().shown_build.borrow_mut() = Some("9601".into());
    *driver.ivars().shown_version.borrow_mut() = Some("0.2.55 Nightly 1".into());
    *driver.ivars().shown_channel.borrow_mut() = Some("nightly".into());

    let retried = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = retried.clone();
    let retry = block2::RcBlock::new(move || {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    unsafe {
        let _: () = msg_send![
            &*driver,
            showInstallingUpdateWithApplicationTerminated: Bool::NO,
            retryTerminatingApplication: &*retry
        ];
    }
    assert!(driver.has_ready_or_retry());
    assert_eq!(
        pending_update(),
        Some(PendingUpdate::ready("0.2.55 Nightly 1"))
    );

    CHANNEL.with(|channel| channel.set(STABLE));
    driver.dismiss_for_channel_switch(STABLE);
    assert!(!driver.has_ready_or_retry());
    assert_eq!(pending_update(), None);

    unsafe {
        let _: () = msg_send![&*driver, showUpdateInFocus];
    }
    assert_eq!(pending_update(), None);
    assert!(!driver.has_ready_or_retry());
    assert!(!driver.retry_termination());
    assert_eq!(retried.load(std::sync::atomic::Ordering::SeqCst), 0);

    *driver.ivars().shown_channel.borrow_mut() = None;
    *driver.ivars().shown_version.borrow_mut() = Some("0.2.55".into());
    driver.ivars().superseded.set(false);
    unsafe {
        let _: () = msg_send![
            &*driver,
            showInstallingUpdateWithApplicationTerminated: Bool::NO,
            retryTerminatingApplication: &*retry
        ];
    }
    CHANNEL.with(|channel| channel.set(NIGHTLY));
    driver.dismiss_for_channel_switch(NIGHTLY);
    assert!(driver.has_ready_or_retry());
    assert!(driver.retry_termination());
    assert_eq!(retried.load(std::sync::atomic::Ordering::SeqCst), 1);
    NOTED.with(|noted| noted.borrow_mut().clear());
}
