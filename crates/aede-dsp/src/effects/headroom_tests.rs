use super::*;
#[test]
fn measured_peak_reserves_only_needed_gain_and_retains_dynamics() {
    let p = 10_f32.powf(0.8 / 20.);
    assert!((preventive_headroom(Some(p), -1., 0., 1.).unwrap().gain_db + 1.8).abs() < 0.00001);
    assert_eq!(
        preventive_headroom(Some(0.1), -1., 0., 1.).unwrap().gain_db,
        0.
    );
    assert_eq!(
        preventive_headroom(None, -1., 0., 1.).unwrap(),
        Headroom {
            gain_db: -1.,
            measured: false
        }
    );
    assert!((preventive_headroom(Some(1.), -1., 6., 2.).unwrap().gain_db + 13.0206).abs() < 0.0001);
    assert!(preventive_headroom(Some(f32::NAN), -1., 0., 1.).is_err());
}
