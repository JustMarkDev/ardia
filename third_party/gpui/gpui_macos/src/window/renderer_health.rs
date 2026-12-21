use super::{FrameSource, MacWindowState, present_mode::Presentation, renderer::Renderer};
use gpui::RendererHealth;

pub(super) const CV_DISPLAY_LINK: &str = "cv_display_link";

pub(super) fn presentation_name(presentation: Presentation) -> &'static str {
    match presentation {
        Presentation::IdleDetached => "idle_detached",
        Presentation::AnimatedDisplayLink => "animated_display_link",
    }
}

fn presentation_label(presentation: Presentation, cv_display_link_attached: bool) -> &'static str {
    if cv_display_link_attached {
        CV_DISPLAY_LINK
    } else {
        presentation_name(presentation)
    }
}

fn cv_display_link_attached(source: &FrameSource) -> bool {
    matches!(source, FrameSource::DisplayLink(Some(link)) if link.is_attached())
}

fn presents_with_transaction(renderer: &Renderer) -> bool {
    renderer.presents_in_transaction()
}

fn saturated(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

pub(super) fn of(state: &MacWindowState) -> RendererHealth {
    RendererHealth {
        presentation: presentation_label(
            state.present_mode.presentation(),
            cv_display_link_attached(&state.frame_source),
        ),
        gesture_mode: matches!(&state.frame_source, FrameSource::Metal(frames) if frames.is_in_gesture_mode()),
        pending_material_motion: state.pending_material_motion,
        presents_with_transaction: presents_with_transaction(&state.renderer),
        uses_chrome_surfaces: state.renderer.uses_chrome_surfaces(),
        chrome_surfaces_bound: state.renderer.chrome_surfaces_bound(),
        observing_commit: state
            .deferred_present_delivery
            .as_ref()
            .is_some_and(|delivery| delivery.is_observing_commit()),
        unpresented_frames: state.unpresented_frames,
        unavailable_drawables: state.unavailable_drawables,
        deferred_presents_pending: saturated(state.deferred_presents.len()),
        deferred_presents_presented: state.deferred_presents.presented(),
        deferred_presents_superseded: state.deferred_presents.superseded(),
        link_frames_deferred: state.link_frames_deferred_for_groups,
        composited_frames: state.renderer.composited_frames(),
        composited_live: saturated(state.composited_groups.keys().len()),
        composited_placed: saturated(state.composited_groups.placed_keys().len()),
    }
}

fn json(health: &RendererHealth) -> serde_json::Value {
    serde_json::json!({
        "presentation": health.presentation,
        "gesture_mode": health.gesture_mode,
        "pending_material_motion": health.pending_material_motion,
        "presents_with_transaction": health.presents_with_transaction,
        "uses_chrome_surfaces": health.uses_chrome_surfaces,
        "chrome_surfaces_bound": health.chrome_surfaces_bound,
        "observing_commit": health.observing_commit,
    })
}

pub(super) fn with_health(
    mut renderer: serde_json::Value,
    health: &RendererHealth,
) -> serde_json::Value {
    if let Some(fields) = renderer.as_object_mut() {
        fields.insert("health".into(), json(health));
    }
    renderer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_presentation_has_a_stable_name() {
        assert_eq!(
            presentation_name(Presentation::IdleDetached),
            "idle_detached"
        );
        assert_eq!(
            presentation_name(Presentation::AnimatedDisplayLink),
            "animated_display_link"
        );
    }

    #[test]
    fn an_attached_cv_display_link_is_reported_whatever_the_present_mode() {
        for mode in [
            Presentation::IdleDetached,
            Presentation::AnimatedDisplayLink,
        ] {
            assert_eq!(presentation_label(mode, true), CV_DISPLAY_LINK);
            assert_eq!(presentation_label(mode, false), presentation_name(mode));
        }
    }

    #[test]
    fn a_detached_cv_display_link_source_does_not_count_as_attached() {
        assert!(!cv_display_link_attached(&FrameSource::DisplayLink(None)));
    }

    #[test]
    fn a_chrome_transaction_reports_the_layer_presenting_with_a_transaction() -> anyhow::Result<()>
    {
        let mut renderer = Renderer::new(Default::default(), false, false)?;
        assert!(!presents_with_transaction(&renderer));
        renderer.set_chrome_transaction(true);
        assert!(!renderer.presents_with_transaction());
        assert!(
            presents_with_transaction(&renderer),
            "a chrome transaction presents with the Core Animation transaction even with the raw flag off"
        );
        renderer.set_chrome_transaction(false);
        renderer.set_presents_with_transaction(true);
        assert!(presents_with_transaction(&renderer));
        Ok(())
    }

    #[test]
    fn health_sits_inside_the_renderer_object() {
        let health = RendererHealth {
            presentation: CV_DISPLAY_LINK,
            presents_with_transaction: true,
            chrome_surfaces_bound: true,
            ..RendererHealth::default()
        };
        let renderer = with_health(serde_json::json!({ "layer": null }), &health);
        assert_eq!(renderer["health"]["presentation"], CV_DISPLAY_LINK);
        assert_eq!(renderer["health"]["presents_with_transaction"], true);
        assert_eq!(renderer["health"]["chrome_surfaces_bound"], true);
        assert!(renderer["layer"].is_null());
        assert_eq!(renderer.as_object().map(serde_json::Map::len), Some(2));
    }

    #[test]
    fn counts_past_u32_saturate() {
        assert_eq!(saturated(7), 7);
        assert_eq!(saturated(usize::MAX), u32::MAX);
    }
}
