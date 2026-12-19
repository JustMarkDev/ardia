use std::time::{Duration, Instant};

use ardia_engine::{EngineProfileId, Rect, WindowCommand};
use ardia_ui::sidebar::pager;

use super::{
    AppCoordinator, HiddenReservation, Purpose,
    admission::{self, Admission},
};

impl AppCoordinator {
    pub(crate) async fn reserve_hidden(
        &self,
        profile: EngineProfileId,
        purpose: Purpose,
        frame: Rect,
        deadline: Instant,
        validate: impl Fn() -> Result<(), String>,
    ) -> Result<HiddenReservation, String> {
        let clock = self.clock();
        let mut was_swiping = false;
        loop {
            let now = clock.now();
            if now >= deadline {
                return Err("the call timed out".into());
            }
            if self.is_shutting_down() {
                return Err("profile gone".into());
            }
            validate()?;
            let swiping = self.store().snapshot().windows.keys().any(|window| {
                let id = window.as_str();
                admission::swipe_active(
                    pager::settling(id),
                    || {
                        pager::pager_position(id, now);
                    },
                    || pager::active(id),
                )
            });
            let defer = admission::defer_creation(&mut was_swiping, swiping);
            let next = self.hidden(|book| {
                let existing = book.usable(profile, purpose);
                let next = admission::admit(&mut book.creating, profile, existing, defer);
                if let Admission::Reuse(window) = next {
                    book.reserve(window);
                }
                next
            });
            match next {
                Admission::Reuse(window) => {
                    return Ok(HiddenReservation {
                        coordinator: self.weak(),
                        window,
                    });
                }
                Admission::Create => {
                    let result = self.create_hidden_window(profile, purpose, frame);
                    self.hidden(|book| book.creating = None);
                    let reservation = result?;
                    if self.is_shutting_down() {
                        return Err("profile gone".into());
                    }
                    validate()?;
                    return Ok(reservation);
                }
                Admission::Wait => {
                    clock
                        .sleep_until(
                            "ardia-hidden-window",
                            deadline.min(now + Duration::from_millis(32)),
                        )
                        .await
                        .map_err(|_| "hidden window timer stopped".to_owned())?;
                }
            }
        }
    }

    fn create_hidden_window(
        &self,
        profile: EngineProfileId,
        purpose: Purpose,
        frame: Rect,
    ) -> Result<HiddenReservation, String> {
        let engine = self.engine().ok_or("unavailable")?;
        let window = engine
            .create_window(frame)
            .map_err(|problem| problem.to_string())?;
        self.hidden(|book| {
            book.add(window, profile, purpose);
            book.reserve(window)
        });
        let reservation = HiddenReservation {
            coordinator: self.weak(),
            window,
        };
        let configure = engine
            .window_command(window, WindowCommand::SetInternal { on: true })
            .and_then(|()| match purpose {
                Purpose::Offscreen => {
                    engine.window_command(window, WindowCommand::SetAutomation { on: true })
                }
                Purpose::Blocker => Ok(()),
            });
        if let Err(problem) = configure {
            drop(reservation);
            self.close_hidden(window);
            return Err(problem.to_string());
        }
        Ok(reservation)
    }
}
