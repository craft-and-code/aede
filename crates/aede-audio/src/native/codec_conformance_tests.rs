//! Original vectors exercising public reference-library format contracts.
use super::tests::fixture;
use super::*;

#[test]
fn wavpack_float_exponents_are_adapted_to_normalized_pcm() {
    let path = fixture("float32-norm142.wv");
    let before = fs::read(&path).unwrap();
    let mut decoder = Decoder::open(&path).unwrap().unwrap();
    assert_eq!(decoder.info().frames, Some(4));
    assert_eq!(decoder.info().bits, None);
    assert_eq!(
        decoder.next_chunk().unwrap().unwrap(),
        [0.5, -0.5, 0.25, -0.25]
    );
    assert!(decoder.next_chunk().unwrap().is_none());
    assert_eq!(fs::read(path).unwrap(), before);
}
