use super::*;
#[test]
fn partitioned_convolution_matches_direct_stereo_reference_and_keeps_the_final_tail() {
    let input: Vec<_> = (0..1501)
        .map(|i| [(i as f32 * 0.17).sin() * 0.2, (i as f32 * 0.23).cos() * 0.1])
        .collect();
    let ir: Vec<_> = (0..777)
        .flat_map(|i| {
            let a = (-0.005 * i as f32).exp() * 0.01;
            [a, if i % 2 == 0 { a } else { -a }]
        })
        .collect();
    let impulse = Arc::new(Impulse::new(48000, 2, &ir).unwrap());
    let mut reference = vec![[0_f64; 2]; input.len() + impulse.frames() - 1];
    for (i, x) in input.iter().enumerate() {
        for (k, h) in impulse.taps.iter().enumerate() {
            for ch in 0..2 {
                reference[i + k][ch] += f64::from(x[ch]) * f64::from(h[ch]);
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
            assert!((f64::from(a[ch]) - b[ch]).abs() < 1e-7);
        }
    }
}
#[test]
fn identity_and_invalid_input_do_not_change_signal_or_state() {
    let ir = Arc::new(Impulse::new(48000, 1, &[1.]).unwrap());
    let mut c = Convolver::new(ir);
    let x = [[0.125, -0.375], [0., 1.]];
    assert!(c.push(&[[f32::NAN, 0.]]).is_err());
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
                        f64::from(v[0]),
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
