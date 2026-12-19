use super::*;
#[test]
fn finalization_takes_the_last_accepted_target_and_refuses_new_live_work() {
    let mut mailbox = FilterUpdates::default();
    assert!(mailbox.submit(Profile::default()).unwrap());
    let next = Profile {
        crossfeed: 0.5,
        ..Default::default()
    };
    assert!(mailbox.submit(next.clone()).unwrap());
    assert_eq!(mailbox.take(true), Some(next));
    assert!(!mailbox.submit(Profile::default()).unwrap());
    assert!(mailbox.take(false).is_none());
}

#[test]
fn an_incompatible_multichannel_update_preserves_the_pending_filter_and_stereo_still_accepts_it() {
    let active = Profile::default();
    let headphones = Profile {
        crossfeed: 0.5,
        ..Default::default()
    };
    let mut surround = FilterUpdates::new(6);
    assert!(surround.submit(active.clone()).unwrap());
    assert!(surround.submit(headphones.clone()).is_err());
    assert_eq!(surround.take(false), Some(active));

    // Stereo DSP stays stereo when the physical output has unused extra ports.
    let mut stereo = FilterUpdates::new(2);
    assert!(stereo.submit(headphones.clone()).unwrap());
    assert_eq!(stereo.take(false), Some(headphones));
}
