use super::*;
fn hex(value: &str) -> Vec<u8> {
    value
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}
#[test]
fn hap_srp_matches_an_independent_synthetic_sha512_3072_reference_and_verifies_the_server() {
    // Synthetic deterministic vector, independently computed with Python integer/hashlib operations.
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("test-vectors.json")).unwrap();
    let get = |key| hex(fixture[key].as_str().unwrap());
    let proof =
        SrpProof::new(&get("private"), &get("salt"), &get("server_public"), "1234").unwrap();
    assert_eq!(proof.public, get("client_public"));
    assert_eq!(proof.key, get("key"));
    assert_eq!(proof.proof, get("client_proof"));
    proof.verify(&get("server_proof")).unwrap();
    assert!(proof.verify(&[0; 64]).is_err());
    assert!(SrpProof::new(&get("private"), &get("salt"), &[0; 384], "1234").is_err());
}
#[test]
fn hap_frames_authenticate_length_direction_order_and_counters() {
    let mut sender = Channel::new([1; 32], [2; 32]);
    let mut receiver = Channel::new([2; 32], [1; 32]);
    let message = vec![42; 3000];
    let encoded = sender.encode(&message).unwrap();
    let mut at = 0;
    let mut decoded = Vec::new();
    while at < encoded.len() {
        let header: [u8; 2] = encoded[at..at + 2].try_into().unwrap();
        let len = usize::from(u16::from_le_bytes(header)) + 16;
        decoded.extend(
            receiver
                .decode(header, &encoded[at + 2..at + 2 + len])
                .unwrap(),
        );
        at += 2 + len;
    }
    assert_eq!(decoded, message);
    assert!(receiver.decode([0, 4], &encoded[2..1042]).is_err());
    sender.sent = u64::MAX;
    assert!(sender.encode(b"x").is_err());
    assert!(receiver.decode([0xff, 0xff], &[]).is_err());
    let signed = sign(&[3; 32], b"receiver identity").unwrap();
    let key = public(&[3; 32]).unwrap();
    verify(&key, b"receiver identity", &signed).unwrap();
    assert!(verify(&key, b"another identity", &signed).is_err());
}
