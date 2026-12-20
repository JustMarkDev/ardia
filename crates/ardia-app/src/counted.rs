use crate::coordinator::AppCoordinator;
pub(crate) use ardia_telemetry::counted::*;
use ardia_telemetry::counts::{counting_in, counting_under};
use std::future::Future;
use std::time::Duration;

pub(crate) fn carry_consent_with_updates(store: &ardia_state::BrowserStore) {
    store.carry_with_each_update(stamp, |stamp, run| {
        counting_under(token_of(stamp.as_deref()), run)
    });
}

pub(crate) fn spawn_in_app(
    cx: &gpui::App,
    task: impl AsyncFnOnce(&mut gpui::AsyncApp) + 'static,
) -> gpui::Task<()> {
    let consent = token();
    cx.spawn(async move |cx| counting_in(consent, task(cx)).await)
}

pub(crate) fn prepare_in_background<T: Send + 'static>(
    executor: Option<&gpui::BackgroundExecutor>,
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> futures::channel::oneshot::Receiver<T> {
    let (send, receive) = futures::channel::oneshot::channel();
    let job = move || {
        if !send.is_canceled() {
            let _ = send.send(work());
        }
    };
    if let Some(executor) = executor {
        let scope = ardia_telemetry::scope::Carried::here();
        let carried = carried();
        executor
            .spawn_with_priority(gpui::Priority::Low, async move {
                scope.run(|| {
                    let _counting = carried.enter();
                    job();
                });
            })
            .detach();
    } else if let Err(error) = utility_under(name, token(), job) {
        log::debug!("{name} worker unavailable: {error}");
    }
    receive
}

impl AppCoordinator {
    pub(crate) fn report_in_background<T: Send + 'static>(
        &self,
        reply: ardia_engine::Reply<T>,
        report: impl FnOnce(T) + Send + 'static,
    ) {
        let scope = ardia_telemetry::scope::Carried::here();
        let token = token();
        let publish = move |value| scope.run(|| counting_under(token, || report(value)));
        if let Some(executor) = self.background_executor.get() {
            executor
                .spawn_with_priority(gpui::Priority::Low, async move {
                    if let Ok(value) = reply.await {
                        publish(value);
                    }
                })
                .detach();
        } else {
            self.spawn(async move {
                if let Ok(value) = reply.await {
                    schedule_under("engine-diagnostic", Duration::ZERO, move || publish(value));
                }
            });
        }
    }

    pub(crate) fn spawn_under(&self, token: Token, task: impl Future<Output = ()> + 'static) {
        let ticket = crate::request_ticket::current();
        self.spawn_uncounted(counting_in(
            token,
            crate::request_ticket::carried(ticket, task),
        ));
    }

    pub(crate) fn post_under(
        &self,
        token: Token,
        job: impl FnOnce(&AppCoordinator) + Send + 'static,
    ) {
        self.post_effect_under(token, move |c| {
            c.require_reconcile();
            job(c);
        });
    }

    pub(crate) fn post_effect_under(
        &self,
        token: Token,
        job: impl FnOnce(&AppCoordinator) + Send + 'static,
    ) {
        self.post_uncounted(move |c| counting_under(token, || job(c)));
    }

    pub(crate) fn later_under(
        &self,
        name: &str,
        token: Token,
        delay: Duration,
        job: impl FnOnce(&AppCoordinator) + Send + 'static,
    ) -> bool {
        self.later_or_else_under(name, token, delay, job, || {})
    }

    pub(crate) fn later_or_else_under(
        &self,
        name: &str,
        token: Token,
        delay: Duration,
        job: impl FnOnce(&AppCoordinator) + Send + 'static,
        gone: impl FnOnce() + Send + 'static,
    ) -> bool {
        let me = self.weak();
        let posted = token.clone();
        let scope = ardia_telemetry::scope::Carried::here();
        let started = schedule(delay, move || {
            scope.run(|| {
                counting_under(token, move || match me.upgrade() {
                    Some(coordinator) => coordinator.post_under(posted, job),
                    None => gone(),
                })
            })
        });
        if !started {
            log::debug!("a {name} timer didn't start");
        }
        started
    }
}

#[cfg(test)]
mod guard;
