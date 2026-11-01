use super::*;
#[test]
fn late_and_legacy_cancels_do_not_interrupt_a_successor() {
    let mut state = Ownership::default();
    state.claim(Some("old".into())).unwrap();
    state.finish();
    let next = state.claim(Some("new".into())).unwrap();
    assert!(!state.cancel(Some("old")).unwrap());
    assert!(!state.cancel(None).unwrap());
    assert!(!next.load(Ordering::Acquire));
    assert!(state.cancel(Some("new")).unwrap());
    assert!(next.load(Ordering::Acquire));
}
#[test]
fn pending_cancels_are_bounded_coalesced_and_consumed_without_starting() {
    let mut state = Ownership::default();
    for i in 0..PENDING_LIMIT {
        assert!(state.cancel(Some(&format!("id-{i}"))).unwrap());
    }
    assert!(state.cancel(Some("id-0")).unwrap());
    assert!(state.cancel(Some("overflow")).is_err());
    assert!(
        state
            .claim(Some("id-0".into()))
            .unwrap_err()
            .contains("cancelled")
    );
    assert!(!state.is_active());
    assert!(state.cancel(Some("overflow")).unwrap());
}
