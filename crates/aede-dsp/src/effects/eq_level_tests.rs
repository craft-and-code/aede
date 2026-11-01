use crate::{
    effects::{Pipeline, Profile},
    equalizer::{Band, FilterKind},
};
fn profile(gain: f32) -> Profile {
    let mut p = Profile::default();
    p.equalizer.enabled = true;
    p.equalizer.band_count = 1;
    p.equalizer.bands[0] = Band {
        enabled: true,
        kind: FilterKind::LowShelf,
        frequency_hz: 10000.,
        gain_db: gain,
        q: 0.707,
    };
    p.equalizer_compensation = true;
    p
}
#[test]
fn fixed_compensation_is_bounded_neutral_on_bypass_and_opposes_the_response_energy_change() {
    for rate in [8000, 48000, 384000] {
        let mut p = profile(6.);
        p.equalizer.bands[0].frequency_hz = rate as f32 / 4.;
        assert!(p.equalizer_compensation_db(rate).unwrap() < 0.);
        p.equalizer.bands[0].gain_db = -6.;
        assert!(p.equalizer_compensation_db(rate).unwrap() > 0.);
        p.equalizer.enabled = false;
        assert_eq!(p.equalizer_compensation_db(rate).unwrap(), 0.);
    }
    let p = profile(24.);
    assert!((-12. ..=0.).contains(&p.equalizer_compensation_db(48000).unwrap()));
}
#[test]
fn compensation_is_a_constant_stereo_linked_gain_without_block_dependent_pumping() {
    let mut p = profile(6.);
    let gain = 10_f32.powf(p.equalizer_compensation_db(48000).unwrap() / 20.);
    let input: Vec<_> = (0..4096)
        .map(|i| {
            [
                (i as f32 * 0.137).sin() * 0.01,
                (i as f32 * 0.291).cos() * 0.02,
            ]
        })
        .collect();
    let render = |profile: &Profile, block: usize| {
        let mut processor = Pipeline::new(48000, profile).unwrap();
        let mut out = Vec::new();
        for chunk in input.chunks(block) {
            out.extend_from_slice(processor.push(chunk).unwrap());
        }
        out.extend_from_slice(processor.finish().unwrap());
        out
    };
    let compensated = render(&p, 31);
    assert_eq!(compensated, render(&p, 777));
    p.equalizer_compensation = false;
    let raw = render(&p, 1024);
    for (a, b) in compensated.iter().flatten().zip(raw.iter().flatten()) {
        assert!((*a - *b * gain).abs() < 1e-7);
    }
    p.equalizer_compensation = true;
    let base = p.filter_bound(48000).unwrap();
    assert!(base >= 1.);
    let mut empty = Pipeline::new(48000, &p).unwrap();
    assert!(empty.finish().unwrap().is_empty());
}
#[test]
fn estimated_compensation_restores_the_rms_of_an_independent_equal_log_tone_reference() {
    let profile = profile(6.);
    let mut processor = Pipeline::new(48000, &profile).unwrap();
    let frequencies = [
        25., 50., 100., 200., 400., 800., 1600., 3200., 6400., 12800.,
    ];
    let input: Vec<_> = (0..48000)
        .map(|n| {
            let value = frequencies
                .iter()
                .map(|f| (std::f64::consts::TAU * f * n as f64 / 48000.).sin() * 0.01)
                .sum::<f64>() as f32;
            [value, value]
        })
        .collect();
    let output = processor.push(&input).unwrap();
    let energy = |frames: &[[f32; 2]]| {
        frames[4800..]
            .iter()
            .map(|f| f64::from(f[0]).powi(2))
            .sum::<f64>()
    };
    let difference = 10. * (energy(output) / energy(&input)).log10();
    assert!(
        difference.abs() < 0.5,
        "reference RMS difference: {difference} dB"
    );
}
