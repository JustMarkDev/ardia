pub const MIN_PAGE_ZOOM: f64 = 0.25;
pub const MAX_PAGE_ZOOM: f64 = 5.0;
const SAME_ZOOM: f64 = 1e-6;

pub fn in_range(zoom: f64) -> bool {
    zoom.is_finite() && (MIN_PAGE_ZOOM..=MAX_PAGE_ZOOM).contains(&zoom)
}

pub fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= SAME_ZOOM
}

pub fn to_send(tab_zoom: f64, applied: f64) -> Option<f64> {
    (!same(tab_zoom, applied)).then_some(tab_zoom)
}

pub fn reported(applied: &mut f64, tab_zoom: Option<f64>, engine_zoom: f64) -> Option<f64> {
    *applied = engine_zoom;
    tab_zoom
        .filter(|tab_zoom| !same(*tab_zoom, engine_zoom) && in_range(engine_zoom))
        .map(|_| engine_zoom)
}

pub fn resynced(applied: &mut f64, tab_zoom: Option<f64>, engine_zoom: f64) -> Option<f64> {
    if same(*applied, engine_zoom) {
        return None;
    }
    reported(applied, tab_zoom, engine_zoom)
}

#[cfg(any(test, kani))]
pub(crate) mod engine_zoom_model;

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(world: engine_zoom_model::World, depth: usize) {
        world.check_settles();
        if depth == 0 {
            return;
        }
        for step in engine_zoom_model::STEPS {
            let mut next = world;
            next.step(step);
            walk(next, depth - 1);
        }
    }

    #[test]
    fn every_five_step_mix_of_zooms_lost_reports_and_resyncs_settles_without_ping_pong() {
        walk(engine_zoom_model::World::fresh(), 5);
    }

    #[test]
    fn a_resync_adopts_only_an_engine_zoom_ardia_has_not_seen() {
        let mut applied = 1.0;
        assert_eq!(resynced(&mut applied, Some(1.0), 1.0), None);
        assert_eq!(resynced(&mut applied, Some(1.5), 1.0), None);
        assert_eq!(applied, 1.0);
        assert_eq!(resynced(&mut applied, Some(1.0), 2.0), Some(2.0));
        assert_eq!(applied, 2.0);
        assert_eq!(resynced(&mut applied, Some(1.0), 7.0), None);
        assert_eq!(applied, 7.0);
        assert_eq!(to_send(1.0, applied), Some(1.0));
        assert_eq!(resynced(&mut applied, None, 3.0), None);
        assert_eq!(applied, 3.0);
    }

    #[test]
    fn the_zoom_range_edges_are_adopted_and_anything_past_them_is_sent_back() {
        for edge in [MIN_PAGE_ZOOM, MAX_PAGE_ZOOM] {
            let mut applied = 1.0;
            assert_eq!(resynced(&mut applied, Some(1.0), edge), Some(edge));
        }
        for outside in [
            0.0,
            -1.0,
            MIN_PAGE_ZOOM - 0.01,
            MAX_PAGE_ZOOM + 0.01,
            f64::NAN,
            f64::INFINITY,
        ] {
            let mut applied = 1.0;
            assert_eq!(resynced(&mut applied, Some(1.0), outside), None);
            assert_eq!(to_send(1.0, applied), Some(1.0), "{outside}");
        }
    }
}
