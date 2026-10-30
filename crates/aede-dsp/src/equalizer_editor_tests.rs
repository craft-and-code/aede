use super::*;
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
