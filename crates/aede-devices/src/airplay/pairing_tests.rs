use super::*;
#[test]
fn credential_documents_are_bounded_and_debug_never_exposes_secret_material() {
    let data = Data {
        version: 1,
        client_id: b"test-client".to_vec(),
        seed: [3; 32],
        server_id: b"test-receiver".to_vec(),
        server_key: [4; 32],
    };
    let credentials = Credentials { data };
    let raw = credentials.to_bytes().unwrap();
    assert_eq!(
        Credentials::from_bytes(&raw).unwrap().to_bytes().unwrap(),
        raw
    );
    assert_eq!(format!("{credentials:?}"), "AirPlayCredentials(<redacted>)");
    assert!(Credentials::from_bytes(&vec![0; 4097]).is_err());
    assert!(Credentials::from_bytes(b"{}").is_err());
}
