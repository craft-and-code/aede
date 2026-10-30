use super::*;
#[test]
fn profile_is_continuous_across_track_cuts_and_drains_the_convolution_tail_once() {
    let mut ir = vec![0.; 777];
    ir[0] = 1.;
    ir[776] = 0.1;
    let profile = Profile {
        ceiling_db: Some(-1.),
        crossfeed: 0.5,
        impulse: Some(Arc::new(Impulse::new(48000, 1, &ir).unwrap())),
    };
    let input: Vec<_> = (0..6000)
        .map(|n| [(n as f32 * 0.17).sin() * 0.25, 0.])
        .collect();
    let render = |block| {
        let mut p = Pipeline::new(48000, &profile).unwrap();
        let mut out = Vec::new();
        for part in input.chunks(block) {
            out.extend_from_slice(p.push(part).unwrap());
        }
        out.extend_from_slice(p.finish().unwrap());
        assert!(p.finish().unwrap().is_empty());
        out
    };
    assert_eq!(render(197), render(1000));
    assert_eq!(render(197).len(), input.len() + 776);
}

#[test]
fn empty_and_short_programmes_keep_exact_frames_with_effects_at_high_listening_clocks() {
    for rate in [8000, 88200, 176400, 352800, 384000] {
        let impulse = Arc::new(Impulse::new(48000, 1, &[0.5, 0.2, 0.125]).unwrap());
        let tail = impulse.at_rate(rate).unwrap().frames() - 1;
        let profile = Profile {
            ceiling_db: Some(-1.),
            crossfeed: 0.5,
            impulse: Some(impulse),
        };
        let mut empty = Pipeline::new(rate, &profile).unwrap();
        assert!(empty.push(&[]).unwrap().is_empty());
        assert!(
            empty.finish().unwrap().is_empty(),
            "{rate}: buffering cannot invent an empty programme"
        );
        assert!(empty.finish().unwrap().is_empty());
        assert_eq!(empty.push(&[[0.; 2]]), Err(Error::Finished));
        let input: Vec<_> = (0..17)
            .map(|n| {
                [
                    (n as f32 * 0.17).sin() * 0.1,
                    (n as f32 * 0.23).cos() * 0.05,
                ]
            })
            .collect();
        let render = |block, reject_invalid| {
            let mut pipeline = Pipeline::new(rate, &profile).unwrap();
            let mut out = Vec::new();
            for part in input.chunks(block) {
                if reject_invalid {
                    for invalid in [f32::NAN, f32::INFINITY, 1e13] {
                        assert_eq!(pipeline.push(&[[invalid, 0.]]), Err(Error::InvalidPcm));
                    }
                }
                out.extend_from_slice(pipeline.push(part).unwrap());
            }
            out.extend_from_slice(pipeline.finish().unwrap());
            assert!(pipeline.finish().unwrap().is_empty());
            out
        };
        let expected = render(input.len(), false);
        assert_eq!(
            expected.len(),
            input.len() + tail,
            "{rate}: only causal FIR tail extends a source"
        );
        assert_eq!(
            render(3, true),
            expected,
            "{rate}: refused input and block boundaries cannot advance valid PCM"
        );
        assert!(
            expected
                .iter()
                .flatten()
                .all(|v| v.is_finite() && v.abs() < 1.)
        );
    }
}
