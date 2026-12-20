use super::*;

#[kani::proof]
fn round_trip() {
    let [x, display]: [f32; 2] = kani::any();
    kani::assume(x.is_finite());
    kani::assume((0.5..=4.0).contains(&display));
    let display = ScaleFactor(display);
    if let Some((physical, restored)) = LogicalPx(x).round_trip(display) {
        assert!(physical.get().is_finite());
        assert!((restored.get() - x).abs() <= 0.125);
    }
}

#[kani::proof]
fn text_scale_is_finite() {
    let [x, text]: [f32; 2] = kani::any();
    kani::assume(x.is_finite());
    kani::assume((1.0..=2.25).contains(&text));
    let scaled = LogicalPx(x).apply_text_scale(TextScaleFactor(text));
    if let Some(px) = scaled {
        assert!(px.get().is_finite());
    }
    if x.abs() <= 1_048_576.0 {
        assert!(scaled.is_some());
    }
}

fn rect() -> LogicalRect {
    let [a, b, c, d]: [f32; 4] = kani::any();
    kani::assume(a.is_finite() && b.is_finite() && c.is_finite() && d.is_finite());
    kani::assume(a <= c && b <= d);
    LogicalRect {
        left: LogicalPx(a),
        top: LogicalPx(b),
        right: LogicalPx(c),
        bottom: LogicalPx(d),
    }
}

#[kani::proof]
fn work_area() {
    let area = rect();
    let popup = rect().clamp_to_work_area(area);
    assert!(area.left <= popup.left && popup.left <= popup.right && popup.right <= area.right);
    assert!(area.top <= popup.top && popup.top <= popup.bottom && popup.bottom <= area.bottom);
}

#[kani::proof]
fn one_logical_pixel_at_every_display_scale() {
    let scale: f32 = kani::any();
    kani::assume((0.5..=4.0).contains(&scale));
    let display = ScaleFactor(scale);
    let pixel = LogicalPx(1.0).to_physical(display);
    assert!(pixel == Some(PhysicalPx(scale)));
}
