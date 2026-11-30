use super::*;
#[test]
fn the_controller_accepts_only_the_callers_local_capability_hls_url_and_actual_readiness() {
    let bind = "192.168.1.2".parse().unwrap();
    validate_url(
        bind,
        "http://192.168.1.2:5432/private-capability/index.m3u8",
    )
    .unwrap();
    for url in [
        "https://192.168.1.2:5432/x/index.m3u8",
        "http://8.8.8.8:5432/x/index.m3u8",
        "http://192.168.1.2/x/index.m3u8",
        "http://192.168.1.2:5432/x/index.m3u8?token=secret",
    ] {
        assert!(validate_url(bind, url).is_err());
    }
    assert!(!playing(&dictionary([])).unwrap());
    assert!(!playing(&dictionary([("rate", plist::Value::Real(1.0))])).unwrap());
    assert!(
        playing(&dictionary([
            ("rate", plist::Value::Real(1.0)),
            ("readyToPlay", true.into())
        ]))
        .unwrap()
    );
    assert!(
        playing(&dictionary([(
            "error",
            dictionary([("code", integer(42))])
        )]))
        .is_err()
    );
}
