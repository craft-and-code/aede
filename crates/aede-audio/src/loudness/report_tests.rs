use super::*;
#[test]
fn complete_reports_reuse_exact_sources_and_refuse_stale_or_partial_evidence() {
    let wave = crate::test_support::Wave::new(&[0.1; 48000], 1);
    let paths = [std::fs::canonicalize(&wave.0).unwrap()];
    let measured = ProgrammeCache::default()
        .measure(&paths, || Ok(()))
        .unwrap();
    let value = measured.report("decoder-v1", || Ok(())).unwrap();
    let mut cache = ProgrammeCache::default();
    let reused = cache
        .import_report(&paths, &value, "decoder-v1", || Ok(()))
        .unwrap()
        .unwrap();
    assert_eq!(reused.measurement(), measured.measurement());
    assert!(
        cache
            .import_report(&paths, &value, "old-decoder", || Ok(()))
            .unwrap()
            .is_none()
    );
    // Floating PCM can exceed 0 dBFS and still produce a usable measurement.
    let mut floating = value.clone();
    floating["measurement"] = serde_json::json!({"integrated_lufs":18.0,"true_peak":20.0});
    assert_eq!(
        cache
            .import_report(&paths, &floating, "decoder-v1", || Ok(()))
            .unwrap()
            .unwrap()
            .measurement()
            .unwrap()
            .integrated_lufs,
        18.0
    );
    floating["measurement"]["true_peak"] = serde_json::json!(1e-300);
    assert!(
        cache
            .import_report(&paths, &floating, "decoder-v1", || Ok(()))
            .unwrap()
            .is_some()
    );
    floating["measurement"]["true_peak"] = serde_json::json!(0.0);
    assert!(
        cache
            .import_report(&paths, &floating, "decoder-v1", || Ok(()))
            .unwrap()
            .is_none()
    );
    floating["measurement"]["true_peak"] = serde_json::json!(20.0);
    let previous = cache.measure(&paths, || Ok(())).unwrap();
    for outside_meter in [-1e300, -100.01, 20.01, 1e300] {
        floating["measurement"]["integrated_lufs"] = serde_json::json!(outside_meter);
        assert!(
            cache
                .import_report(&paths, &floating, "decoder-v1", || Ok(()))
                .unwrap()
                .is_none(),
            "out-of-range evidence {outside_meter} LUFS"
        );
        assert!(Arc::ptr_eq(
            &previous,
            &cache.measure(&paths, || Ok(())).unwrap()
        ));
    }
    for key in ["method", "measurement", "files"] {
        let mut broken = value.clone();
        broken[key] = false.into();
        assert!(
            cache
                .import_report(&paths, &broken, "decoder-v1", || Ok(()))
                .unwrap()
                .is_none()
        );
    }
    assert!(
        cache
            .import_report(&paths, &value, "decoder-v1", || Err("retired".into()))
            .is_err()
    );
    std::fs::write(&paths[0], b"changed").unwrap();
    assert!(
        cache
            .import_report(&paths, &value, "decoder-v1", || Ok(()))
            .unwrap()
            .is_none()
    );
}
#[test]
fn report_order_and_membership_are_not_inferred_from_track_lufs() {
    let a = crate::test_support::Wave::new(&[0.1; 24000], 1);
    let b = crate::test_support::Wave::new(&[0.2; 24000], 1);
    let paths = [
        std::fs::canonicalize(&a.0).unwrap(),
        std::fs::canonicalize(&b.0).unwrap(),
    ];
    let measured = ProgrammeCache::default()
        .measure(&paths, || Ok(()))
        .unwrap();
    let value = measured.report("decoder", || Ok(())).unwrap();
    let mut cache = ProgrammeCache::default();
    assert!(
        cache
            .import_report(
                &[paths[1].clone(), paths[0].clone()],
                &value,
                "decoder",
                || Ok(())
            )
            .unwrap()
            .is_none()
    );
    assert!(
        cache
            .import_report(&paths[..1], &value, "decoder", || Ok(()))
            .unwrap()
            .is_none()
    );
}
