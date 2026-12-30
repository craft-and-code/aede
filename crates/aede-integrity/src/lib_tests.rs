use super::*;

#[test]
fn batches_keep_input_order_and_every_failure() {
    let jobs: Vec<_> = (0..35).collect();
    for workers in [0, 1, 3, usize::MAX] {
        let run = |n: &i32| if n % 3 == 0 { Err(*n) } else { Ok(n + 1) };
        assert_eq!(
            run_batch(&jobs, workers, run),
            jobs.iter().map(run).collect::<Vec<_>>()
        );
        assert!(run_batch(&[], workers, run).is_empty());
    }
}

#[test]
fn a_missing_checksum_has_a_distinct_persistent_key() {
    assert_eq!(Report::nothing().verdict.key(), "nothing_to_check");
    assert_eq!(ContainerVerdict::Intact.key(), "intact");
    assert_eq!(
        ContainerVerdict::Damaged {
            detail: "CRC".into()
        }
        .key(),
        "damaged"
    );
    assert!(reference(&"A".repeat(64)).is_ok());
    assert!(reference(&" ".repeat(64)).is_err());
}

#[cfg(feature = "sha256")]
#[test]
fn retained_handle_is_rewound_and_a_late_cancellation_never_succeeds() {
    use std::io::Read;
    let path = std::env::temp_dir().join(format!("aede-integrity-source-{}", std::process::id()));
    std::fs::write(&path, b"abc").unwrap();
    let mut source = Source::open(&path).unwrap();
    source.reader().read_exact(&mut [0; 2]).unwrap();
    let digest = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
    let report = source.audit(Some(digest), || Ok(())).unwrap();
    assert_eq!(report.verdict, Verdict::Verified);
    assert_eq!(report.bytes, 3);
    #[cfg(feature = "json")]
    assert_eq!(file_audit_json(&report)["actual"], digest.to_lowercase());
    let mut calls = 0;
    assert!(
        source
            .audit(None, || {
                calls += 1;
                if calls == 3 {
                    Err("stop".into())
                } else {
                    Ok(())
                }
            })
            .is_err()
    );
    drop(source);
    std::fs::remove_file(path).unwrap();
}

#[cfg(feature = "sha256")]
#[test]
fn a_growing_source_is_rejected_without_chasing_a_writer_to_eof() {
    use std::io::Write;

    let path = std::env::temp_dir().join(format!("aede-integrity-growth-{}", std::process::id()));
    let mut writer = std::fs::File::create_new(&path).unwrap();
    writer.write_all(b"original").unwrap();
    let mut calls = 0;
    let result = audit_file(&path, None, || {
        calls += 1;
        if calls > 6 {
            return Err("would keep following the writer".into());
        }
        writer.write_all(b"more").map_err(|e| e.to_string())
    });
    drop(writer);
    std::fs::remove_file(path).unwrap();
    assert_eq!(
        result.unwrap_err(),
        "Integrity source changed while reading."
    );
}
