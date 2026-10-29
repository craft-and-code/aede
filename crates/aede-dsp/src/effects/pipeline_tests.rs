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
