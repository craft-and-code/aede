use super::*;
#[test]
fn finalization_takes_the_last_accepted_target_and_refuses_new_live_work() {
    let mut mailbox = FilterUpdates::default();
    assert!(mailbox.submit(Profile::default()));
    let next = Profile {
        crossfeed: 0.5,
        ..Default::default()
    };
    assert!(mailbox.submit(next.clone()));
    assert_eq!(mailbox.take(true), Some(next));
    assert!(!mailbox.submit(Profile::default()));
    assert!(mailbox.take(false).is_none());
}
