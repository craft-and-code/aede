use super::*;
#[test]
fn partitioned_convolution_matches_direct_stereo_reference_and_keeps_the_final_tail() {
    let input: Vec<_> = (0..1501)
        .map(|i| [(i as f64 * 0.17).sin() * 0.2, (i as f64 * 0.23).cos() * 0.1])
        .collect();
    let ir: Vec<_> = (0..777)
        .flat_map(|i| {
            let a = (-0.005 * i as f64).exp() * 0.01;
            [a, if i % 2 == 0 { a } else { -a }]
        })
        .collect();
    let impulse = Arc::new(Impulse::new(48000, 2, &ir).unwrap());
    let mut reference = vec![[0_f64; 2]; input.len() + impulse.frames() - 1];
    for (i, x) in input.iter().enumerate() {
        for (k, h) in impulse.taps.iter().enumerate() {
            for ch in 0..2 {
                reference[i + k][ch] += x[ch] * h[ch];
            }
        }
    }
    let render = |size| {
        let mut c = Convolver::new(impulse.clone());
        let mut out = Vec::new();
        for part in input.chunks(size) {
            out.extend_from_slice(c.push(part).unwrap());
        }
        out.extend_from_slice(c.finish().unwrap());
        assert!(c.finish().unwrap().is_empty());
        out
    };
    let out = render(197);
    assert_eq!(out.len(), reference.len());
    assert_eq!(out, render(1000));
    for (a, b) in out.iter().zip(reference) {
        for ch in 0..2 {
            assert!((a[ch] - b[ch]).abs() < 1e-7);
        }
    }
}
#[test]
fn identity_and_invalid_input_do_not_change_signal_or_state() {
    let ir = Arc::new(Impulse::new(48000, 1, &[1.]).unwrap());
    let mut c = Convolver::new(ir);
    let x = [[0.125, -0.375], [0., 1.]];
    assert!(c.push(&[[f64::NAN, 0.]]).is_err());
    assert_eq!(c.push(&x).unwrap(), x);
    assert!(c.finish().unwrap().is_empty());
    assert!(Impulse::new(48000, 3, &[1., 1., 1.]).is_err());
    assert!(Impulse::new(48000, 1, &vec![0.; MAX_TAPS + 1]).is_err());
}

#[test]
fn adapting_an_impulse_preserves_dc_gain_and_physical_frequency_response() {
    let original = Arc::new(Impulse::new(44100, 1, &[0.5, 0.25, 0.125]).unwrap());
    let adapted = original.at_rate(48000).unwrap();
    let response = |ir: &Impulse, hz: f64| {
        ir.taps
            .iter()
            .enumerate()
            .fold(
                rustfft::num_complex::Complex::<f64>::default(),
                |sum, (n, v)| {
                    sum + rustfft::num_complex::Complex::from_polar(
                        v[0],
                        -std::f64::consts::TAU * hz * n as f64 / f64::from(ir.rate),
                    )
                },
            )
            .norm()
    };
    for hz in [0., 1000., 5000., 10000.] {
        assert!(
            (response(&original, hz) - response(&adapted, hz)).abs() < 0.003,
            "{hz}: {} / {}",
            response(&original, hz),
            response(&adapted, hz)
        );
    }
}

#[test]
fn adapting_an_impulse_preserves_its_source_layout() {
    for (channels, samples) in [
        (1, &[0.5][..]),
        (1, &[0.5, 0.25][..]),
        (2, &[0.5, -0.5][..]),
        (2, &[0.5, -0.5, 0.25, -0.25][..]),
    ] {
        let impulse = Arc::new(Impulse::new(48000, channels, samples).unwrap());
        for rate in [32000, 96000] {
            let adapted = impulse.at_rate(rate).unwrap();
            assert_eq!(adapted.channels(), channels);
            for &[left, right] in adapted.coefficients() {
                assert_eq!(right, if channels == 1 { left } else { -left });
            }
        }
    }
}

#[test]
fn reducing_the_impulse_rate_rejects_ultrasonic_aliases_and_keeps_the_passband() {
    for (source_rate, output_rate, pass_hz, stop_hz) in [
        (96000, 48000, 20000., 28000.),
        (384000, 8000, 1000., 25000.),
    ] {
        let length = source_rate as usize / 20;
        let impulse = |hz: f64| {
            let samples: Vec<_> = (0..length)
                .map(|index| {
                    let position = std::f64::consts::TAU * index as f64;
                    let window = 0.5 - 0.5 * (position / length as f64).cos();
                    window * (position * hz / f64::from(source_rate)).cos()
                })
                .collect();
            Arc::new(Impulse::new(source_rate, 1, &samples).unwrap())
        };
        let magnitude = |impulse: &Impulse| {
            impulse
                .coefficients()
                .iter()
                .enumerate()
                .map(|(index, tap)| {
                    Complex::from_polar(
                        tap[0],
                        -std::f64::consts::TAU * pass_hz * index as f64
                            / f64::from(impulse.sample_rate()),
                    )
                })
                .sum::<Complex<f64>>()
                .norm()
        };
        let passband = impulse(pass_hz);
        let reference = magnitude(&passband);
        let pass_gain = magnitude(&passband.at_rate(output_rate).unwrap()) / reference;
        let alias = magnitude(&impulse(stop_hz).at_rate(output_rate).unwrap()) / reference;
        assert!(
            alias < 0.001,
            "{source_rate} -> {output_rate}, aliased amplitude {alias}"
        );
        assert!(
            (pass_gain - 1.).abs() < 0.002,
            "{source_rate} -> {output_rate}, passband gain {pass_gain}"
        );
    }
}
