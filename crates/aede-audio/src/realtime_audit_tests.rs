use super::*;
#[test]
fn scopes_detect_transitive_allocations_reallocation_and_release_without_cross_thread_noise() {
    let scope = Scope::enter().unwrap();
    let mut allocation = std::hint::black_box(Vec::<u8>::with_capacity(64));
    allocation.reserve(4096);
    drop(allocation);
    let stats = scope.finish();
    assert!(stats.allocations >= 2 && stats.deallocations >= 2);
    assert!(stats.allocated_bytes >= 4160 && stats.peak_outstanding_bytes >= 4096);
    assert_eq!(stats.allocated_bytes, stats.freed_bytes);
    let scope = Scope::enter().unwrap();
    assert!(Scope::enter().is_err());
    assert_eq!(scope.finish(), Snapshot::default());
}

#[cfg(feature = "dsp")]
#[test]
fn prepared_high_rate_eight_channel_limiter_has_no_steady_heap_operations() {
    let block: Vec<[f64; 8]> = (0..1024)
        .map(|n| std::array::from_fn(|ch| 1.4 * (n as f64 * (0.03 + ch as f64 * 0.01)).sin()))
        .collect();
    let mut limiter = crate::dsp::effects::LinkedLimiter::<8>::new(384_000, -1.).unwrap();
    for _ in 0..4 {
        limiter.push(&block).unwrap();
    }
    let scope = Scope::enter().unwrap();
    let mut frames = 0;
    for _ in 0..32 {
        frames += std::hint::black_box(limiter.push(&block).unwrap()).len();
    }
    let stats = scope.finish();
    assert_eq!(frames, 32 * 1024);
    assert_eq!(stats, Snapshot::default());
}
