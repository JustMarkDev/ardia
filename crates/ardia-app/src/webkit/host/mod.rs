use crate::coordinator::AppCoordinator;

#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod platform;

struct Adapter;

pub(super) fn install() {
    ardia_webkit::host::install(&Adapter);
}

fn capture(coordinator: &AppCoordinator, profile: String, origin: String, id: u64) {
    coordinator.post(move |c| {
        c.load_webkit_answers(&profile, &origin, move |c| {
            c.webkit_capture_answers_loaded(id)
        })
    });
}
