use crate::coordinator::AppCoordinator;
use crate::global_hotkey::Chord;
use crate::global_hotkey::registry::{Claim, Claims, GlobalShortcut, Registry};
use crate::global_hotkey::search::{HotKeyRole, HotKeys, WantedKeys};
use crate::global_hotkey::{KeyCodes, app_active_noted};

pub struct Driver<A: GlobalShortcut> {
    pub adapter: A,
    registry: Registry<A::Handle>,
    wanted: Option<WantedKeys>,
    follows_activation: bool,
}

impl<A: GlobalShortcut> Driver<A> {
    pub fn new(adapter: A, follows_activation: bool) -> Self {
        Driver {
            adapter,
            registry: Registry::default(),
            wanted: None,
            follows_activation,
        }
    }

    pub fn sync(&mut self, coordinator: &AppCoordinator, codes: &mut impl KeyCodes) {
        let keys = self.keys(coordinator, codes);
        let claims = self
            .registry
            .sync(&mut self.adapter, keys, coordinator.config.background);
        report(claims);
    }

    pub fn rebuild(&mut self, coordinator: &AppCoordinator, codes: &mut impl KeyCodes) {
        self.wanted = None;
        let keys = self.keys(coordinator, codes);
        let claims = self
            .registry
            .rebuild(&mut self.adapter, keys, coordinator.config.background);
        report(claims);
    }

    fn keys(&mut self, coordinator: &AppCoordinator, codes: &mut impl KeyCodes) -> HotKeys {
        let state = coordinator.store().snapshot();
        let active = self.follows_activation && app_active_noted();
        match &self.wanted {
            Some(wanted) if wanted.answers(&state, active) => wanted.keys,
            _ => {
                let keys = HotKeys::wanted(&state, active, codes);
                self.wanted = Some(WantedKeys::new(&state, active, keys));
                keys
            }
        }
    }

    pub fn revoked(&mut self, role: HotKeyRole, handle: A::Handle) {
        if let Some(chord) = self.registry.revoke(role, handle) {
            taken(role, chord);
        }
    }

    pub fn holds(&self, role: HotKeyRole, handle: A::Handle) -> bool {
        self.registry.holds(role, handle)
    }
}

pub fn report(claims: Claims) {
    for (role, chord, claim) in claims.into_iter().flatten() {
        match claim {
            Claim::Registered => {}
            Claim::HeldBack => log::info!(
                "global shortcut {}/{} not registered (background mode)",
                chord.key_code,
                chord.modifiers
            ),
            Claim::Taken => taken(role, chord),
        }
    }
}

pub fn taken(role: HotKeyRole, chord: Chord) {
    log::info!(
        "global shortcut {}/{} is taken",
        chord.key_code,
        chord.modifiers
    );
    if role == HotKeyRole::Search {
        ardia_telemetry::counts::count("little_ardia_search_shortcut_taken");
    }
}
