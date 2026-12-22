pub struct OnboardingRecord {
    pub completed: bool,
    pub step: Option<String>,
}

pub mod host {
    pub use crate::updater_types::UpdateChannel;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum UtilityWindowKind {
        Intro,
        Onboarding,
    }
}

pub mod keybindings {
    pub const MOUSE_MODIFIER_FLAGS: [(&str, u64); 4] = [
        ("shift", 1 << 17),
        ("control", 1 << 18),
        ("option", 1 << 19),
        ("command", 1 << 20),
    ];
}

pub(crate) mod peek_links {
    use std::time::Instant;

    pub const KEY_SHIFT: u8 = 1;
    pub const KEY_OPTION: u8 = 1 << 1;
    pub const KEY_COMMAND: u8 = 1 << 2;
    pub const KEY_CONTROL: u8 = 1 << 3;

    pub fn note_mouse_down() {}

    pub fn note_mouse_up(_: u8, _: Instant) {}
}

pub(crate) mod link_clicks {
    pub fn note_input(_: std::time::Instant) {}
}

pub(crate) mod mouse_gestures {
    pub fn cancel() {}
}

pub(crate) mod mouse_shortcuts {
    pub fn focus_lost() {}
}

pub(crate) mod net {
    pub trait Transport: Send + Sync {}
}

pub(crate) mod windows_updates {
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Failure {
        Checksum,
    }
}

pub(crate) mod desktop_update_worker {
    use crate::host::UpdateChannel;
    use std::marker::PhantomData;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum WorkerActivity {
        #[default]
        Idle,
        Checking,
        Installing,
    }

    pub struct UpdateWorker<R>(PhantomData<fn() -> R>);

    impl<R> Clone for UpdateWorker<R> {
        fn clone(&self) -> Self {
            Self(PhantomData)
        }
    }

    impl<R> Default for UpdateWorker<R> {
        fn default() -> Self {
            Self(PhantomData)
        }
    }

    impl<R> UpdateWorker<R> {
        pub fn busy(&self) -> bool {
            unreachable!()
        }

        pub fn active_session(&self) -> Option<u64> {
            unreachable!()
        }

        pub fn current_session(&self) -> u64 {
            unreachable!()
        }

        pub fn ready(&self, _: UpdateChannel) -> Option<R> {
            unreachable!()
        }

        pub fn forget_ready(&self, _: impl FnOnce(UpdateChannel, &R) -> bool) {
            unreachable!()
        }

        pub fn begin<V>(
            &self,
            _: &'static str,
            _: &'static str,
            _: impl FnOnce() -> V + Send + 'static,
            _: impl FnOnce(&V, &mut Option<(UpdateChannel, R)>) + Send + 'static,
            _: impl FnOnce(u64, V) + Send + 'static,
        ) -> Option<u64> {
            unreachable!()
        }
    }
}
