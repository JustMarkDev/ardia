use std::time::Duration;

use ardia_theme::Spring;
use ardia_theme::plugin_overlay::{Overlay, set_overlay};
use ardia_theme::plugin_style::{self, Style};
use ardia_theme::theme_look::{self, parse_look, set_active_look};
use ardia_theme::tokens::{TypeSize, radius};
use serde_json::{Value, json};

fn overlay(value: Value) -> Overlay {
    let mut problems = Vec::new();
    let mut style = Style::parse(value.as_object().unwrap(), &mut problems);
    assert!(problems.is_empty(), "{problems:?}");
    Overlay {
        radii: style.take_radii(),
        style,
        ..Default::default()
    }
}

#[test]
fn global_tokens_compose_and_clear_to_the_latest_user_theme() {
    let mut problems = Vec::new();
    let spec = json!({"type":{"family":"Avenir","sizes":{"body":14}}, "metrics":{"rowGap":5}});
    let mut base = parse_look("base", spec.as_object().unwrap(), &mut problems).unwrap();
    assert!(problems.is_empty());
    set_active_look(Some(base.clone()));
    let initial_curve = Spring::SNAPPY.snapshot();
    let initial_value = initial_curve.value(0.1, 0.);
    let initial_settle = initial_curve.settling_time(0.001);
    let native_frequency = Spring::SNAPPY.angular_frequency();
    let native_damping = Spring::SNAPPY.damping();
    let duration = Duration::from_millis(160);
    let mut combined = overlay(json!({
        "type":{"sizes":{"body":16},"weights":{"bold":800}},
        "metrics":{"radius":{"control":7},"rowHeight":44},
        "icons":{"plus":"plus.circle"},
        "motion":{"durationScale":0.5,"responseScale":2,"dampingScale":0.75},
        "spacingScale":1.25
    }));
    combined.layer(&overlay(json!({
        "type":{"mono":"Monaco","sizes":{"caption":12}},
        "layout":{"newTab":"top","addressField":"bottom","hide":["downloads"]},
        "metrics":{"pinnedHeight":50}
    })));
    assert!(set_overlay(Some(combined.clone())));
    assert!(!set_overlay(Some(combined)));
    assert_eq!(initial_curve.value(0.1, 0.), initial_value);
    assert_eq!(initial_curve.settling_time(0.001), initial_settle);
    let next_curve = Spring::SNAPPY.snapshot();
    assert_ne!(next_curve.value(0.1, 0.), initial_value);
    assert_ne!(next_curve.settling_time(0.001), initial_settle);
    let look = theme_look::active_look().unwrap();
    assert_eq!(look.family.as_deref(), Some("Avenir"));
    assert_eq!(look.mono, "Monaco");
    assert_eq!(look.weights[3], "800");
    assert_eq!(look.icons["plus"], "plus.circle");
    assert_eq!(look.metrics.row_gap, 5.);
    assert_eq!(look.metrics.row_height, 44.);
    assert_eq!(look.metrics.pinned_height, 50.);
    assert_eq!(TypeSize::Body.points(), 16.);
    assert_eq!(TypeSize::Caption.points(), 12.);
    assert_eq!(radius::control(), 7.);
    assert!(theme_look::hides("downloads"));
    assert!(theme_look::address_field_bottom());
    assert_eq!(theme_look::new_tab_at_top(), Some(true));
    assert_eq!(plugin_style::spacing(8.), 10.);
    assert_eq!(plugin_style::transition(duration), duration / 2);
    assert_eq!(Spring::SNAPPY.angular_frequency(), native_frequency / 2.);
    assert!((Spring::SNAPPY.damping() - native_damping * 0.375).abs() < 1e-9);
    base.metrics.row_gap = 1.;
    base.radii.insert("control".into(), 9.);
    set_active_look(Some(base.clone()));
    assert_eq!(theme_look::themed_metrics().unwrap().row_gap, 1.);
    assert_eq!(radius::control(), 7.);
    assert!(set_overlay(None));
    assert_eq!(theme_look::active_look(), Some(base));
    assert_eq!(TypeSize::Body.points(), 14.);
    assert_eq!(radius::control(), 9.);
    assert_eq!(plugin_style::spacing(8.), 8.);
    assert_eq!(plugin_style::transition(duration), duration);
    assert_eq!(Spring::SNAPPY.angular_frequency(), native_frequency);
    assert_eq!(Spring::SNAPPY.damping(), native_damping);
    set_active_look(None);
}
