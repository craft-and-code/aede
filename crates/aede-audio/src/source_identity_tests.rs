use super::*;
#[test]
fn a_profile_source_cannot_be_replaced_under_a_retained_seek_gain() {
    let wave = crate::test_support::Wave::new(&[0.1, 0.2], 1);
    let identity = Identity::capture(&wave.0).unwrap();
    identity.check(&wave.0).unwrap();
    std::fs::write(&wave.0, b"different source").unwrap();
    assert!(identity.check(&wave.0).is_err());
}
