use super::*;
use std::f64::consts::TAU;

fn tone(
    meter: &mut TypeIiPpm,
    rate: u32,
    hz: f64,
    milliseconds: f64,
    amplitude: f64,
    phase: f64,
) -> [f32; 2] {
    let mut highest = [0_f32; 2];
    for frame in 0..(f64::from(rate) * milliseconds / 1000.).round() as u32 {
        let x = (amplitude * (TAU * hz * f64::from(frame) / f64::from(rate) + phase).sin()) as f32;
        meter.push([x, -x * 0.5]);
        for (held, current) in highest.iter_mut().zip(meter.levels()) {
            *held = held.max(current);
        }
    }
    highest
}

fn db(level: f32) -> f32 {
    20. * level.log10()
}

#[test]
fn published_normal_mode_tone_bursts_pass_at_multiple_pcm_clocks_and_phases() {
    // EBU Tech 3205 table 2, relative to the continuous +8 dB reference tone.
    for rate in [44_100, 48_000, 96_000, 192_000] {
        for phase in [0., 0.41, TAU / 4.] {
            for (ms, hz, target, tolerance) in [
                (100., 5000., 0., 0.5),
                (10., 5000., -2., 0.5),
                (5., 5000., -4., 0.75),
                (1.5, 5000., -9., 1.),
                (0.5, 10_000., -17., 2.),
            ] {
                let levels = tone(&mut TypeIiPpm::new(rate), rate, hz, ms, 0.3, phase);
                let measured = db(levels[0] / 0.3);
                assert!(
                    (measured - target).abs() <= tolerance,
                    "{rate} Hz / {phase} radians / {ms} ms: {measured} dB (target {target})"
                );
                assert!((levels[0] * 0.5 - levels[1]).abs() < 1e-6);
            }
        }
    }
}

#[test]
fn alignment_tone_reaches_the_reference_and_loses_24_db_in_2_8_seconds() {
    for rate in [44_100, 48_000, 192_000] {
        let mut meter = TypeIiPpm::new(rate);
        let alignment = 10_f64.powf(-18. / 20.);
        for relative in [-12., -8., -4., 0., 4., 8., 12.] {
            meter.reset();
            let amplitude = alignment * 10_f64.powf(relative / 20.);
            let peak = tone(&mut meter, rate, 1000., 250., amplitude, 0.)[0];
            assert!((db(peak) + 18. - relative as f32).abs() < 0.3);
        }
        let start = meter.levels()[0];
        for _ in 0..rate * 28 / 10 {
            meter.push([0., 0.]);
        }
        assert!((db(meter.levels()[0] / start) + 24.).abs() < 0.05);
        meter.reset();
        meter.push([f32::NAN, f32::INFINITY]);
        assert_eq!(meter.levels(), [0., 0.]);
    }
}

#[test]
fn a_100_microsecond_pulse_is_at_least_10_db_below_a_1_millisecond_pulse() {
    let rate = 48_000;
    let peak = |frames| {
        let mut meter = TypeIiPpm::new(rate);
        for _ in 0..frames {
            meter.push([0.75, 0.]);
        }
        meter.levels()[0]
    };
    assert!(db(peak(5) / peak(48)) < -10.);
}

#[test]
fn calibrated_detector_does_not_indicate_more_than_full_scale_for_bounded_pcm() {
    let mut meter = TypeIiPpm::new(48_000);
    for frame in 0..24_000 {
        let sign = if frame % 24 < 12 { 1. } else { -1. };
        meter.push([sign, sign * 0.5]);
    }
    let [left, right] = meter.levels();
    assert_eq!(left, 1.);
    assert!((0.5..0.52).contains(&right));
}
