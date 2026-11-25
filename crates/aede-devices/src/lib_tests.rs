use super::*;

#[tokio::test]
async fn signal_registration_failures_do_not_report_successful_playback() {
    for transport in [Ok(()), Err("transport failed".to_owned())] {
        let task = tokio::spawn(async { Err("cannot monitor Ctrl-C".to_owned()) });
        while !task.is_finished() {
            tokio::task::yield_now().await;
        }
        let error = finish_controller(transport.clone(), task)
            .await
            .unwrap_err();
        assert!(error.contains("cannot monitor Ctrl-C"), "{error}");
        if let Err(transport_error) = transport {
            assert!(error.contains(&transport_error), "{error}");
        }
    }
    let pending = tokio::spawn(std::future::pending::<Result<(), String>>());
    assert!(finish_controller(Ok(()), pending).await.is_ok());
    let pending = tokio::spawn(std::future::pending::<Result<(), String>>());
    assert_eq!(
        finish_controller(Err("transport failed".to_owned()), pending).await,
        Err("transport failed".to_owned())
    );
}

#[test]
fn device_addresses_and_protocol_options_are_explicit_and_local() {
    for address in ["0.0.0.0", "8.8.8.8", "239.255.255.250", "255.255.255.255"] {
        assert!(validate_ip(address.parse().unwrap()).is_err(), "{address}");
    }
    let mut options = CastOptions {
        bind: Ipv4Addr::LOCALHOST,
        protocol: DeviceProtocol::Slimproto,
        device: "127.0.0.1".into(),
        port: Some(3483),
        replace: false,
        volume: None,
        certificate_sha256: None,
    };
    assert_eq!(options.validate().unwrap(), Ipv4Addr::LOCALHOST);
    options.port = Some(0);
    assert!(options.validate().is_err());
    options.port = None;
    options.replace = true;
    assert!(options.validate().is_err());
    options.replace = false;
    options.protocol = DeviceProtocol::Upnp;
    options.device = "http://127.0.0.1:1234/device.xml".into();
    assert_eq!(options.validate().unwrap(), Ipv4Addr::LOCALHOST);
    options.port = Some(3483);
    assert!(options.validate().is_err());
    options.port = None;
    options.replace = true;
    assert!(options.validate().is_err());
    options.protocol = DeviceProtocol::Openhome;
    assert!(options.validate().is_ok());
}

#[test]
fn cancelled_embedded_cast_never_opens_a_source_or_network_listener() {
    let options = CastOptions {
        bind: "127.0.0.1".parse().unwrap(),
        protocol: DeviceProtocol::Upnp,
        device: "http://127.0.0.1:1/device.xml".into(),
        port: None,
        replace: false,
        volume: None,
        certificate_sha256: None,
    };
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    assert!(
        cast_controlled(options, Vec::new(), flag)
            .unwrap_err()
            .contains("cancelled before admission")
    );
}

#[test]
fn live_hls_refuses_foreign_or_malformed_urls_and_a_cancelled_owner_before_network_admission() {
    use std::sync::{Arc, atomic::AtomicBool};
    let options = CastOptions {
        bind: Ipv4Addr::LOCALHOST,
        protocol: DeviceProtocol::Googlecast,
        device: "127.0.0.1:8009".into(),
        port: None,
        replace: false,
        volume: None,
        certificate_sha256: Some("a".repeat(64)),
    };
    for url in [
        "https://127.0.0.1:80/cap/index.m3u8",
        "http://192.168.1.20:80/cap/index.m3u8",
        "http://127.0.0.1:0/cap/index.m3u8",
        "http://127.0.0.1:80/cap/index.m3u8?secret",
        "http://127.0.0.1:80@192.168.1.20/cap/index.m3u8",
    ] {
        assert!(
            cast_hls_controlled(
                options.clone(),
                url.into(),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicBool::new(false))
            )
            .is_err(),
            "{url}"
        );
    }
    assert!(
        cast_hls_controlled(
            options,
            "http://127.0.0.1:80/cap/index.m3u8".into(),
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicBool::new(false))
        )
        .unwrap_err()
        .contains("cancelled before admission")
    );
}
