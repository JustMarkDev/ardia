use calloop::{EventIterator, EventSource, Poll, PostAction, Readiness, Token, TokenFactory};

pub(crate) struct MainLoopPhases;

impl EventSource for MainLoopPhases {
    type Event = ();
    type Metadata = ();
    type Ret = ();
    type Error = std::io::Error;

    const NEEDS_EXTRA_LIFECYCLE_EVENTS: bool = true;

    fn process_events<F>(&mut self, _: Readiness, _: Token, _: F) -> Result<PostAction, Self::Error>
    where
        F: FnMut((), &mut ()),
    {
        Ok(PostAction::Continue)
    }

    fn register(&mut self, _: &mut Poll, _: &mut TokenFactory) -> calloop::Result<()> {
        Ok(())
    }

    fn reregister(&mut self, _: &mut Poll, _: &mut TokenFactory) -> calloop::Result<()> {
        Ok(())
    }

    fn unregister(&mut self, _: &mut Poll) -> calloop::Result<()> {
        Ok(())
    }

    fn before_sleep(&mut self) -> calloop::Result<Option<(Readiness, Token)>> {
        gpui::main_loop::main_loop_waiting();
        Ok(None)
    }

    fn before_handle_events(&mut self, _: EventIterator<'_>) {
        gpui::main_loop::main_loop_woke();
    }
}

#[cfg(test)]
pub(crate) mod observed {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Mutex, MutexGuard, Once, PoisonError};

    use gpui::main_loop::{MainLoopObserver, observe_main_loop};

    static WOKE: AtomicU32 = AtomicU32::new(0);
    static WAITING: AtomicU32 = AtomicU32::new(0);
    static SERIAL: Mutex<()> = Mutex::new(());
    static INSTALL: Once = Once::new();

    pub(crate) struct Turns {
        _serial: MutexGuard<'static, ()>,
        woke: u32,
        waiting: u32,
    }

    impl Turns {
        pub(crate) fn since(&self) -> (u32, u32) {
            (
                WOKE.load(Ordering::SeqCst) - self.woke,
                WAITING.load(Ordering::SeqCst) - self.waiting,
            )
        }
    }

    pub(crate) fn watch() -> Turns {
        INSTALL.call_once(|| {
            assert!(observe_main_loop(MainLoopObserver {
                woke: || {
                    WOKE.fetch_add(1, Ordering::SeqCst);
                },
                waiting: || {
                    WAITING.fetch_add(1, Ordering::SeqCst);
                },
            }));
        });
        let serial = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
        Turns {
            _serial: serial,
            woke: WOKE.load(Ordering::SeqCst),
            waiting: WAITING.load(Ordering::SeqCst),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use calloop::EventLoop;

    use super::*;

    #[test]
    fn each_dispatch_reports_waiting_before_the_poll_and_woke_after_it() {
        let turns = observed::watch();
        let mut event_loop = EventLoop::<()>::try_new().expect("event loop");
        event_loop
            .handle()
            .insert_source(MainLoopPhases, |_, _, _| {})
            .expect("main loop phases");
        event_loop
            .dispatch(Some(Duration::ZERO), &mut ())
            .expect("dispatch");
        assert_eq!(turns.since(), (1, 1));
        for _ in 0..2 {
            event_loop
                .dispatch(Some(Duration::ZERO), &mut ())
                .expect("dispatch");
        }
        assert_eq!(turns.since(), (3, 3));
    }
}
