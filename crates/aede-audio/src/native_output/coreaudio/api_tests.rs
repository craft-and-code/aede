use super::*;

#[test]
fn asynchronous_property_acknowledgements_cannot_complete_a_later_write() {
    let changes = Changes::new();
    let first = changes.issue().unwrap();
    assert!(!changes.confirmed(first));
    changes.receive(first);
    assert!(changes.confirmed(first));
    let second = changes.issue().unwrap();
    changes.receive(first);
    assert!(!changes.confirmed(second));
    changes.receive(second);
    changes.receive(first);
    assert!(changes.confirmed(second));
}

#[test]
fn property_change_generations_never_wrap_or_reuse_an_old_listener_token() {
    let changes = Changes {
        issued: AtomicUsize::new(usize::MAX - 1),
        received: AtomicUsize::new(0),
    };
    assert_eq!(changes.issue().unwrap(), usize::MAX);
    assert!(changes.issue().is_err());
}

#[test]
fn another_pending_change_cannot_acknowledge_an_earlier_property_write() {
    let changes = Changes::new();
    let pending = changes.issue().unwrap();
    let other = changes.issue().unwrap();
    changes.receive(other);
    assert!(!changes.confirmed(pending));
    assert!(changes.confirmed(other));
}
