use super::*;
#[test]
fn independent_channel_balance_is_never_flattened_by_a_master_request() {
    assert_eq!(equal_pair([0.4, 0.4]).unwrap().unwrap().scalar, 0.4);
    assert!(equal_pair([0.4, 0.3]).unwrap().is_none());
    assert!(equal_pair([f32::NAN, f32::NAN]).is_err());
    assert!(equal_pair([1.1, 1.1]).is_err());
    assert_eq!(equal_pair([0., 0.]).unwrap().unwrap().scalar, 0.);
}
