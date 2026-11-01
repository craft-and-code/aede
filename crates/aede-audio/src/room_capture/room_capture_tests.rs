use super::*;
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
        .reply_with_quiet(r#"{"action":"room_capture"}"#, || {
            assert!(service.ownership.lock().unwrap().is_active());
            Err("cleanup failed".into())
        })
        .unwrap_err();
    assert_eq!(error, "cleanup failed");
    assert!(!service.ownership.lock().unwrap().is_active());
    let error = service
        .reply_with_quiet(r#"{"action":"room_capture"}"#, || {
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
