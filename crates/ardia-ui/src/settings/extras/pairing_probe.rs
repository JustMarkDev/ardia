use std::cell::RefCell;
use std::time::{Duration, Instant};

use gpui::Context;

use crate::sidebar::motion_clock;

const PAIRING_CACHE_WINDOW: Duration = Duration::from_secs(30);

struct PairingProbe {
    value: Option<bool>,
    checked_at: Option<Instant>,
    probing: bool,
}

thread_local! {
    static PAIRING_PROBE: RefCell<PairingProbe> = const {
        RefCell::new(PairingProbe {
            value: None,
            checked_at: None,
            probing: false,
        })
    };
}

pub(super) fn cached_password_app_needs_pairing() -> bool {
    PAIRING_PROBE.with(|cell| cell.borrow().value.unwrap_or(false))
}

pub(crate) fn ensure_pairing_probe(
    view: &crate::settings::SettingsWindowView,
    cx: &mut Context<crate::settings::SettingsWindowView>,
) {
    if let Some(crate::settings::subpages::Detail::Extension(extension_id)) =
        view.sub.detail.as_ref()
        && super::ONE_PASSWORD_EXTENSIONS.contains(&extension_id.as_str())
    {
        ensure_password_app_pairing_probe(cx, super::password_app_needs_pairing);
    }
}

pub(super) fn ensure_password_app_pairing_probe<V: 'static>(
    cx: &mut Context<V>,
    probe_fn: fn() -> bool,
) {
    let now = motion_clock::now();
    let start_probe = PAIRING_PROBE.with(|cell| {
        let mut probe = cell.borrow_mut();
        let fresh = probe
            .checked_at
            .is_some_and(|at| now.saturating_duration_since(at) < PAIRING_CACHE_WINDOW);
        if fresh || probe.probing {
            return false;
        }
        probe.probing = true;
        true
    });
    if !start_probe {
        return;
    }
    let task = cx.background_executor().spawn(async move { probe_fn() });
    cx.spawn(async move |view, cx| {
        let result = task.await;
        let finished_at = motion_clock::now();
        cx.update(|cx| {
            PAIRING_PROBE.with(|cell| {
                let mut probe = cell.borrow_mut();
                probe.value = Some(result);
                probe.checked_at = Some(finished_at);
                probe.probing = false;
            });
            let _ = view.update(cx, |_, cx| cx.notify());
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{AppContext as _, TestAppContext};

    use super::*;

    struct ProbeHost;

    fn reset_probe() {
        PAIRING_PROBE.with(|cell| {
            *cell.borrow_mut() = PairingProbe {
                value: None,
                checked_at: None,
                probing: false,
            };
        });
    }

    #[gpui::test]
    fn pairing_probe_notifies_view_when_background_probe_completes(cx: &mut TestAppContext) {
        reset_probe();
        let notified = Rc::new(Cell::new(0usize));
        let host = cx.new(|_| ProbeHost);
        let hit = Rc::clone(&notified);
        cx.update(|cx| {
            cx.observe(&host, move |_, _| {
                hit.set(hit.get() + 1);
            })
            .detach();
        });
        let initial = host.update(cx, |_, cx| {
            ensure_password_app_pairing_probe(cx, || true);
            cached_password_app_needs_pairing()
        });
        assert!(!initial);
        cx.run_until_parked();
        assert_eq!(notified.get(), 1);
        assert!(cached_password_app_needs_pairing());
        reset_probe();
    }
}
