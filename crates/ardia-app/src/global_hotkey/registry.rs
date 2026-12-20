use super::chord::{Chord, HotKeyRole, HotKeys};

pub trait GlobalShortcut {
    type Handle: Copy + PartialEq;

    fn register(&mut self, role: HotKeyRole, chord: Chord) -> Option<Self::Handle>;

    fn unregister(&mut self, role: HotKeyRole, handle: Self::Handle);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Claim {
    Registered,
    HeldBack,
    Taken,
}

pub type Claims = [Option<(HotKeyRole, Chord, Claim)>; 2];

#[derive(Clone, Copy, Debug)]
struct Slot<H> {
    registered: Option<(Chord, H)>,
    held_back: Option<Chord>,
    refused: Option<Chord>,
}

impl<H: Copy> Slot<H> {
    const fn empty() -> Self {
        Slot {
            registered: None,
            held_back: None,
            refused: None,
        }
    }

    fn current(&self) -> Option<Chord> {
        self.registered
            .map(|(chord, _)| chord)
            .or(self.held_back)
            .or(self.refused)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Registry<H> {
    slots: [Slot<H>; 2],
}

impl<H: Copy + PartialEq> Default for Registry<H> {
    fn default() -> Self {
        Registry {
            slots: [Slot::empty(), Slot::empty()],
        }
    }
}

impl<H: Copy + PartialEq> Registry<H> {
    fn slot(&mut self, role: HotKeyRole) -> &mut Slot<H> {
        &mut self.slots[role.index()]
    }

    pub fn registered(&self, role: HotKeyRole) -> Option<Chord> {
        self.slots[role.index()].registered.map(|(chord, _)| chord)
    }

    pub fn handle(&self, role: HotKeyRole) -> Option<H> {
        self.slots[role.index()]
            .registered
            .map(|(_, handle)| handle)
    }

    pub fn holds(&self, role: HotKeyRole, handle: H) -> bool {
        self.handle(role) == Some(handle)
    }

    pub fn sync<A: GlobalShortcut<Handle = H>>(
        &mut self,
        adapter: &mut A,
        keys: HotKeys,
        background: bool,
    ) -> Claims {
        for role in HotKeyRole::ALL {
            if self.slot(role).current() != role.chord(keys) {
                self.release(adapter, role);
            }
        }
        HotKeyRole::ALL.map(|role| {
            self.claim(adapter, role, role.chord(keys), background)
                .map(|(chord, claim)| (role, chord, claim))
        })
    }

    pub fn rebuild<A: GlobalShortcut<Handle = H>>(
        &mut self,
        adapter: &mut A,
        keys: HotKeys,
        background: bool,
    ) -> Claims {
        for role in HotKeyRole::ALL {
            self.release(adapter, role);
        }
        self.sync(adapter, keys, background)
    }

    pub fn revoke(&mut self, role: HotKeyRole, handle: H) -> Option<Chord> {
        let slot = self.slot(role);
        let (chord, live) = slot.registered?;
        if live != handle {
            return None;
        }
        slot.registered = None;
        slot.refused = Some(chord);
        Some(chord)
    }

    fn release<A: GlobalShortcut<Handle = H>>(&mut self, adapter: &mut A, role: HotKeyRole) {
        let slot = self.slot(role);
        if let Some((_, handle)) = slot.registered.take() {
            adapter.unregister(role, handle);
        }
        slot.held_back = None;
        slot.refused = None;
    }

    fn claim<A: GlobalShortcut<Handle = H>>(
        &mut self,
        adapter: &mut A,
        role: HotKeyRole,
        want: Option<Chord>,
        background: bool,
    ) -> Option<(Chord, Claim)> {
        if self.slot(role).current() == want {
            return None;
        }
        let chord = want?;
        if background {
            self.slot(role).held_back = Some(chord);
            return Some((chord, Claim::HeldBack));
        }
        match adapter.register(role, chord) {
            Some(handle) => {
                self.slot(role).registered = Some((chord, handle));
                Some((chord, Claim::Registered))
            }
            None => {
                self.slot(role).refused = Some(chord);
                Some((chord, Claim::Taken))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Presses {
    held: [bool; 2],
    released_at: [Option<u64>; 2],
}

impl Presses {
    pub fn pressed(&mut self, role: HotKeyRole, at: u64) -> bool {
        let i = role.index();
        let repeat = self.held[i] || self.released_at[i] == Some(at);
        self.held[i] = true;
        !repeat
    }

    pub fn released(&mut self, role: HotKeyRole, at: u64) {
        let i = role.index();
        self.held[i] = false;
        self.released_at[i] = Some(at);
    }

    pub fn forget(&mut self, role: HotKeyRole) {
        let i = role.index();
        self.held[i] = false;
        self.released_at[i] = None;
    }
}

#[cfg(any(test, kani))]
mod model {
    use super::{Chord, GlobalShortcut, HotKeyRole, HotKeys, Registry};

    pub const TICKETS: usize = if cfg!(kani) { 4 } else { 8 };

    #[derive(Clone, Copy)]
    pub struct Os {
        pub live: [Option<(HotKeyRole, Chord)>; TICKETS],
        pub next: usize,
        pub refuse: [bool; 2],
        pub calls: usize,
    }

    impl Os {
        pub fn new(refuse: [bool; 2]) -> Self {
            Os {
                live: [None; TICKETS],
                next: 0,
                refuse,
                calls: 0,
            }
        }

        pub fn live_count(&self) -> usize {
            self.live.iter().filter(|live| live.is_some()).count()
        }

        pub fn revoke(&mut self, registry: &mut Registry<usize>, role: HotKeyRole) {
            if let Some(handle) = registry.handle(role) {
                self.live[handle] = None;
                assert!(registry.revoke(role, handle).is_some());
                assert!(registry.revoke(role, handle).is_none());
            }
        }
    }

    impl GlobalShortcut for Os {
        type Handle = usize;

        fn register(&mut self, role: HotKeyRole, chord: Chord) -> Option<usize> {
            self.calls += 1;
            assert!(
                self.live
                    .iter()
                    .flatten()
                    .all(|(held, used)| *held != role && *used != chord),
                "a role or chord was registered twice"
            );
            if self.refuse[usize::from(chord.key_code != 0)] || self.next >= TICKETS {
                return None;
            }
            let ticket = self.next;
            self.next += 1;
            self.live[ticket] = Some((role, chord));
            Some(ticket)
        }

        fn unregister(&mut self, role: HotKeyRole, handle: usize) {
            self.calls += 1;
            assert!(
                self.live[handle].is_some_and(|(held, _)| held == role),
                "a registration was released twice or by the wrong role"
            );
            self.live[handle] = None;
        }
    }

    pub fn chord(key_code: u32) -> Chord {
        Chord {
            key_code,
            modifiers: super::super::chord::MOD_COMMAND,
        }
    }

    pub fn holds(registry: &Registry<usize>, os: &Os, keys: HotKeys) {
        let mut registered = 0;
        for role in HotKeyRole::ALL {
            if let Some(handle) = registry.handle(role) {
                registered += 1;
                assert!(os.live[handle].is_some_and(|(held, _)| held == role));
                assert_eq!(registry.registered(role), role.chord(keys));
            }
        }
        assert_eq!(os.live_count(), registered, "a registration leaked");
        if let (Some(little), Some(search)) = (
            registry.registered(HotKeyRole::Little),
            registry.registered(HotKeyRole::Search),
        ) {
            assert_ne!(little, search);
        }
    }
}

#[cfg(kani)]
mod proofs {
    use super::model::{Os, chord, holds};
    use super::{Claim, HotKeyRole, HotKeys, Presses, Registry};

    fn any_chord() -> Option<super::Chord> {
        let pick: u8 = kani::any();
        kani::assume(pick < 3);
        (pick > 0).then(|| chord(u32::from(pick - 1)))
    }

    #[kani::proof]
    #[kani::unwind(5)]
    fn registrations_never_leak_or_double_up() {
        let mut os = Os::new([kani::any(), kani::any()]);
        let mut registry = Registry::<usize>::default();
        for _ in 0..3 {
            if kani::any() {
                let role = if kani::any() {
                    HotKeyRole::Little
                } else {
                    HotKeyRole::Search
                };
                os.revoke(&mut registry, role);
                continue;
            }
            let keys = HotKeys::of(any_chord(), any_chord());
            let background: bool = kani::any();
            let claims = registry.sync(&mut os, keys, background);
            for (role, chord, claim) in claims.into_iter().flatten() {
                assert_eq!(Some(chord), role.chord(keys));
                assert!((claim == Claim::HeldBack) == background);
            }
            holds(&registry, &os, keys);
            let calls = os.calls;
            let again = registry.sync(&mut os, keys, background);
            assert!(again.iter().all(|claim| claim.is_none()));
            assert_eq!(os.calls, calls, "a repeated sync touched the OS");
        }
        registry.sync(&mut os, HotKeys::default(), false);
        assert_eq!(
            os.live_count(),
            0,
            "turning the shortcut off left one registered"
        );
    }

    #[kani::proof]
    #[kani::unwind(5)]
    fn a_held_key_fires_once_until_a_real_release() {
        let mut presses = Presses::default();
        let mut fired_since_release = false;
        for _ in 0..4 {
            let at: u64 = kani::any();
            kani::assume(at < 3);
            if kani::any() {
                let fired = presses.pressed(HotKeyRole::Little, at);
                assert!(!(fired && fired_since_release));
                fired_since_release |= fired;
            } else {
                presses.released(HotKeyRole::Little, at);
                let next: u64 = kani::any();
                kani::assume(next < 3 && next != at);
                let fired = presses.pressed(HotKeyRole::Little, next);
                assert!(fired);
                fired_since_release = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::model::{Os, chord, holds};
    use super::{Claim, GlobalShortcut, HotKeyRole, HotKeys, Presses, Registry};

    #[derive(Clone, Copy, Debug)]
    enum Step {
        Sync(HotKeys, bool),
        Revoke(HotKeyRole),
    }

    fn steps() -> Vec<Step> {
        let chords = [None, Some(chord(0)), Some(chord(1))];
        let mut steps = Vec::new();
        for little in chords {
            for search in chords {
                for background in [false, true] {
                    steps.push(Step::Sync(HotKeys::of(little, search), background));
                }
            }
        }
        steps.push(Step::Revoke(HotKeyRole::Little));
        steps.push(Step::Revoke(HotKeyRole::Search));
        steps
    }

    #[test]
    fn every_three_step_mix_of_chord_changes_toggles_and_revocations_stays_clean() {
        let steps = steps();
        let mut runs = 0;
        for refuse in [[false, false], [true, false], [false, true], [true, true]] {
            for a in &steps {
                for b in &steps {
                    for c in &steps {
                        let mut os = Os::new(refuse);
                        let mut registry = Registry::<usize>::default();
                        for step in [a, b, c] {
                            match *step {
                                Step::Revoke(role) => os.revoke(&mut registry, role),
                                Step::Sync(keys, background) => {
                                    registry.sync(&mut os, keys, background);
                                    holds(&registry, &os, keys);
                                    let calls = os.calls;
                                    let again = registry.sync(&mut os, keys, background);
                                    assert!(again.iter().all(Option::is_none), "{step:?}");
                                    assert_eq!(os.calls, calls, "{step:?} touched the OS twice");
                                }
                            }
                        }
                        registry.sync(&mut os, HotKeys::default(), false);
                        assert_eq!(os.live_count(), 0, "{a:?} {b:?} {c:?} leaked");
                        runs += 1;
                    }
                }
            }
        }
        assert_eq!(runs, 4 * 20 * 20 * 20);
    }

    #[test]
    fn a_disabled_then_reenabled_shortcut_registers_again() {
        let keys = HotKeys::of(Some(chord(0)), None);
        let mut os = Os::new([false, false]);
        let mut registry = Registry::<usize>::default();
        let first = registry.sync(&mut os, keys, false);
        assert_eq!(
            first[0],
            Some((HotKeyRole::Little, chord(0), Claim::Registered))
        );
        registry.sync(&mut os, HotKeys::default(), false);
        assert_eq!(os.live_count(), 0);
        let again = registry.sync(&mut os, keys, false);
        assert_eq!(
            again[0],
            Some((HotKeyRole::Little, chord(0), Claim::Registered))
        );
        assert_eq!(os.live_count(), 1);
    }

    #[test]
    fn a_keyboard_remap_registers_every_chord_again_and_retries_taken_ones() {
        let keys = HotKeys::of(Some(chord(0)), Some(chord(1)));
        let mut os = Os::new([false, true]);
        let mut registry = Registry::<usize>::default();
        registry.sync(&mut os, keys, false);
        let before = registry.handle(HotKeyRole::Little).expect("registered");
        assert_eq!(registry.registered(HotKeyRole::Search), None);
        os.refuse = [false, false];
        let claims = registry.rebuild(&mut os, keys, false);
        assert_eq!(
            claims,
            [
                Some((HotKeyRole::Little, chord(0), Claim::Registered)),
                Some((HotKeyRole::Search, chord(1), Claim::Registered))
            ]
        );
        assert_ne!(registry.handle(HotKeyRole::Little), Some(before));
        assert!(!registry.holds(HotKeyRole::Little, before));
        holds(&registry, &os, keys);
    }

    #[test]
    fn a_background_instance_holds_its_chords_back_until_it_leaves_background() {
        let keys = HotKeys::of(Some(chord(0)), Some(chord(1)));
        let mut os = Os::new([false, false]);
        let mut registry = Registry::<usize>::default();
        let held = registry.sync(&mut os, keys, true);
        assert!(
            held.iter()
                .flatten()
                .all(|(_, _, claim)| *claim == Claim::HeldBack)
        );
        assert_eq!(os.live_count(), 0);
        assert!(
            registry
                .sync(&mut os, keys, true)
                .iter()
                .all(Option::is_none)
        );
    }

    #[test]
    fn a_taken_chord_is_tried_again_only_after_the_wanted_chord_changes() {
        let keys = HotKeys::of(Some(chord(1)), Some(chord(0)));
        let mut os = Os::new([true, true]);
        let mut registry = Registry::<usize>::default();
        let claims = registry.sync(&mut os, keys, false);
        assert!(
            claims
                .iter()
                .flatten()
                .all(|(_, _, claim)| *claim == Claim::Taken)
        );
        let calls = os.calls;
        assert_eq!(registry.sync(&mut os, keys, false), [None, None]);
        assert_eq!(os.calls, calls, "a taken chord isn't retried on every sync");
        registry.sync(&mut os, HotKeys::default(), false);
        os.refuse = [false, false];
        let retried = registry.sync(&mut os, keys, false);
        assert_eq!(
            retried,
            [
                Some((HotKeyRole::Little, chord(1), Claim::Registered)),
                Some((HotKeyRole::Search, chord(0), Claim::Registered))
            ]
        );
    }

    #[test]
    fn a_stale_press_from_an_older_registration_is_not_held() {
        let mut os = Os::new([false, false]);
        let mut registry = Registry::<usize>::default();
        registry.sync(&mut os, HotKeys::of(Some(chord(0)), None), false);
        let old = registry.handle(HotKeyRole::Little).expect("registered");
        registry.sync(&mut os, HotKeys::of(Some(chord(1)), None), false);
        assert!(!registry.holds(HotKeyRole::Little, old));
        assert!(registry.revoke(HotKeyRole::Little, old).is_none());
        let new = registry.handle(HotKeyRole::Little).expect("registered");
        assert!(registry.holds(HotKeyRole::Little, new));
        os.unregister(HotKeyRole::Little, new);
        assert_eq!(registry.revoke(HotKeyRole::Little, new), Some(chord(1)));
        assert!(
            registry
                .sync(&mut os, HotKeys::of(Some(chord(1)), None), false)
                .iter()
                .all(Option::is_none),
            "a revoked chord waits for a new one instead of prompting again"
        );
    }

    #[test]
    fn autorepeat_fires_once_per_real_press() {
        let mut presses = Presses::default();
        assert!(presses.pressed(HotKeyRole::Little, 10));
        assert!(!presses.pressed(HotKeyRole::Little, 11));
        presses.released(HotKeyRole::Little, 12);
        assert!(!presses.pressed(HotKeyRole::Little, 12));
        presses.released(HotKeyRole::Little, 20);
        assert!(presses.pressed(HotKeyRole::Little, 25));
        assert!(presses.pressed(HotKeyRole::Search, 25));
        presses.forget(HotKeyRole::Little);
        assert!(presses.pressed(HotKeyRole::Little, 26));
    }
}
