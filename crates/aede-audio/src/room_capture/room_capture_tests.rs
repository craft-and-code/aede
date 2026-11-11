use super::*;
const CAPTURE: &str = r#"{"action":"room_capture","input":"mic","output":"dac","input_channel":0,"output_channel":0}"#;
#[test]
fn invalid_capture_settings_do_not_stop_music() {
    let service = Service::default();
    for request in [
        r#"{"action":"room_capture"}"#,
        r#"{"action":"room_capture","input":"mic","output":"dac","input_channel":0,"output_channel":0,"calibration":"invalid"}"#,
    ] {
        assert!(
            service
                .reply_with_quiet(request, || panic!("invalid capture stopped music"))
                .is_err()
        );
        assert!(!service.ownership.lock().unwrap().is_active());
    }
}
#[test]
fn microphone_calibration_must_cover_the_probe_before_music_retirement() {
    let service = Service::default();
    for (first, last, covered) in [
        (100., 20000., false),
        (20., 10000., false),
        (20., 20000., true),
    ] {
        let calibration = (0..16)
            .map(|i| format!("{} 0\n", first + (last - first) * f64::from(i) / 15.))
            .collect::<String>();
        let request = json!({
            "action": "room_capture", "input": "mic", "output": "dac",
            "input_channel": 0, "output_channel": 0, "calibration": calibration,
        })
        .to_string();
        let error = service
            .reply_with_quiet(&request, || {
                assert!(covered, "incomplete calibration retired music");
                Err("music retirement reached".into())
            })
            .unwrap_err();
        if covered {
            assert_eq!(error, "music retirement reached");
        } else {
            assert!(error.contains("cover"), "{error}");
        }
        assert!(!service.ownership.lock().unwrap().is_active());
    }
}
#[test]
fn capture_is_explicit_strict_and_cancellable_without_opening_devices() {
    let service = Service::default();
    assert!(
        service
            .reply(r#"{"action":"room_cancel","extra":true}"#)
            .is_err()
    );
    assert!(service.reply(r#"{"action":"invented"}"#).is_err());
    assert!(service.reply("{").is_err());
    assert!(service.reply(r#"{"action":"room_cancel"}"#).is_ok());
    let cancelled = service.ownership.lock().unwrap().claim(None).unwrap();
    assert!(service.reply(r#"{"action":"room_capture"}"#).is_err());
    service.reply(r#"{"action":"room_cancel"}"#).unwrap();
    assert!(cancelled.load(Ordering::Acquire));
    assert!(!capture_requested(Some(r#"{"action":"room_preview"}"#)).unwrap());
    assert!(capture_requested(Some(r#"{"action":"room_capture"}"#)).unwrap());
}

#[test]
fn capture_owns_the_route_before_music_cleanup_and_releases_it_on_failure_or_cancel() {
    let service = Service::default();
    let error = service
        .reply_with_quiet(CAPTURE, || {
            assert!(service.ownership.lock().unwrap().is_active());
            Err("cleanup failed".into())
        })
        .unwrap_err();
    assert_eq!(error, "cleanup failed");
    assert!(!service.ownership.lock().unwrap().is_active());
    let error = service
        .reply_with_quiet(CAPTURE, || {
            service.reply(r#"{"action":"room_cancel"}"#)?;
            Ok(())
        })
        .unwrap_err();
    assert!(error.contains("cancelled"));
    assert!(!service.ownership.lock().unwrap().is_active());
}

#[test]
fn cancellation_before_dispatch_prevents_capture_and_music_retirement() {
    let service = Service::default();
    let reply = service
        .reply(r#"{"action":"room_cancel","request_id":"first"}"#)
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&reply).unwrap()["cancelled"],
        true
    );
    let error = service
        .reply_with_quiet(r#"{"action":"room_capture","request_id":"first"}"#, || {
            panic!("cancelled work must not retire music or open devices")
        })
        .unwrap_err();
    assert!(error.contains("cancelled"));
}

#[test]
fn cancellation_during_analysis_cannot_publish_a_success() {
    let cancelled = AtomicBool::new(true);
    assert!(publish(&cancelled, serde_json::json!({"version":1})).is_err());
}
