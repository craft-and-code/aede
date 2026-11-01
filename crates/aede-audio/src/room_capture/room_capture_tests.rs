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
    let cancelled = Arc::new(AtomicBool::new(false));
    *service.active.lock().unwrap() = Some(cancelled.clone());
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
            assert!(service.active.lock().unwrap().is_some());
            Err("cleanup failed".into())
        })
        .unwrap_err();
    assert_eq!(error, "cleanup failed");
    assert!(service.active.lock().unwrap().is_none());
    let error = service
        .reply_with_quiet(r#"{"action":"room_capture"}"#, || {
            service.reply(r#"{"action":"room_cancel"}"#)?;
            Ok(())
        })
        .unwrap_err();
    assert!(error.contains("cancelled"));
    assert!(service.active.lock().unwrap().is_none());
}
