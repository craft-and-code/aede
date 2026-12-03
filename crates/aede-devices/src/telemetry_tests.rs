use super::*;
use serde_json::json;

#[test]
fn prefetch_does_not_replace_the_protocol_confirmed_occurrence() {
    let telemetry = NetworkTelemetry::default();
    telemetry.prepare(vec![json!({"precision":64}), json!({"precision":null})]);
    telemetry.sent(1, 200);
    assert!(telemetry.snapshot().is_none());
    telemetry.confirm(0, "playing");
    assert!(telemetry.snapshot().is_none());
    telemetry.sent(0, 100);
    let value = telemetry.snapshot().unwrap();
    assert_eq!(value["occurrence"], 0);
    assert_eq!(value["bytesSent"], 100);
    assert_eq!(value["precision"], 64);
    telemetry.confirm(1, "paused");
    assert_eq!(
        telemetry.snapshot().unwrap()["precision"],
        serde_json::Value::Null
    );
    telemetry.clear();
    assert!(telemetry.snapshot().is_none());
}

#[test]
fn absent_stale_or_invalid_control_evidence_never_becomes_a_live_chain() {
    let telemetry = NetworkTelemetry::default();
    telemetry.prepare(vec![json!({})]);
    telemetry.sent(0, 10);
    telemetry.confirm(2, "playing");
    assert!(telemetry.snapshot().is_none());
    telemetry.confirm(0, "buffering");
    assert!(telemetry.snapshot().is_none());
    telemetry.confirm(0, "playing");
    telemetry.inner.lock().unwrap().current.as_mut().unwrap().2 =
        Instant::now() - Duration::from_secs(4);
    assert!(telemetry.snapshot().is_none());
    telemetry.prepare(vec![json!({})]);
    telemetry.confirm(0, "playing");
    assert!(telemetry.snapshot().is_none());
}
