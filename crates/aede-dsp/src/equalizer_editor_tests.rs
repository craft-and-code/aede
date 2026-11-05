use super::*;
#[test]
fn keyboard_frequency_edits_follow_parameter_bounds_instead_of_the_visible_grid() {
    let mut p = EqualizerProfile {
        enabled: true,
        ..Default::default()
    };
    p.bands[0].frequency_hz = 30000.;
    p.bands[0].gain_db = 3.;
    for (direction, ratio) in [
        (PointDirection::Right, 2_f64.powf(1. / 12.)),
        (PointDirection::Left, 2_f64.powf(-1. / 12.)),
    ] {
        let changed = p
            .edit_point(
                192000,
                0,
                0,
                PointEdit::Key {
                    direction,
                    fine: false,
                    adjust_q: false,
                },
            )
            .unwrap();
        assert!((f64::from(changed.bands[0].frequency_hz) - 30000. * ratio).abs() < 0.01);
        assert_eq!(changed.bands[0].gain_db, 3.);
        assert_eq!(changed.bands[0].q, p.bands[0].q);
        assert!(changed.point_handles(192000, 0).unwrap()[0].clipped);
    }
    p.bands[0].frequency_hz = 96000.;
    assert_eq!(
        p.edit_point(
            384000,
            0,
            0,
            PointEdit::Key {
                direction: PointDirection::Right,
                fine: false,
                adjust_q: false,
            }
        )
        .unwrap()
        .bands[0]
            .frequency_hz,
        96000.
    );
    p.bands[0].frequency_hz = 23000.;
    assert!(
        p.edit_point(
            48000,
            0,
            0,
            PointEdit::Key {
                direction: PointDirection::Right,
                fine: false,
                adjust_q: false,
            }
        )
        .is_err()
    );
    assert_eq!(p.bands[0].frequency_hz, 23000.);
}
#[test]
fn normalized_positions_use_log_frequency_and_the_requested_gain_without_touching_q() {
    let p = EqualizerProfile {
        enabled: true,
        ..Default::default()
    };
    let changed = p
        .edit_point(
            48000,
            0,
            0,
            PointEdit::Position {
                x: Some(0.5),
                y: Some(0.25),
            },
        )
        .unwrap();
    assert!((f64::from(changed.bands[0].frequency_hz) - (10_f64 * 20000.).sqrt()).abs() < 0.001);
    assert_eq!(changed.bands[0].gain_db, 12.);
    assert_eq!(changed.bands[0].q, p.bands[0].q);
    assert_eq!(changed.bands[1..], p.bands[1..]);
    let clipped = p
        .edit_point(
            8000,
            0,
            0,
            PointEdit::Position {
                x: Some(4.),
                y: Some(-2.),
            },
        )
        .unwrap();
    assert!(clipped.bands[0].frequency_hz < 4000.);
    assert_eq!(clipped.bands[0].gain_db, 24.);
    assert!(
        p.edit_point(
            48000,
            0,
            0,
            PointEdit::Position {
                x: Some(f64::NAN),
                y: None
            }
        )
        .is_err()
    );
}
#[test]
fn graphic_centres_and_q_are_fixed_and_right_edits_preserve_the_left() {
    let mut p = EqualizerProfile {
        enabled: true,
        mode: Mode::Graphic31,
        ..Default::default()
    };
    let gain = p
        .edit_point(
            48000,
            0,
            17,
            PointEdit::Position {
                x: None,
                y: Some(0.375),
            },
        )
        .unwrap();
    assert_eq!(gain.graphic.third[17], 6.);
    assert_eq!(gain.bands, p.bands);
    assert!(
        p.edit_point(
            48000,
            0,
            17,
            PointEdit::Position {
                x: Some(0.3),
                y: None
            }
        )
        .is_err()
    );
    assert!(
        p.edit_point(
            48000,
            0,
            17,
            PointEdit::Key {
                direction: PointDirection::Up,
                fine: false,
                adjust_q: true
            }
        )
        .is_err()
    );
    assert!(
        p.edit_point(
            48000,
            1,
            0,
            PointEdit::Position {
                x: None,
                y: Some(0.4)
            }
        )
        .is_err()
    );
    p.right = Some(Box::new(EqualizerProfile {
        enabled: true,
        ..Default::default()
    }));
    p.channels_linked = false;
    let right = p
        .edit_point(
            48000,
            1,
            0,
            PointEdit::Key {
                direction: PointDirection::Up,
                fine: false,
                adjust_q: false,
            },
        )
        .unwrap();
    assert_eq!(right.graphic, p.graphic);
    assert_eq!(right.right.unwrap().bands[0].gain_db, 0.5);
}
#[test]
fn unsupported_axes_indices_and_active_nyquist_fail_atomically() {
    let mut p = EqualizerProfile::default();
    p.bands[0].kind = super::super::FilterKind::Notch;
    assert!(
        p.edit_point(
            48000,
            0,
            0,
            PointEdit::Position {
                x: None,
                y: Some(0.5)
            }
        )
        .is_err()
    );
    assert!(
        p.edit_point(
            48000,
            0,
            99,
            PointEdit::Position {
                x: Some(0.5),
                y: None
            }
        )
        .is_err()
    );
    let q = p
        .edit_point(
            48000,
            0,
            0,
            PointEdit::Key {
                direction: PointDirection::Up,
                fine: true,
                adjust_q: true,
            },
        )
        .unwrap();
    assert!((f64::from(q.bands[0].q) - 2_f64.powf(1. / 120.)).abs() < 1e-6);
    p.enabled = true;
    p.band_count = 8;
    p.bands.resize(8, Band::default());
    p.bands[7].frequency_hz = 12000.;
    p.bands[7].gain_db = 2.;
    assert!(
        p.edit_point(
            8000,
            0,
            0,
            PointEdit::Position {
                x: Some(0.5),
                y: None
            }
        )
        .is_err()
    );
}

