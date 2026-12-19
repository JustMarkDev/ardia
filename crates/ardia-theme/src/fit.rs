pub fn fit_inset(extent: f32, inset: f32, edges: u8) -> f32 {
    if edges == 0 || extent.is_nan() || inset.is_nan() || extent <= 0.0 || inset <= 0.0 {
        return 0.0;
    }
    let share = extent / f32::from(edges);
    let share = if share * f32::from(edges) > extent {
        share.next_down()
    } else {
        share
    };
    inset.min(share)
}

pub fn painted_extent(shown: f32, painted: f32) -> f32 {
    if painted.is_nan() || painted <= 0.0 {
        return 0.0;
    }
    if shown.is_nan() {
        return painted;
    }
    shown.clamp(0.0, painted)
}

pub fn overhang(shown: f32, painted: f32) -> Option<f32> {
    let fitted = painted_extent(shown, painted);
    (fitted != shown || shown.is_nan()).then_some(fitted)
}

#[cfg(kani)]
mod proofs {
    use super::*;

    #[kani::proof]
    fn an_inset_never_outgrows_the_box_it_pads() {
        let extent: f32 = kani::any();
        let inset: f32 = kani::any();
        let edges: u8 = kani::any();
        kani::assume(edges <= 2);
        let fitted = fit_inset(extent, inset, edges);
        assert!(fitted >= 0.0);
        assert!(fitted.is_finite() || inset.is_infinite() && extent.is_infinite());
        if edges > 0 && extent > 0.0 {
            assert!(fitted * f32::from(edges) <= extent);
        }
        assert!(fitted == 0.0 || fitted <= inset);
        if edges > 0 && inset > 0.0 && extent >= f32::MIN_POSITIVE {
            assert!(fitted > 0.0);
        }
        if edges > 0 && inset > 0.0 && extent.is_finite() && inset * f32::from(edges) <= extent {
            assert_eq!(fitted, inset);
        }
    }

    #[kani::proof]
    fn a_resizing_box_never_shows_more_than_what_is_painted() {
        let shown: f32 = kani::any();
        let painted: f32 = kani::any();
        let fitted = painted_extent(shown, painted);
        assert!(!fitted.is_nan());
        assert!(fitted >= 0.0);
        if painted > 0.0 {
            assert!(fitted <= painted);
        } else {
            assert_eq!(fitted, 0.0);
        }
        if !shown.is_nan() && shown >= 0.0 && shown <= painted {
            assert_eq!(fitted, shown);
        }
        match overhang(shown, painted) {
            Some(cut) => {
                assert_eq!(cut, fitted);
                assert!(shown.is_nan() || cut != shown);
            }
            None => assert_eq!(fitted, shown),
        }
    }

    #[kani::proof]
    #[kani::unwind(5)]
    fn trimming_every_frame_keeps_the_box_inside_its_rows_and_never_grows_it() {
        let mut shown: f32 = kani::any();
        kani::assume(shown.is_finite() && shown >= 0.0);
        for _ in 0..4 {
            let painted: f32 = kani::any();
            kani::assume(painted.is_finite() && painted >= 0.0);
            let before = shown;
            if let Some(cut) = overhang(shown, painted) {
                shown = cut;
            }
            assert!(shown <= painted);
            assert!(shown <= before);
            assert!(shown >= 0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLES: [f32; 12] = [
        f32::NEG_INFINITY,
        -4.0,
        -0.0,
        0.0,
        0.5,
        1.0,
        2.0,
        3.5,
        36.0,
        400.0,
        f32::INFINITY,
        f32::NAN,
    ];

    #[test]
    fn every_extent_inset_and_edge_count_keeps_the_padding_inside_the_box() {
        for extent in SAMPLES {
            for inset in SAMPLES {
                for edges in 0..=2u8 {
                    let fitted = fit_inset(extent, inset, edges);
                    assert!(fitted >= 0.0, "{extent} {inset} {edges}");
                    if edges > 0 && extent > 0.0 {
                        assert!(
                            fitted * f32::from(edges) <= extent,
                            "{extent} {inset} {edges}"
                        );
                    }
                    assert!(fitted == 0.0 || fitted <= inset, "{extent} {inset} {edges}");
                }
            }
        }
        assert_eq!(fit_inset(0.0, 2.0, 1), 0.0);
        assert_eq!(fit_inset(1.0, 2.0, 1), 1.0);
        assert_eq!(fit_inset(6.0, 4.0, 2), 3.0);
        assert_eq!(fit_inset(400.0, 2.0, 1), 2.0);
    }

    #[test]
    fn every_shown_and_painted_pair_is_trimmed_to_the_painted_rows() {
        for shown in SAMPLES {
            for painted in SAMPLES {
                let fitted = painted_extent(shown, painted);
                assert!(!fitted.is_nan() && fitted >= 0.0, "{shown} {painted}");
                assert!(fitted <= painted.max(0.0), "{shown} {painted}");
                match overhang(shown, painted) {
                    Some(cut) => assert!(shown.is_nan() || cut != shown, "{shown} {painted}"),
                    None => assert_eq!(fitted, shown, "{shown} {painted}"),
                }
            }
        }
        assert_eq!(overhang(320.0, 40.0), Some(40.0));
        assert_eq!(overhang(40.0, 320.0), None);
        assert_eq!(overhang(40.0, 0.0), Some(0.0));
        assert_eq!(overhang(-3.0, 40.0), Some(0.0));
    }
}
