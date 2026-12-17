use std::time::{Duration, Instant};

use gpui::{Context, Task, Window};

use super::BrowserWindowView;
use crate::sidebar::active_indicator::{GLIDE_MS, glide_deadline};
use crate::sidebar::motion_clock;
use crate::window::switch_hold::{SWITCH_ACTIVATE_AFTER, SWITCH_HOLD_MAX};

pub(super) const MOTION_END_SLACK: Duration = Duration::from_millis(50);

#[derive(Default)]
pub(super) struct SwitchRedraw {
    task: Option<Task<()>>,
    glide_watch: Option<Instant>,
    glide_closed: Option<Instant>,
}

fn glide_limit(hold_limit: Instant) -> Instant {
    hold_limit + Duration::from_millis(GLIDE_MS) + MOTION_END_SLACK
}

impl SwitchRedraw {
    fn open_glide_end(&self, window_id: &str) -> Option<Instant> {
        glide_deadline(window_id)
            .map(|end| end + MOTION_END_SLACK)
            .filter(|end| self.glide_closed.is_none_or(|closed| *end > closed))
    }
}

impl BrowserWindowView {
    pub(super) fn schedule_switch_redraw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let start = motion_clock::now();
        self.switch_redraw.glide_closed = Some(start + MOTION_END_SLACK);
        self.run_switch_redraw(
            start + SWITCH_ACTIVATE_AFTER,
            start + SWITCH_HOLD_MAX,
            window,
            cx,
        );
    }

    pub(super) fn resume_switch_redraw_for_late_glide(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.switch_redraw.glide_watch.is_some() {
            cx.defer_in(window, |view, window, cx| {
                view.follow_glide_started_this_frame(window, cx)
            });
        }
    }

    fn follow_glide_started_this_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hold_limit) = self.switch_redraw.glide_watch else {
            return;
        };
        let now = motion_clock::now();
        let limit = glide_limit(hold_limit);
        if now >= limit {
            self.switch_redraw.glide_watch = None;
            return;
        }
        let Some(end) = self.switch_redraw.open_glide_end(self.window_id.as_str()) else {
            return;
        };
        if end <= now {
            self.switch_redraw.glide_closed = Some(end);
            self.redraw_switch_turn(window, cx);
        } else if end <= limit {
            self.run_switch_redraw(end, hold_limit, window, cx);
        }
    }

    fn run_switch_redraw(
        &mut self,
        first_wake: Instant,
        hold_limit: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.switch_redraw.glide_watch = None;
        let glide_limit = glide_limit(hold_limit);
        self.switch_redraw.task = Some(cx.spawn_in(window, async move |view, cx| {
            let mut deadline = first_wake;
            loop {
                motion_clock::sleep_until(cx.background_executor().clone(), deadline).await;
                let Ok(Some(next)) = view.update_in(cx, |this, window, cx| {
                    if this.removed {
                        return None;
                    }
                    let now = motion_clock::now();
                    let held = this.switch_hold.is_some();
                    let glide = this.switch_redraw.open_glide_end(this.window_id.as_str());
                    let glide_ended = glide.filter(|end| *end <= now);
                    if glide_ended.is_some() {
                        this.switch_redraw.glide_closed = glide_ended;
                    }
                    if held || glide_ended.is_some() {
                        this.redraw_switch_turn(window, cx);
                    }
                    let hold_wake = (held && now < hold_limit).then_some(hold_limit);
                    let glide_wake = glide.filter(|end| *end > now && *end <= glide_limit);
                    let next = hold_wake.into_iter().chain(glide_wake).min();
                    if next.is_none() {
                        this.switch_redraw.glide_watch = Some(hold_limit);
                    }
                    next
                }) else {
                    break;
                };
                deadline = next;
            }
        }));
    }
}
