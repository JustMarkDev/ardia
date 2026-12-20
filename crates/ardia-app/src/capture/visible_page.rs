use ardia_engine::{CaptureArea, CaptureFrame};
use ardia_state::TabId;

use crate::coordinator::AppCoordinator;

const OF_VISIBLE_PAGES: &str = "captures_of_visible_pages";
const NOTHING_TO_CAPTURE: &str = "this tab has no page to capture";
const FULL_PAGE_RUNNING: &str = "a full page capture of this tab is still running";

fn whole_frame(frame: &CaptureFrame) -> Option<CaptureArea> {
    let sized = frame.frame > 0
        && frame.width > 0
        && frame.height > 0
        && frame.points_width > 0.0
        && frame.points_height > 0.0;
    sized.then(|| CaptureArea {
        x: 0.0,
        y: 0.0,
        width: f64::from(frame.width),
        height: f64::from(frame.height),
        points_width: frame.points_width,
        points_height: frame.points_height,
    })
}

impl AppCoordinator {
    pub(crate) fn capture_visible_page_in(&self, tab: &TabId) -> Result<(), String> {
        let state = self.store.snapshot();
        let listed = state.tab(tab.as_str()).ok_or("there's no tab")?;
        if !super::captures_frames(&listed.url) {
            return Err(NOTHING_TO_CAPTURE.to_owned());
        }
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(tab)) else {
            return Err(NOTHING_TO_CAPTURE.to_owned());
        };
        if self.bridge.lock().capture.pages.is_running(tab) {
            return Err(FULL_PAGE_RUNNING.to_owned());
        }
        let window = listed.window_id.clone();
        if self.bridge.lock().capture.tab_of(&window).as_ref() == Some(tab) {
            self.end_capture_in(&window);
        }
        let consent = crate::counted::token();
        ardia_telemetry::counts::add_for(consent.as_ref(), super::STARTED, 1);
        let source = Some(super::save::CaptureSource {
            profile: listed.profile_id.clone(),
            url: listed.url.clone(),
        });
        let reply = engine.capture_frame(engine_tab);
        let me = self.weak();
        self.spawn(async move {
            let frame = reply.await.ok().flatten();
            let Some(me) = me.upgrade() else {
                return;
            };
            let taken = frame.as_ref().map(|frame| frame.frame).filter(|id| *id > 0);
            let area = frame.as_ref().and_then(whole_frame);
            me.copy_capture_frame(&window, source, consent, taken, area, OF_VISIBLE_PAGES);
        });
        Ok(())
    }
}
