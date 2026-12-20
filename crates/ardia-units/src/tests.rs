use super::*;

#[test]
fn newtypes_are_transparent_and_reject_invalid_input() {
    assert_eq!(size_of::<LogicalRect>(), size_of::<[f32; 4]>());
    assert_eq!(size_of::<PhysicalRect>(), size_of::<[f32; 4]>());
    for bad in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY] {
        assert!(LogicalPx::new(bad).is_none());
        assert!(PhysicalPx::new(bad).is_none());
        assert!(ScreenPt::new(bad).is_none());
        assert!(ScaleFactor::new(bad).is_none());
        assert!(TextScaleFactor::new(bad).is_none());
    }
    for bad in [-1., 0., -0.] {
        assert!(ScaleFactor::new(bad).is_none());
        assert!(TextScaleFactor::new(bad).is_none());
    }
    assert!(LogicalPx(f32::MAX).to_physical(ScaleFactor(4.)).is_none());
    assert!(PhysicalPx(f32::MAX).to_logical(ScaleFactor(0.5)).is_none());
    assert!(
        LogicalPx(f32::MAX)
            .apply_text_scale(TextScaleFactor(2.25))
            .is_none()
    );
    assert!(
        LogicalRect::from_edges(LogicalPx(1.), LogicalPx(0.), LogicalPx(0.), LogicalPx(1.))
            .is_none()
    );
}

#[test]
fn every_percent_of_display_and_text_scale_round_trips() -> Result<(), &'static str> {
    for dpi in 50..=400 {
        let display = ScaleFactor::new(dpi as f32 / 100.).ok_or("display")?;
        for percent in 100..=225 {
            let text = TextScaleFactor::new(percent as f32 / 100.).ok_or("text")?;
            let width = LogicalPx(317.25).apply_text_scale(text).ok_or("width")?;
            let height = LogicalPx(39.5).apply_text_scale(text).ok_or("height")?;
            let rect = LogicalRect::from_edges(LogicalPx(-3840.), LogicalPx(-0.25), width, height)
                .ok_or("rect")?;
            let device = rect.to_physical(display).ok_or("physical")?;
            assert_eq!(device.right.get(), 317.25 * text.get() * display.get());
            let back = device.to_logical(display).ok_or("logical")?;
            for (x, y) in rect.edges().into_iter().zip(back.edges()) {
                assert!((x.get() - y.get()).abs() <= f32::EPSILON * x.get().abs());
            }
        }
    }
    Ok(())
}

#[test]
fn clamp_preserves_size_until_the_work_area_runs_out() {
    for start in -8..=8 {
        for end in start..=8 {
            for low in -8..=8 {
                for high in low..=8 {
                    let [a, b, c, d] = [start, end, low, high].map(|x| LogicalPx(x as f32 * 0.25));
                    let (l, r) = fit(a, b, c, d);
                    assert_eq!(
                        r.get() - l.get(),
                        (b.get() - a.get()).min(d.get() - c.get())
                    );
                    assert!(c <= l && l <= r && r <= d);
                    assert_eq!(fit(l, r, c, d), (l, r));
                }
            }
        }
    }
}

#[test]
fn offset_monitor_and_oversized_popup_use_independent_axes() -> Result<(), &'static str> {
    let rect = |a, b, c, d| {
        LogicalRect::from_edges(LogicalPx(a), LogicalPx(b), LogicalPx(c), LogicalPx(d))
            .ok_or("rect")
    };
    let area = rect(-1920., -120., 0., 920.)?;
    let popup = rect(-100., 660., 420., 1800.)?;
    assert_eq!(
        popup.clamp_to_work_area(area),
        rect(-520., -120., 0., 920.)?
    );
    assert_eq!(
        rect(-f32::MAX, -f32::MAX, f32::MAX, f32::MAX)?.clamp_to_work_area(area),
        area
    );
    Ok(())
}
