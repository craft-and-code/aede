use super::*;
struct Key([u8; 32]);
impl KeyStore for Key {
    fn key(&self, _: bool) -> Result<[u8; 32], String> {
        Ok(self.0)
    }
}
#[test]
fn secrets_are_authenticated_randomized_and_bound_to_their_owner() {
    let codec = Codec::new(Arc::new(Key([42; 32])));
    let first = codec
        .seal("account:alice", b"fictional-provider-token")
        .unwrap();
    let second = codec
        .seal("account:alice", b"fictional-provider-token")
        .unwrap();
    assert_ne!(first, second);
    assert!(
        !first
            .windows(24)
            .any(|window| window == b"fictional-provider-token")
    );
    assert_eq!(
        codec.open("account:alice", &first).unwrap(),
        b"fictional-provider-token"
    );
    assert!(codec.open("account:bob", &first).is_err());
    assert!(
        Codec::new(Arc::new(Key([43; 32])))
            .open("account:alice", &first)
            .is_err()
    );
    for end in 0..OVERHEAD {
        assert!(codec.open("account:alice", &first[..end]).is_err());
    }
    let mut damaged = first;
    *damaged.last_mut().unwrap() ^= 1;
    assert!(codec.open("account:alice", &damaged).is_err());
}
#[test]
fn opening_never_creates_a_replacement_master_key() {
    struct Missing;
    impl KeyStore for Missing {
        fn key(&self, create: bool) -> Result<[u8; 32], String> {
            assert!(
                !create,
                "opening an existing secret must not create a new master key"
            );
            Err("fixture missing key".into())
        }
    }
    let bytes = Codec::new(Arc::new(Key([42; 32])))
        .seal("owner", b"private")
        .unwrap();
    assert!(Codec::new(Arc::new(Missing)).open("owner", &bytes).is_err());
}
