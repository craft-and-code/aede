use super::*;
#[test]
fn only_coherent_positive_driver_estimates_are_published_and_can_be_retired() {
    let observation = OutputLatency::default();
    assert_eq!(observation.snapshot(), None);
    observation.observe(Duration::from_millis(12), 256);
    assert_eq!(observation.snapshot(), Some((12_000, 256)));
    observation.clear();
    assert_eq!(observation.snapshot(), None);
    for (delay, frames) in [
        (Duration::ZERO, 256),
        (Duration::from_secs(11), 256),
        (Duration::from_millis(2), 0),
    ] {
        observation.observe(delay, frames);
        assert_eq!(observation.snapshot(), None);
    }
}