#[test]
fn width_handles_roundtrip_q_and_never_move_frequency_or_gain() {
    let mut p = EqualizerProfile {
        enabled: true,
        ..Default::default()
    };
    p.bands[0].frequency_hz = 1000.;
    p.bands[0].gain_db = 6.;
    p.bands[0].q = 2.;
    let h = p.point_handles(48000, 0).unwrap()[0];
    for (x, right) in [(h.q_left.unwrap(), false), (h.q_right.unwrap(), true)] {
        let restored = p
            .edit_point(48000, 0, 0, PointEdit::Width { x, right })
            .unwrap();
        assert!((restored.bands[0].q - 2.).abs() < 1e-5);
        assert_eq!(restored.bands[0].frequency_hz, 1000.);
        assert_eq!(restored.bands[0].gain_db, 6.);
        let changed = p
            .edit_point(
                48000,
                0,
                0,
                PointEdit::Width {
                    x: (x + h.x) * 0.5,
                    right,
                },
            )
            .unwrap();
        assert!(changed.bands[0].q > p.bands[0].q);
    }
    assert!(
        p.edit_point(
            48000,
            1,
            0,
            PointEdit::Width {
                x: 0.5,
                right: true
            }
        )
        .is_err()
    );
    assert!(
        p.edit_point(
            48000,
            0,
            0,
            PointEdit::Width {
                x: f64::NAN,
                right: true
            }
        )
        .is_err()
    );
    p.mode = Mode::Graphic10;
    assert!(
        p.point_handles(48000, 0)
            .unwrap()
            .iter()
            .all(|h| h.q_left.is_none() && h.q_right.is_none())
    );
    assert!(
        p.edit_point(
            48000,
            0,
            0,
            PointEdit::Width {
                x: 0.5,
                right: true
            }
        )
        .is_err()
    );
}

#[test]
fn vector_curve_points_add_and_follow_the_actual_sum_including_overlapping_filters() {
    let mut profile = EqualizerProfile::default();
    profile.bands[0] = Band::new(crate::equalizer::FilterKind::Bell, 447.2136, 3., 1.).unwrap();
    let profile = profile.add_curve_point(48000, 0, 0.5, 0.375).unwrap();
    assert!(profile.enabled);
    assert_eq!(profile.band_count, 7);
    let handles = profile.curve_handles(48000, 0).unwrap();
    assert!((handles[6].y - 0.375).abs() < 1e-5);
    let moved = profile
        .edit_curve_point(
            48000,
            0,
            6,
            PointEdit::Position {
                x: None,
                y: Some(0.6),
            },
        )
        .unwrap();
    assert!((moved.curve_handles(48000, 0).unwrap()[6].y - 0.6).abs() < 1e-5);
    assert!(moved.add_curve_point(48000, 0, f64::NAN, 0.5).is_err());
    let mut full = moved;
    full.band_count = 32;
    full.bands.resize(32, Band::default());
    assert!(full.add_curve_point(48000, 0, 0.5, 0.5).is_err());
}

#[test]
fn curve_addition_refuses_inconsistent_public_band_storage_without_panicking() {
    let profile = EqualizerProfile {
        band_count: 4,
        bands: vec![],
        ..Default::default()
    };
    assert!(profile.add_curve_point(48000, 0, 0.5, 0.5).is_err());
}
