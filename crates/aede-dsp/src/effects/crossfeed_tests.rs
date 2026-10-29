use super::*;
#[test]
fn bypass_is_exact_and_reference_dc_feed_is_45_db_with_unity_mono_sum() {
    let mut bypass = Crossfeed::new(48000, 0.).unwrap();
    let mut signal = [[0.125, -0.5]; 32];
    bypass.process(&mut signal).unwrap();
    assert_eq!(signal, [[0.125, -0.5]; 32]);
    for rate in [8000, 44100, 48000, 96000, 192000] {
        let mut c = Crossfeed::new(rate, 1.).unwrap();
        let mut signal = vec![[1., 0.]; rate as usize / 10];
        c.process(&mut signal).unwrap();
        let last = signal.last().unwrap();
        assert!((20. * (last[1] / last[0]).log10() + 4.5).abs() < 0.0001);
        assert!((last[0] + last[1] - 1.).abs() < 1e-6);
        assert!(
            signal
                .iter()
                .flatten()
                .all(|v| f64::from(v.abs()) <= Crossfeed::peak_bound(1.))
        );
    }
}
