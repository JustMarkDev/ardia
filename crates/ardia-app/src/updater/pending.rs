use super::{SHOWN_DEFAULTS_KEY, platform, updater_running};
use ardia_ui::host::{PendingUpdate, UpdateStage};
use std::cell::RefCell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InstallRequest {
    None,
    Pending(Option<u64>),
}

type PendingListener = Box<dyn Fn()>;

thread_local! {
    static PENDING: RefCell<Option<PendingUpdate>> = const { RefCell::new(None) };
    static ON_PENDING: RefCell<Option<PendingListener>> = const { RefCell::new(None) };
    pub(super) static SHOWN_COUNTED: RefCell<Option<String>> = const { RefCell::new(None) };
    static INSTALL_WHEN_READY: std::cell::Cell<InstallRequest> =
        const { std::cell::Cell::new(InstallRequest::None) };
}

pub fn install_when_ready() -> bool {
    INSTALL_WHEN_READY.with(|flag| flag.get() != InstallRequest::None)
}

pub fn set_install_when_ready(on: bool) {
    if on {
        set_install_when_ready_for(None);
    } else {
        clear_install_when_ready();
    }
}

pub fn set_install_when_ready_for(session: Option<u64>) {
    INSTALL_WHEN_READY.with(|flag| flag.set(InstallRequest::Pending(session)));
}

pub fn install_when_ready_for(session: Option<u64>) -> bool {
    INSTALL_WHEN_READY.with(|flag| flag.get() == InstallRequest::Pending(session))
}

pub fn transfer_install_when_ready(from: Option<u64>, to: Option<u64>) -> bool {
    INSTALL_WHEN_READY.with(|flag| {
        if flag.get() == InstallRequest::Pending(from) {
            flag.set(InstallRequest::Pending(to));
            true
        } else {
            false
        }
    })
}

pub fn clear_install_when_ready() {
    INSTALL_WHEN_READY.with(|flag| flag.set(InstallRequest::None));
}

pub fn clear_install_when_ready_for(session: Option<u64>) {
    INSTALL_WHEN_READY.with(|flag| {
        if flag.get() == InstallRequest::Pending(session) {
            flag.set(InstallRequest::None);
        }
    });
}

pub fn take_install_when_ready() -> bool {
    take_install_when_ready_for(None)
}

pub fn take_install_when_ready_for(session: Option<u64>) -> bool {
    INSTALL_WHEN_READY.with(|flag| {
        if flag.get() == InstallRequest::Pending(session) {
            flag.set(InstallRequest::None);
            true
        } else {
            false
        }
    })
}

pub fn pending_update() -> Option<PendingUpdate> {
    PENDING.with(|pending| pending.borrow().clone())
}

pub fn on_pending_change(listener: impl Fn() + 'static) {
    ON_PENDING.with(|slot| *slot.borrow_mut() = Some(Box::new(listener)));
}

pub fn newly_shown(last_counted: Option<&str>, after: Option<&PendingUpdate>) -> bool {
    after.is_some_and(|after| last_counted != Some(after.version.as_str()))
}

fn count_shown(next: Option<&PendingUpdate>) {
    let counted = SHOWN_COUNTED.with(|slot| slot.borrow().clone());
    let Some(next) = next.filter(|next| newly_shown(counted.as_deref(), Some(next))) else {
        return;
    };
    ardia_telemetry::counts::count("update_button_shown");
    SHOWN_COUNTED.with(|slot| *slot.borrow_mut() = Some(next.version.clone()));
    if updater_running() {
        platform::set_default_string(SHOWN_DEFAULTS_KEY, &next.version);
    }
}

pub fn notify_updates() {
    ON_PENDING.with(|slot| {
        if let Some(listener) = slot.borrow().as_ref() {
            listener();
        }
    });
}

fn same_stage_kind(a: &UpdateStage, b: &UpdateStage) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

pub fn set_pending(next: Option<PendingUpdate>) {
    let before = PENDING.with(|pending| pending.replace(next.clone()));
    if before == next {
        return;
    }
    count_shown(next.as_ref());
    let log_change = match (&before, &next) {
        (Some(prev), Some(curr)) => {
            prev.version != curr.version || !same_stage_kind(&prev.stage, &curr.stage)
        }
        _ => true,
    };
    if log_change {
        match &next {
            Some(update) => log::info!(
                "[updater] update {} is {}",
                update.version,
                match update.stage {
                    UpdateStage::Available => "available",
                    UpdateStage::Downloading { .. } => "downloading",
                    UpdateStage::Extracting { .. } => "extracting",
                    UpdateStage::Ready => "ready to install",
                }
            ),
            None => log::info!("[updater] no update is waiting"),
        }
    }
    notify_updates();
}
