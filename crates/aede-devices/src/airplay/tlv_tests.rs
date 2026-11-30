use super::*;
#[test]
fn fragments_are_reassembled_and_malformed_or_ambiguous_fields_are_refused() {
    let data = vec![42; 768];
    let bytes = encode(&[(3, &data), (6, &[2])]).unwrap();
    assert_eq!(reply(&bytes, 2).unwrap()[&3], data);
    for bad in [
        vec![3],
        vec![3, 2, 1],
        vec![3, 1, 4, 3, 1, 5],
        vec![3, 0, 3, 0],
        vec![1; MAX + 1],
    ] {
        assert!(decode(&bad).is_err());
    }
    assert!(reply(&[6, 1, 4], 2).is_err());
    assert!(reply(&[6, 1, 2, 7, 1, 2], 2).is_err());
    assert!(encode(&[(3, &[1]), (3, &[2])]).is_err());
}
