use super::*;
use crate::room::Point;
fn measurement(offset: f64) -> Measurement {
    Measurement::new(
        (0..513)
            .map(|i| {
                let hz = 20. * 1000_f64.powf(f64::from(i) / 512.);
                let peak = 8. * (-((hz / 250.).log2() / 0.45).powi(2)).exp();
                Point {
                    hz,
                    db: offset + peak,
                }
            })
            .collect(),
    )
    .unwrap()
}
#[test]
fn unresolved_correction_intervals_cannot_publish_an_empty_preview() {
    let target = Target {
        low_hz: 201.,
        high_hz: 201.001,
        ..Default::default()
    };
    assert!(design(&measurement(0.), target, 48000).is_err());
}
#[test]
fn correction_is_offset_invariant_bounded_and_improves_an_independent_room_peak() {
    let a = design(&measurement(75.), Target::default(), 48000).unwrap();
    let b = design(&measurement(0.), Target::default(), 48000).unwrap();
    assert_eq!(a.equalizer.band_count, b.equalizer.band_count);
    for (a, b) in a.equalizer.bands.iter().zip(&b.equalizer.bands) {
        assert!((a.frequency_hz - b.frequency_hz).abs() < 1e-9);
        assert!((a.gain_db - b.gain_db).abs() < 1e-9);
        assert!((a.q - b.q).abs() < 1e-9);
        assert_eq!((a.kind, a.enabled), (b.kind, b.enabled));
    }
    let before = a.measured_db.iter().map(|v| v * v).sum::<f64>();
    let after = a.predicted_db.iter().map(|v| v * v).sum::<f64>();
    assert!(after < before * 0.5, "before {before}, after {after}");
    assert!(
        a.equalizer
            .bands
            .iter()
            .filter(|b| b.enabled)
            .all(|b| b.gain_db >= -12. && b.gain_db <= 3.)
    );
}

#[test]
fn fitting_does_not_boost_a_deep_room_null_and_refuses_missing_coverage() {
    let measured = Measurement::new(
        (0..513)
            .map(|i| {
                let hz = 20. * 1000_f64.powf(f64::from(i) / 512.);
                Point {
                    hz,
                    db: 70. - 24. * (-((hz / 100.).log2() / 0.25).powi(2)).exp(),
                }
            })
            .collect(),
    )
    .unwrap();
    let result = design(
        &measured,
        Target {
            max_boost_db: 6.,
            ..Default::default()
        },
        48000,
    )
    .unwrap();
    assert!(result.excluded_boost_bins > 0);
    let response = result.equalizer.frequency_response(48000, 256).unwrap();
    for (i, hz) in response.frequencies_hz.iter().enumerate() {
        if (90. ..=110.).contains(hz) {
            assert!(response.channels[0].sum_db[i] <= 0.1);
        }
    }
    assert!(
        design(
            &measured,
            Target {
                high_hz: 20001.,
                ..Default::default()
            },
            48000
        )
        .is_err()
    );
    let short = Measurement::new(
        (0..32)
            .map(|i| Point {
                hz: 100. + f64::from(i) * 10.,
                db: 0.,
            })
            .collect(),
    )
    .unwrap();
    assert_eq!(
        design(&short, Target::default(), 48000).unwrap_err(),
        Error::Coverage
    );
}
