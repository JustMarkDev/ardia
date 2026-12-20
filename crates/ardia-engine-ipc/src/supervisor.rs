use crate::epoch::EngineEpoch;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SupervisorConfig {
    pub heartbeat_interval_ms: u64,
    pub hang_timeout_ms: u64,
    pub startup_timeout_ms: u64,
    pub shutdown_grace_ms: u64,
    pub backoff_base_ms: u64,
    pub backoff_max_ms: u64,
    pub stable_after_ms: u64,
    pub max_consecutive_restarts: u32,
}

impl Default for SupervisorConfig {
    fn default() -> Self {
        Self {
            heartbeat_interval_ms: 250,
            hang_timeout_ms: 2_000,
            startup_timeout_ms: 10_000,
            shutdown_grace_ms: 1_000,
            backoff_base_ms: 50,
            backoff_max_ms: 5_000,
            stable_after_ms: 30_000,
            max_consecutive_restarts: 8,
        }
    }
}

pub const MAX_BACKOFF_SHIFT: u32 = 16;

impl SupervisorConfig {
    pub fn backoff_ms(&self, attempt: u32) -> u64 {
        let shift = attempt.saturating_sub(1).min(MAX_BACKOFF_SHIFT);
        self.backoff_base_ms
            .saturating_mul(1u64 << shift)
            .min(self.backoff_max_ms)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupervisorState {
    Idle,
    Starting {
        epoch: EngineEpoch,
        since_ms: u64,
    },
    Running {
        epoch: EngineEpoch,
        since_ms: u64,
        last_alive_ms: u64,
        last_heartbeat_ms: u64,
    },
    Restarting {
        until_ms: u64,
    },
    Stopping {
        epoch: EngineEpoch,
        deadline_ms: u64,
    },
    Stopped,
    Failed,
}

impl SupervisorState {
    pub fn is_terminal(&self) -> bool {
        matches!(self, SupervisorState::Stopped | SupervisorState::Failed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupervisorInput {
    Start,
    Alive { epoch: EngineEpoch },
    Exited { epoch: EngineEpoch },
    Tick,
    Shutdown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KillReason {
    Exited,
    Hung,
    StartupTimeout,
    Shutdown,
    ShutdownTimeout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupervisorAction {
    None,
    Spawn {
        epoch: EngineEpoch,
    },
    SendHeartbeat {
        epoch: EngineEpoch,
    },
    RequestShutdown {
        epoch: EngineEpoch,
    },
    Kill {
        epoch: EngineEpoch,
        reason: KillReason,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Supervisor {
    config: SupervisorConfig,
    state: SupervisorState,
    epoch: EngineEpoch,
    consecutive_restarts: u32,
    total_restarts: u64,
}

impl Supervisor {
    pub fn new(config: SupervisorConfig) -> Self {
        Self {
            config,
            state: SupervisorState::Idle,
            epoch: EngineEpoch::NONE,
            consecutive_restarts: 0,
            total_restarts: 0,
        }
    }

    pub fn state(&self) -> SupervisorState {
        self.state
    }

    pub fn epoch(&self) -> EngineEpoch {
        self.epoch
    }

    pub fn consecutive_restarts(&self) -> u32 {
        self.consecutive_restarts
    }

    pub fn total_restarts(&self) -> u64 {
        self.total_restarts
    }

    pub fn config(&self) -> &SupervisorConfig {
        &self.config
    }

    pub fn step(&mut self, now_ms: u64, input: SupervisorInput) -> SupervisorAction {
        let config = self.config;
        match (self.state, input) {
            (SupervisorState::Stopped | SupervisorState::Failed, _) => SupervisorAction::None,
            (SupervisorState::Idle, SupervisorInput::Start) => self.spawn_next(now_ms),
            (
                SupervisorState::Idle | SupervisorState::Restarting { .. },
                SupervisorInput::Shutdown,
            ) => {
                self.state = SupervisorState::Stopped;
                SupervisorAction::None
            }
            (
                SupervisorState::Starting { epoch, .. } | SupervisorState::Running { epoch, .. },
                SupervisorInput::Shutdown,
            ) => {
                self.state = SupervisorState::Stopping {
                    epoch,
                    deadline_ms: now_ms.saturating_add(config.shutdown_grace_ms),
                };
                SupervisorAction::RequestShutdown { epoch }
            }
            (SupervisorState::Starting { epoch, .. }, SupervisorInput::Alive { epoch: alive })
                if alive == epoch =>
            {
                self.state = SupervisorState::Running {
                    epoch,
                    since_ms: now_ms,
                    last_alive_ms: now_ms,
                    last_heartbeat_ms: now_ms,
                };
                SupervisorAction::None
            }
            (
                SupervisorState::Running {
                    epoch,
                    since_ms,
                    last_heartbeat_ms,
                    ..
                },
                SupervisorInput::Alive { epoch: alive },
            ) if alive == epoch => {
                if now_ms.saturating_sub(since_ms) >= config.stable_after_ms {
                    self.consecutive_restarts = 0;
                }
                self.state = SupervisorState::Running {
                    epoch,
                    since_ms,
                    last_alive_ms: now_ms,
                    last_heartbeat_ms,
                };
                SupervisorAction::None
            }
            (
                SupervisorState::Starting { epoch, .. } | SupervisorState::Running { epoch, .. },
                SupervisorInput::Exited { epoch: gone },
            ) if gone == epoch => self.lose(now_ms, epoch, KillReason::Exited),
            (SupervisorState::Stopping { epoch, .. }, SupervisorInput::Exited { epoch: gone })
                if gone == epoch =>
            {
                self.state = SupervisorState::Stopped;
                SupervisorAction::Kill {
                    epoch,
                    reason: KillReason::Shutdown,
                }
            }
            (SupervisorState::Starting { epoch, since_ms }, SupervisorInput::Tick)
                if now_ms.saturating_sub(since_ms) >= config.startup_timeout_ms =>
            {
                self.lose(now_ms, epoch, KillReason::StartupTimeout)
            }
            (
                SupervisorState::Running {
                    epoch,
                    since_ms,
                    last_alive_ms,
                    last_heartbeat_ms,
                },
                SupervisorInput::Tick,
            ) => {
                if now_ms.saturating_sub(last_alive_ms) >= config.hang_timeout_ms {
                    self.lose(now_ms, epoch, KillReason::Hung)
                } else if now_ms.saturating_sub(last_heartbeat_ms) >= config.heartbeat_interval_ms {
                    self.state = SupervisorState::Running {
                        epoch,
                        since_ms,
                        last_alive_ms,
                        last_heartbeat_ms: now_ms,
                    };
                    SupervisorAction::SendHeartbeat { epoch }
                } else {
                    SupervisorAction::None
                }
            }
            (SupervisorState::Restarting { until_ms }, SupervisorInput::Tick)
                if now_ms >= until_ms =>
            {
                self.spawn_next(now_ms)
            }
            (SupervisorState::Stopping { epoch, deadline_ms }, SupervisorInput::Tick)
                if now_ms >= deadline_ms =>
            {
                self.state = SupervisorState::Stopped;
                SupervisorAction::Kill {
                    epoch,
                    reason: KillReason::ShutdownTimeout,
                }
            }
            (
                SupervisorState::Idle
                | SupervisorState::Starting { .. }
                | SupervisorState::Running { .. }
                | SupervisorState::Restarting { .. }
                | SupervisorState::Stopping { .. },
                SupervisorInput::Start
                | SupervisorInput::Alive { .. }
                | SupervisorInput::Exited { .. }
                | SupervisorInput::Tick
                | SupervisorInput::Shutdown,
            ) => SupervisorAction::None,
        }
    }

    fn spawn_next(&mut self, now_ms: u64) -> SupervisorAction {
        match self.epoch.next() {
            Some(epoch) => {
                self.epoch = epoch;
                self.state = SupervisorState::Starting {
                    epoch,
                    since_ms: now_ms,
                };
                SupervisorAction::Spawn { epoch }
            }
            None => {
                self.state = SupervisorState::Failed;
                SupervisorAction::None
            }
        }
    }

    fn lose(&mut self, now_ms: u64, epoch: EngineEpoch, reason: KillReason) -> SupervisorAction {
        self.total_restarts = self.total_restarts.saturating_add(1);
        if self.consecutive_restarts >= self.config.max_consecutive_restarts {
            self.state = SupervisorState::Failed;
        } else {
            self.consecutive_restarts += 1;
            let until_ms = now_ms.saturating_add(self.config.backoff_ms(self.consecutive_restarts));
            self.state = SupervisorState::Restarting { until_ms };
        }
        SupervisorAction::Kill { epoch, reason }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> SupervisorConfig {
        SupervisorConfig {
            heartbeat_interval_ms: 10,
            hang_timeout_ms: 100,
            startup_timeout_ms: 500,
            shutdown_grace_ms: 50,
            backoff_base_ms: 20,
            backoff_max_ms: 100,
            stable_after_ms: 1_000,
            max_consecutive_restarts: 3,
        }
    }

    #[test]
    fn a_hung_engine_is_killed_and_respawned_under_a_new_epoch_after_backoff() {
        let mut supervisor = Supervisor::new(config());
        assert_eq!(
            supervisor.step(0, SupervisorInput::Start),
            SupervisorAction::Spawn {
                epoch: EngineEpoch(1)
            }
        );
        assert_eq!(
            supervisor.step(
                5,
                SupervisorInput::Alive {
                    epoch: EngineEpoch(1)
                }
            ),
            SupervisorAction::None
        );
        assert_eq!(
            supervisor.step(15, SupervisorInput::Tick),
            SupervisorAction::SendHeartbeat {
                epoch: EngineEpoch(1)
            }
        );
        assert_eq!(
            supervisor.step(20, SupervisorInput::Tick),
            SupervisorAction::None
        );
        assert_eq!(
            supervisor.step(105, SupervisorInput::Tick),
            SupervisorAction::Kill {
                epoch: EngineEpoch(1),
                reason: KillReason::Hung
            }
        );
        assert_eq!(
            supervisor.state(),
            SupervisorState::Restarting { until_ms: 125 }
        );
        assert_eq!(
            supervisor.step(
                110,
                SupervisorInput::Alive {
                    epoch: EngineEpoch(1)
                }
            ),
            SupervisorAction::None
        );
        assert_eq!(
            supervisor.step(124, SupervisorInput::Tick),
            SupervisorAction::None
        );
        assert_eq!(
            supervisor.step(125, SupervisorInput::Tick),
            SupervisorAction::Spawn {
                epoch: EngineEpoch(2)
            }
        );
        assert_eq!(
            supervisor.step(
                126,
                SupervisorInput::Exited {
                    epoch: EngineEpoch(1)
                }
            ),
            SupervisorAction::None
        );
    }

    #[test]
    fn backoff_doubles_up_to_its_cap_and_a_crash_loop_gives_up() {
        let config = config();
        assert_eq!(
            (1..=5)
                .map(|attempt| config.backoff_ms(attempt))
                .collect::<Vec<_>>(),
            vec![20, 40, 80, 100, 100]
        );
        assert_eq!(config.backoff_ms(u32::MAX), 100);
        let mut supervisor = Supervisor::new(config);
        let mut now = 0;
        supervisor.step(now, SupervisorInput::Start);
        for attempt in 1..=3 {
            let epoch = supervisor.epoch();
            assert_eq!(
                supervisor.step(now, SupervisorInput::Exited { epoch }),
                SupervisorAction::Kill {
                    epoch,
                    reason: KillReason::Exited
                }
            );
            now += config.backoff_ms(attempt);
            assert_eq!(
                supervisor.step(now, SupervisorInput::Tick),
                SupervisorAction::Spawn {
                    epoch: EngineEpoch(u64::from(attempt) + 1)
                }
            );
        }
        let epoch = supervisor.epoch();
        supervisor.step(now, SupervisorInput::Exited { epoch });
        assert_eq!(supervisor.state(), SupervisorState::Failed);
        assert_eq!(
            supervisor.step(now + 10_000, SupervisorInput::Tick),
            SupervisorAction::None
        );
    }

    #[test]
    fn a_stable_run_resets_the_crash_count() {
        let mut supervisor = Supervisor::new(config());
        supervisor.step(0, SupervisorInput::Start);
        supervisor.step(
            0,
            SupervisorInput::Exited {
                epoch: EngineEpoch(1),
            },
        );
        supervisor.step(20, SupervisorInput::Tick);
        supervisor.step(
            21,
            SupervisorInput::Alive {
                epoch: EngineEpoch(2),
            },
        );
        assert_eq!(supervisor.consecutive_restarts(), 1);
        supervisor.step(
            1_021,
            SupervisorInput::Alive {
                epoch: EngineEpoch(2),
            },
        );
        assert_eq!(supervisor.consecutive_restarts(), 0);
        assert_eq!(supervisor.total_restarts(), 1);
    }

    #[test]
    fn shutdown_ends_in_stopped_from_every_state() {
        let mut idle = Supervisor::new(config());
        idle.step(0, SupervisorInput::Shutdown);
        assert_eq!(idle.state(), SupervisorState::Stopped);

        let mut polite = Supervisor::new(config());
        polite.step(0, SupervisorInput::Start);
        assert_eq!(
            polite.step(1, SupervisorInput::Shutdown),
            SupervisorAction::RequestShutdown {
                epoch: EngineEpoch(1)
            }
        );
        assert_eq!(
            polite.step(
                2,
                SupervisorInput::Exited {
                    epoch: EngineEpoch(1)
                }
            ),
            SupervisorAction::Kill {
                epoch: EngineEpoch(1),
                reason: KillReason::Shutdown
            }
        );
        assert_eq!(polite.state(), SupervisorState::Stopped);

        let mut stuck = Supervisor::new(config());
        stuck.step(0, SupervisorInput::Start);
        stuck.step(1, SupervisorInput::Shutdown);
        assert_eq!(
            stuck.step(51, SupervisorInput::Tick),
            SupervisorAction::Kill {
                epoch: EngineEpoch(1),
                reason: KillReason::ShutdownTimeout
            }
        );
        assert_eq!(stuck.state(), SupervisorState::Stopped);
        assert_eq!(
            stuck.step(60, SupervisorInput::Start),
            SupervisorAction::None
        );
    }

    #[test]
    fn a_silent_start_times_out() {
        let mut supervisor = Supervisor::new(config());
        supervisor.step(0, SupervisorInput::Start);
        assert_eq!(
            supervisor.step(500, SupervisorInput::Tick),
            SupervisorAction::Kill {
                epoch: EngineEpoch(1),
                reason: KillReason::StartupTimeout
            }
        );
    }
}
