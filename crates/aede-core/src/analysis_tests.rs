//! Tests for [`super`], split out of `analysis.rs`.
//!
//! Declared there with `#[path]`, so this is still that module's own
//! child and still reaches its private items through `use super::*`.
//! Only the length of a file changed.

use super::*;

#[test]
fn report_import_refuses_duplicate_keys_in_the_envelope_and_measurements() {
    for document in [
        r#"{"format":"other","format":"flaccompagnon-report","report":{"files":[]}}"#,
        r#"{"format":"flaccompagnon-report","report":{"files":[{"path":"/music/01.flac","p\u0061th":"/music/02.flac"}]}}"#,
        r#"{"format":"flaccompagnon-report","report":{"files":[{"path":"/music/01.flac","clipping":{"clipped":true,"clipped":false}}]}}"#,
    ] {
        let error = parse_report(document).unwrap_err();
        let message = error.to_string();
        assert!(message.contains("duplicate object key"), "{message}");
    }

    let distinct = r#"{"format":"flaccompagnon-report","report":{"files":[{"path":"/music/01.flac"},{"path":"/music/02.flac"}]}}"#;
    assert_eq!(parse_report(distinct).unwrap().files.len(), 2);
}

fn file_md5(path: &Path) -> std::io::Result<String> {
    file_md5_snapshot(path, |file, _| hash_file(file))
}

#[test]
fn decoder_identity_is_not_invented_from_a_renamed_legacy_path() {
    let retained = FileAnalysis {
        path: "/music/renamed.flac".into(),
        source: "flaccompagnon".into(),
        integrated_lufs: Some(-16.),
        ..Default::default()
    };
    assert!(!retained.decoder_is_current());
    assert_eq!(retained.integrated_lufs, Some(-16.));
}

#[test]
fn imported_bit_depth_never_wraps_into_a_plausible_measurement() {
    for invalid in ["65552", "4294967295", "-1", "16.5", "\"16\"", "true"] {
        let text = example("").replace(
            "\"real_bit_depth\": 16",
            &format!("\"real_bit_depth\": {invalid}"),
        );
        assert!(parse_report(&text).is_err(), "accepted depth {invalid}");
    }
    for (field, expected) in [("0", Some(0)), ("65535", Some(u16::MAX)), ("null", None)] {
        let text = example("").replace(
            "\"real_bit_depth\": 16",
            &format!("\"real_bit_depth\": {field}"),
        );
        assert_eq!(
            parse_report(&text).unwrap().files[0].real_bit_depth,
            expected
        );
    }
    let legacy = example("").replace("\"real_bit_depth\": 16,", "");
    assert_eq!(parse_report(&legacy).unwrap().files[0].real_bit_depth, None);
}

#[test]
fn malformed_report_file_identity_cannot_fall_back_to_weaker_matching() {
    for (field, valid, invalid) in [
        ("path", "\"/music/test.flac\"", "\"\""),
        ("path", "\"/music/test.flac\"", "true"),
        ("size_bytes", "42", "-1"),
        ("modified_unix", "12", "\"12\""),
        ("file_md5", "null", "false"),
        ("file_md5", "null", "\"invalid digest\""),
    ] {
        let report = |value| {
            let fields = if field == "path" {
                format!("\"path\":{value}")
            } else {
                format!("\"path\":\"/music/test.flac\",\"{field}\":{value}")
            };
            format!(
                "{{\"format\":\"flaccompagnon-report\",\"report\":{{\"files\":[{{{fields}}}]}}}}"
            )
        };
        assert_eq!(parse_report(&report(valid)).unwrap().files.len(), 1);
        assert!(
            parse_report(&report(invalid)).is_err(),
            "{field}: {invalid}"
        );
    }
}

#[test]
fn clipping_reports_reject_invalid_counters_without_losing_exact_values() {
    let report = |clipping: &str| {
        format!(
            r#"{{"format":"flaccompagnon-report","report":{{"files":[{{"path":"/music/song.flac","clipping":{clipping}}}]}}}}"#
        )
    };
    for field in ["clipped_samples", "clip_events"] {
        for invalid in ["-1", "1.5", "\"2\"", "false", "9007199254740993.0"] {
            let text = report(&format!(r#"{{"{field}":{invalid}}}"#));
            assert!(parse_report(&text).is_err(), "{field}: {invalid}");
        }
    }
    assert!(parse_report(&report("false")).is_err());
    assert!(parse_report(&report(r#"{"clipped":"false"}"#)).is_err());

    let text = report(r#"{"clipped_samples":9007199254740993,"clip_events":2.0,"clipped":true}"#);
    let parsed = parse_report(&text).unwrap();
    assert_eq!(parsed.files[0].clipped_samples, Some(9_007_199_254_740_993));
    assert_eq!(parsed.files[0].clip_events, Some(2));
    assert_eq!(parsed.files[0].clipped, Some(true));
    for missing in [
        "{}",
        "null",
        r#"{"clipped_samples":null,"clip_events":null,"clipped":null}"#,
    ] {
        let parsed = parse_report(&report(missing)).unwrap();
        assert_eq!(parsed.files[0].clipped_samples, None);
        assert_eq!(parsed.files[0].clip_events, None);
        assert_eq!(parsed.files[0].clipped, None);
    }
}

#[test]
fn malformed_failure_values_cannot_be_imported_as_successful_results() {
    let report = |error| example("").replace("\"error\": null", &format!("\"error\": {error}"));
    for error in ["false", "42", "{}", "[]"] {
        assert!(matches!(
            parse_report(&report(error)),
            Err(ImportError::Malformed("error must be a string or null"))
        ));
    }

    for (error, expected) in [
        ("null", None),
        ("\"decoder failed\"", Some("decoder failed")),
    ] {
        assert_eq!(
            parse_report(&report(error)).unwrap().files[0]
                .error
                .as_deref(),
            expected
        );
    }
}

#[test]
fn report_file_identity_keeps_integer_precision_before_legacy_decimal_admission() {
    let report = |size| {
        parse_report(&format!(
            r#"{{"format":"flaccompagnon-report","report":{{"files":[{{"path":"/music/test.flac","size_bytes":{size},"modified_unix":9007199254740993}}]}}}}"#
        ))
    };
    let exact = report("18446744073709551615").unwrap();
    assert_eq!(exact.files[0].size_bytes, u64::MAX);
    assert_eq!(exact.files[0].modified_unix, 9_007_199_254_740_993);
    assert_eq!(report("42.0").unwrap().files[0].size_bytes, 42);
    assert_eq!(report("4.2e1").unwrap().files[0].size_bytes, 42);
    assert!(report("9007199254740993.0").is_err());
    assert!(report("9.007199254740993e15").is_err());
    assert!(report("18446744073709551616").is_err());
}

#[test]
fn report_files_use_the_flaccompagnon_read_budget() {
    let dir = TestDirectory::new("oversized_report");
    let path = dir.path.join("large.json");
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(flaccompagnon_core::report::MAX_JSON_BYTES + 1)
        .unwrap();
    drop(file);

    let error = read_report(&path).unwrap_err();
    assert!(
        matches!(error, ImportError::Io(ref io) if io.kind() == std::io::ErrorKind::InvalidData)
    );
    assert!(error.to_string().contains("64 MiB"), "{error}");
}

#[test]
fn report_rewrites_keep_per_entry_dates_and_legacy_reports_use_the_file_date() {
    let dir = TestDirectory::new("per_entry_dates");
    let date = 1_750_000_000_000_000_100_u64;
    let text = example(&format!(", \"aede_result_at_ns\": \"{date}\""));
    let path = dir.file("report.json", text.as_bytes());
    let metadata = std::fs::metadata(&path).unwrap();
    assert_ne!(crate::clock::mtime_nanoseconds(&metadata), date);
    assert_eq!(
        read_report(Path::new(&path)).unwrap().files[0].result_at_ns,
        date
    );
    assert_eq!(parse_report(&text).unwrap().files[0].result_at_ns, date);
    assert_eq!(
        parse_report_at(&example(""), 123).unwrap().files[0].result_at_ns,
        123
    );
    assert_eq!(parse_report(&example("")).unwrap().files[0].result_at_ns, 0);
    let legacy = dir.file("legacy.json", example("").as_bytes());
    let file_date = crate::clock::mtime_nanoseconds(&std::fs::metadata(&legacy).unwrap());
    assert_eq!(
        read_report(Path::new(&legacy)).unwrap().files[0].result_at_ns,
        file_date
    );
    for invalid in ["null", "123", "\"-1\"", "\"18446744073709551616\"", "\"\""] {
        assert!(parse_report(&example(&format!(", \"aede_result_at_ns\": {invalid}"))).is_err());
    }
    assert_eq!(
        parse_report_at(&example(", \"aede_result_at_ns\": \"0\""), 123)
            .unwrap()
            .files[0]
            .result_at_ns,
        0
    );
}

#[cfg(unix)]
#[test]
fn report_replacement_cannot_promote_an_older_measurement() {
    use std::process::{Command, Stdio};
    use std::time::{Duration, SystemTime};

    for explicit_date in [Some(1_u64), None] {
        let dir = crate::store_lock::test_support::Directory::new("report_replacement");
        let path = dir.path().join("report.json");
        let original = dir.path().join("original.json");
        let original_inode = dir.path().join("original-report-inode");
        let replacement = dir.path().join("replacement.json");
        let extra = explicit_date
            .map(|date| format!(", \"aede_result_at_ns\": \"{date}\""))
            .unwrap_or_default();
        let text = example(&extra);
        std::fs::write(&original, &text).unwrap();
        assert_eq!(read_report(&original).unwrap().files.len(), 1);
        std::fs::write(&replacement, text.replace("\"Clean\"", "\"Replacement\"")).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(86_400))
            .unwrap();
        let replacement_date =
            crate::clock::mtime_nanoseconds(&std::fs::metadata(&replacement).unwrap());
        assert!(
            Command::new("mkfifo")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        std::fs::hard_link(&path, &original_inode).unwrap();

        // The FIFO holds EOF until the writer has replaced the pathname.
        // This exercises read_report itself without sleeps or a production hook;
        // the hard link retains the original input's modification-time evidence.
        let mut writer = Command::new("sh")
            .args([
                "-c",
                "set -eu; exec 3>\"$1\"; cat \"$2\" >&3; mv \"$3\" \"$1\"; exec 3>&-",
                "report-writer",
            ])
            .arg(&path)
            .arg(&original)
            .arg(&replacement)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let outcome = read_report(&path);
        if outcome.is_err() {
            // Refusing a non-snapshot input is safe, including a future reader
            // refusing the FIFO before its writer can open it.
            let _ = writer.kill();
            let _ = writer.wait();
            continue;
        }
        let written = writer.wait_with_output().unwrap();
        assert!(written.status.success(), "writer failed: {written:?}");
        let original_date =
            crate::clock::mtime_nanoseconds(&std::fs::metadata(&original_inode).unwrap());
        assert!(original_date < replacement_date);
        let record = outcome.unwrap().files.remove(0);
        assert_eq!(record.summary.as_deref(), Some("Clean"));
        assert_eq!(
            read_report(&path).unwrap().files[0].summary.as_deref(),
            Some("Replacement")
        );

        let mut catalog = catalog_holding(&record.path, record.size_bytes, record.modified_unix);
        catalog.analyses.push(FileAnalysis {
            result_at_ns: original_date + 1,
            summary: Some("newer retained result".into()),
            ..record.clone()
        });
        let received_date = record.result_at_ns;
        merge_into(&mut catalog, vec![record], 99);
        assert!(
            received_date == explicit_date.unwrap_or(original_date)
                && catalog.analyses[0].summary.as_deref() == Some("newer retained result"),
            "explicit date={explicit_date:?}, input date={original_date}, replacement date={replacement_date}, received date={received_date}, retained summary={:?}",
            catalog.analyses[0].summary
        );
    }
}

#[test]
fn a_replaced_regular_report_keeps_the_opened_contents_and_date_together() {
    use std::time::{Duration, SystemTime};

    let dir = crate::store_lock::test_support::Directory::new("regular_report_replacement");
    let path = dir.path().join("report.json");
    let replacement = dir.path().join("replacement.json");
    let original_text = example("");
    std::fs::write(&path, &original_text).unwrap();
    std::fs::write(
        &replacement,
        original_text.replace("\"Clean\"", "\"Replacement\""),
    )
    .unwrap();
    for (path, seconds) in [(&path, 100), (&replacement, 200)] {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    }
    let original_date = crate::clock::mtime_nanoseconds(&std::fs::metadata(&path).unwrap());
    let replacement_date =
        crate::clock::mtime_nanoseconds(&std::fs::metadata(&replacement).unwrap());
    assert_ne!(original_date, replacement_date);

    let report = read_report_with_open(&path, |path| {
        let original = std::fs::File::open(path)?;
        std::fs::rename(&replacement, path)?;
        Ok(original)
    })
    .unwrap();
    assert_eq!(report.files[0].summary.as_deref(), Some("Clean"));
    assert_eq!(report.files[0].result_at_ns, original_date);
    let current = read_report(&path).unwrap();
    assert_eq!(current.files[0].summary.as_deref(), Some("Replacement"));
    assert_eq!(current.files[0].result_at_ns, replacement_date);
}

#[cfg(unix)]
#[test]
fn snapshot_refuses_in_place_report_rewrites_that_keep_size_and_mtime() {
    let dir = crate::store_lock::test_support::Directory::new("edited_analysis_report");
    let path = dir.path().join("report.json");
    let original = example("");
    let edited = original.replace("\"Clean\"", "\"Stale\"");
    assert_eq!(edited.len(), original.len());
    std::fs::write(&path, &original).unwrap();
    let mut file = std::fs::File::open(&path).unwrap();
    let before = file.metadata().unwrap();
    let timestamp = before.modified().unwrap();

    let result = read_report_snapshot_with(&mut file, |file, limit| {
        let mut text = String::new();
        (&mut *file).take(limit).read_to_string(&mut text)?;
        assert_eq!(text, original);
        for _ in 0..=100 {
            std::fs::write(&path, &edited)?;
            std::fs::File::options()
                .write(true)
                .open(&path)?
                .set_modified(timestamp)?;
            if !crate::scan::same_file_snapshot(&before, &file.metadata()?) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let after = file.metadata()?;
        assert_eq!(after.len(), before.len());
        assert_eq!(after.modified()?, timestamp);
        assert!(!crate::scan::same_file_snapshot(&before, &after));
        Ok(text)
    });
    assert!(matches!(
        result,
        Err(ImportError::Io(error)) if error.to_string().contains("changed while reading")
    ));
    assert_eq!(
        read_report(&path).unwrap().files[0].summary.as_deref(),
        Some("Stale")
    );
}

#[test]
fn an_older_report_cannot_replace_a_newer_result_after_a_storage_roundtrip() {
    let newer = FileAnalysis {
        path: "/music/one.flac".into(),
        source: "flaccompagnon".into(),
        result_at_ns: 1_750_000_000_000_000_100,
        summary: Some("newer".into()),
        ..Default::default()
    };
    let stored = crate::conclusions::Conclusions {
        analyses: vec![newer.clone()],
        ..Default::default()
    };
    let json = crate::conclusions::to_json(&stored).to_string_compact();
    let read = crate::conclusions::from_json(&crate::json::parse(&json).unwrap()).unwrap();
    let mut catalog = Catalog::default();
    read.attach(&mut catalog);
    let older = FileAnalysis {
        result_at_ns: newer.result_at_ns - 100,
        summary: Some("older".into()),
        ..newer.clone()
    };
    assert_eq!(merge_into(&mut catalog, vec![older], 20).older, 1);
    assert_eq!(catalog.analyses, vec![newer]);
}

#[test]
fn the_newest_report_result_wins_independently_of_import_order() {
    let older = FileAnalysis {
        path: "/music/Artist/Album/01.flac".into(),
        source: "flaccompagnon".into(),
        result_at_ns: 1_750_000_000_000_000_100,
        summary: Some("older group result".into()),
        ..Default::default()
    };
    let newer = FileAnalysis {
        result_at_ns: older.result_at_ns + 100,
        summary: Some("newer album result".into()),
        ..older.clone()
    };
    for records in [
        vec![newer.clone(), older.clone()],
        vec![older.clone(), newer.clone()],
    ] {
        let mut catalog = Catalog::default();
        merge_into(&mut catalog, records, 99);
        assert_eq!(
            catalog.analyses,
            vec![FileAnalysis {
                imported_at: 99,
                ..newer.clone()
            }]
        );
        let outcome = merge_into(&mut catalog, vec![older.clone()], 100);
        assert_eq!(outcome.older, 1);
        assert_eq!(catalog.analyses[0].imported_at, 99);
        assert_eq!(catalog.analyses[0].summary, newer.summary);
    }
    let legacy = crate::store::analysis_from_json(
        &crate::json::parse(
            r#"{"path":"/music/01.flac","source":"flaccompagnon","imported_at":10}"#,
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        legacy.result_at_ns, 0,
        "older stored records remain readable"
    );
}

#[test]
fn a_valid_report_replaces_a_stale_measurement_regardless_of_report_dates() {
    let path = "/music/Artist/Album/01.flac";
    let current = FileAnalysis {
        path: path.into(),
        source: "flaccompagnon".into(),
        size_bytes: 10,
        modified_unix: 3,
        result_at_ns: 100,
        summary: Some("current bytes".into()),
        ..Default::default()
    };
    let mut catalog = Catalog {
        files: vec![crate::model::AudioFile {
            path: path.into(),
            size: 10,
            mtime: 3,
            ..Default::default()
        }],
        analyses: vec![FileAnalysis {
            modified_unix: 2,
            result_at_ns: 200,
            summary: Some("different bytes".into()),
            ..current.clone()
        }],
        ..Default::default()
    };
    let outcome = merge_into(&mut catalog, vec![current], 300);
    assert_eq!(outcome.older, 0);
    assert_eq!(
        catalog.analyses[0].summary.as_deref(),
        Some("current bytes")
    );
}

#[test]
fn a_waiting_current_result_replaces_stale_exact_path_evidence_after_a_scan() {
    for (index, waiting_name) in ["A pending.flac", "z pending.flac"].into_iter().enumerate() {
        let dir = TestDirectory::new(&format!("stale_exact_reconciliation_{index}"));
        let music = dir.path.join("Music");
        std::fs::create_dir(&music).unwrap();
        let path = music.join("track.flac");
        std::fs::write(&path, include_bytes!("../tests/fixtures/track.flac")).unwrap();
        let roots = [music];
        let (mut previous, _) =
            crate::scan::scan(&roots, None, &Default::default(), |_| {}).unwrap();
        let file = &previous.files[0];
        let old = FileAnalysis {
            result_at_ns: 1000,
            detail: Some("different earlier bytes".into()),
            ..record_for(&file.path, file.size, file.mtime)
        };
        assert_eq!(merge_into(&mut previous, vec![old.clone()], 10).matched, 1);

        let bytes = include_bytes!("../tests/fixtures/hires.flac");
        let before_move = dir.file(waiting_name, bytes);
        let mut source_data = Json::obj();
        source_data.set("path", before_move.clone().into());
        source_data.set("unknown_measurement", true.into());
        let current = FileAnalysis {
            file_md5: Some(file_md5(Path::new(&before_move)).unwrap()),
            result_at_ns: 200,
            detail: Some("current bytes".into()),
            source_data: Some(source_data.clone()),
            ..record_for(&before_move, bytes.len() as u64, 10)
        };
        assert_eq!(merge_into(&mut previous, vec![current], 20).waiting, 1);
        std::fs::remove_file(&path).unwrap();
        std::fs::rename(&before_move, &path).unwrap();
        let (refreshed, _) =
            crate::scan::scan(&roots, Some(&previous), &Default::default(), |_| {}).unwrap();
        assert_eq!(refreshed.analyses.len(), 1, "{waiting_name}");
        let record = &refreshed.analyses[0];
        let file = &refreshed.files[0];
        assert_eq!(record.path, file.path);
        assert!(record.still_applies(file.size, file.mtime));
        assert_eq!(record.detail.as_deref(), Some("current bytes"));
        assert_eq!(record.result_at_ns, 200);
        assert_eq!(record.source_data, Some(source_data));
        assert_eq!(refreshed.pending_analyses(), 0);

        let mut no_replacement = Catalog {
            files: refreshed.files.clone(),
            analyses: vec![old.clone()],
            ..Default::default()
        };
        assert_eq!(reconcile(&mut no_replacement), 0);
        assert_eq!(
            no_replacement.analyses,
            vec![old],
            "stale evidence stays held when nothing replaces it"
        );
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
}

#[test]
fn reconciliation_keeps_retained_rows_outside_the_relocated_path_and_source() {
    let path = "/library/destination.flac";
    let mut catalog = catalog_holding(path, 500, 10);
    let waiting = record_for("/old-library/destination.flac", 500, 10);
    let previous = record_for("/unavailable/other.flac", 100, 4);
    let prior_version = FileAnalysis {
        modified_unix: 3,
        result_at_ns: 7,
        ..previous.clone()
    };
    let independent = FileAnalysis {
        source: "other-tool".into(),
        ..record_for(path, 500, 10)
    };
    let independent_older = FileAnalysis {
        result_at_ns: 5,
        modified_unix: 9,
        ..independent.clone()
    };
    catalog.analyses = vec![
        waiting.clone(),
        prior_version.clone(),
        independent_older.clone(),
        previous.clone(),
        independent.clone(),
    ];

    assert_eq!(reconcile(&mut catalog), 1);
    assert_eq!(catalog.analyses.len(), 5);
    assert_eq!(
        catalog
            .analyses
            .iter()
            .filter(|record| record.path == previous.path)
            .collect::<Vec<_>>(),
        [&prior_version, &previous]
    );
    assert_eq!(
        catalog
            .analyses
            .iter()
            .filter(|record| record.source == independent.source)
            .collect::<Vec<_>>(),
        [&independent_older, &independent]
    );
    assert!(catalog.analyses.iter().any(|record| {
        record.path == path && record.source == waiting.source && record.modified_unix == 10
    }));
    let after = catalog.analyses.clone();
    assert_eq!(reconcile(&mut catalog), 0);
    assert_eq!(catalog.analyses, after);
}

#[test]
fn waiting_reports_keep_the_newest_result_when_their_paths_converge() {
    let dir = TestDirectory::new("dated_waiting_reports");
    let bytes = include_bytes!("../tests/fixtures/track.flac");
    let path = dir.file("renamed.flac", bytes);
    let digest = file_md5(Path::new(&path)).unwrap();
    let size = bytes.len() as u64;
    let mtime = crate::clock::mtime_seconds(&std::fs::metadata(&path).unwrap());
    for (first_date, last_date, expected_date) in [
        (200, 100, 200),
        (100, 200, 200),
        (200, 200, 200),
        (0, 0, 0),
        (200, 0, 0),
    ] {
        for reverse_import in [false, true] {
            let mut records = Vec::new();
            for (old_path, result_at_ns) in [
                ("/old-library/a/track.flac", first_date),
                ("/old-library/z/track.flac", last_date),
            ] {
                let text = example(&format!(", \"file_md5\": \"{digest}\""))
                    .replace("/music/Danzig/01 7th House.flac", old_path)
                    .replace(
                        "\"file_name\": \"01 7th House.flac\"",
                        "\"file_name\": \"track.flac\"",
                    )
                    .replace("33551356", &size.to_string())
                    .replace("1782122103", "10");
                let mut record = parse_report(&text).unwrap().files.remove(0);
                record.result_at_ns = result_at_ns;
                records.push(record);
            }
            let expected = if first_date != 0 && last_date != 0 && first_date > last_date {
                records[0].clone()
            } else {
                records[1].clone()
            };
            if reverse_import {
                records.reverse();
            }
            let mut catalog = Catalog::default();
            assert_eq!(merge_into(&mut catalog, records, 99).waiting, 2);
            catalog.files = catalog_holding(&path, size, mtime).files;
            assert!(reconcile(&mut catalog) > 0);
            assert_eq!(catalog.analyses.len(), 1);
            let attached = &catalog.analyses[0];
            assert_eq!(attached.path, path);
            assert_eq!(attached.result_at_ns, expected_date);
            assert_eq!(attached.modified_unix, mtime);
            assert_eq!(attached.source_data, expected.source_data);
            assert_eq!(attached.imported_at, 99);
            assert_eq!(catalog.pending_analyses(), 0);
        }
    }
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn report_file_rows_must_be_objects_even_when_another_result_is_valid() {
    for invalid in ["null", "false", "42", r#""track.flac""#, "[]"] {
        let report = format!(
            r#"{{"format":"flaccompagnon-report","version":1,"report":{{"files":[{{"path":"/music/track.flac"}},{invalid}]}}}}"#
        );
        assert!(
            matches!(parse_report(&report), Err(ImportError::Malformed(_))),
            "accepted a non-object report row: {invalid}"
        );
    }
}

#[test]
fn malformed_report_envelopes_are_refused_without_rejecting_empty_legacy_reports() {
    for version in ["null", "\"1\"", "true", "-1", "1.5", "4294967296"] {
        let text = format!(
            r#"{{"format":"flaccompagnon-report","version":{version},"report":{{"files":[]}}}}"#
        );
        assert!(parse_report(&text).is_err(), "accepted version {version}");
    }
    for text in [
        r#"{"format":"flaccompagnon-report","version":1}"#,
        r#"{"format":"flaccompagnon-report","version":1,"report":null}"#,
        r#"{"format":"flaccompagnon-report","version":1,"report":[]}"#,
        r#"{"format":"flaccompagnon-report","version":1,"report":{}}"#,
        r#"{"format":"flaccompagnon-report","version":1,"report":{"files":null}}"#,
        r#"{"format":"flaccompagnon-report","version":1,"report":{"files":"not an array"}}"#,
    ] {
        assert!(
            parse_report(text).is_err(),
            "accepted malformed report {text}"
        );
    }
    for (version_field, expected_version) in [("\"version\":1,", 1), ("\"version\":0,", 0), ("", 0)]
    {
        let report = parse_report(&format!(
            r#"{{"format":"flaccompagnon-report",{version_field}"report":{{"root":"/music","files":[],"future_measurement":true}}}}"#
        ))
        .unwrap();
        assert_eq!(report.version, expected_version);
        assert!(report.files.is_empty());
    }
    let report = parse_report(
        r#"{"format":"flaccompagnon-report","version":1,"report":{"files":[{}, {"path":null}, {"path":"/music/a.flac","future_measurement":{"value":42}}]}}"#,
    )
    .unwrap();
    assert_eq!(report.files.len(), 1, "pathless entries remain skippable");
    assert_eq!(report.files[0].path, "/music/a.flac");
    assert!(
        report.files[0]
            .source_data
            .as_ref()
            .unwrap()
            .get("future_measurement")
            .is_some()
    );
}

#[cfg(unix)]
#[test]
fn a_catalogued_hash_candidate_replaced_by_a_fifo_does_not_block_import() {
    const CHILD_PATH: &str = "AEDE_ANALYSIS_FIFO_TEST_PATH";
    const CHILD_DIGEST: &str = "AEDE_ANALYSIS_FIFO_TEST_DIGEST";
    let bytes = include_bytes!("../tests/fixtures/track.flac");
    if let Some(path) = std::env::var_os(CHILD_PATH) {
        let path = path.to_str().unwrap();
        let mut catalog = catalog_holding(path, bytes.len() as u64, 10);
        let record = FileAnalysis {
            file_md5: Some(std::env::var(CHILD_DIGEST).unwrap()),
            ..record_for("/old-library/track.flac", bytes.len() as u64, 10)
        };
        let outcome = merge_into(&mut catalog, vec![record], 99);
        assert_eq!(outcome.waiting, 1);
        assert_eq!(outcome.moved, 0);
        assert_eq!(catalog.analyses[0].path, "/old-library/track.flac");
        return;
    }

    let dir = TestDirectory::new("fifo_hash_candidate");
    let path = dir.file("track.flac", bytes);
    let digest = file_md5(Path::new(&path)).unwrap();
    let link = dir.path.join("linked.flac");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert_eq!(file_md5(&link).unwrap(), digest);
    assert!(file_md5(&dir.path).is_err());
    std::fs::remove_file(&path).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    for candidate in [Path::new(&path), link.as_path()] {
        // Isolate the public import call: an old blocking reader must be
        // killed and reaped instead of leaving the test suite waiting too.
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "analysis::tests::a_catalogued_hash_candidate_replaced_by_a_fifo_does_not_block_import",
                "--nocapture",
            ])
            .env(CHILD_PATH, candidate)
            .env(CHILD_DIGEST, &digest)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let timed_out = loop {
            if child.try_wait().unwrap().is_some() {
                break false;
            }
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                break true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        let output = child.wait_with_output().unwrap();
        assert!(!timed_out, "import blocked on {}", candidate.display());
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// A report holding one file, with the fields a real one carries.
fn example(extra: &str) -> String {
    format!(
        r#"{{
          "format": "flaccompagnon-report",
          "version": 1,
          "report": {{
            "root": "/music/Danzig",
            "files": [{{
              "path": "/music/Danzig/01 7th House.flac",
              "file_name": "01 7th House.flac",
              "size_bytes": 33551356,
              "modified_unix": 1782122103,
              "ext_mismatch": false,
              "detections": {{
                "upscaling": false,
                "upsampling": false,
                "transcoding": "none",
                "summary": "Clean",
                "detail": "Clean — full-band content to ~22.1 kHz."
              }},
              "cutoff_hz": 22050.0,
              "cutoff_ratio": 1.0,
              "real_bit_depth": 16,
              "requant_rate": 0.12820514,
              "fake_stereo": false,
              "clipping": {{
                "clipped_samples": 0,
                "clip_events": 0,
                "peak_dbfs": -0.13382691,
                "true_peak_dbtp": 0.28483155,
                "clipped": false
              }},
              "dr_db": 9.345364,
              "flac_md5": {{ "state": "Match" }},
              "error": null
              {extra}
            }}]
          }}
        }}"#
    )
}

fn write(name: &str, text: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, text).expect("writing the report");
    path
}

#[test]
fn reads_a_report() {
    let path = write("aede_report_ok.json", &example(""));
    let report = read_report(&path).expect("a readable report");
    std::fs::remove_file(&path).ok();

    assert_eq!(report.root, "/music/Danzig");
    assert_eq!(report.version, 1);
    assert_eq!(report.files.len(), 1);

    let a = &report.files[0];
    assert_eq!(a.path, "/music/Danzig/01 7th House.flac");
    assert_eq!(a.file_name(), "01 7th House.flac");
    assert_eq!(a.source, "flaccompagnon");
    assert_eq!(a.size_bytes, 33_551_356);
    assert_eq!(a.md5_state.as_deref(), Some("Match"));
    assert_eq!(a.real_bit_depth, Some(16));
    assert_eq!(a.cutoff_hz, Some(22_050.0));
    assert_eq!(a.transcoding.as_deref(), Some("none"));
    assert_eq!(a.dr_db, Some(9.345_364));
    // Zero measured is not the same as nothing measured, and a peak below
    // zero has to survive the sign.
    assert_eq!(a.clipped_samples, Some(0));
    assert_eq!(a.clipped, Some(false));
    assert!(a.peak_dbfs.unwrap() < 0.0);
    assert!(!a.md5_failed());
    assert!(!a.suspect_encoding());
    // Nothing was measured about this, and the record says so rather than
    // guessing a default.
    assert_eq!(a.error, None);
}

#[test]
fn a_report_in_memory_uses_the_same_reader_as_an_imported_file() {
    let report = parse_report(&example("")).expect("a report in memory");
    assert_eq!(report.files[0].path, "/music/Danzig/01 7th House.flac");
    assert_eq!(report.files[0].md5_state.as_deref(), Some("Match"));
}

#[test]
fn reads_and_keeps_the_optional_whole_file_md5() {
    let digest = "5d41402abc4b2a76b9719d911017c592";
    let text = example(&format!(", \"file_md5\": \"{digest}\""));
    let report = parse_report(&text).expect("report with whole-file digest");
    assert_eq!(report.files[0].file_md5.as_deref(), Some(digest));

    let dir = TestDirectory::new("persist_digest");
    let catalog = Catalog {
        analyses: report.files,
        ..Default::default()
    };
    let path = dir.path.join("catalog.json");
    crate::store::save(&catalog, &path).expect("save analysis");
    let loaded = crate::store::load(&path)
        .expect("read catalog")
        .expect("catalog exists");
    assert_eq!(loaded.analyses[0].file_md5.as_deref(), Some(digest));
}

#[test]
fn measured_loudness_survives_import_and_catalog_storage() {
    let report = parse_report(&example(", \"integrated_lufs\": -14.25"))
        .expect("report with integrated loudness");
    assert_eq!(report.files[0].integrated_lufs, Some(-14.25));

    let dir = TestDirectory::new("persist_loudness");
    let catalog = Catalog {
        analyses: report.files,
        ..Default::default()
    };
    let path = dir.path.join("catalog.json");
    crate::store::save(&catalog, &path).expect("save analysis");
    let loaded = crate::store::load(&path)
        .expect("load catalog")
        .expect("catalog exists");
    assert_eq!(loaded.analyses[0].integrated_lufs, Some(-14.25));
}

#[test]
fn complete_flaccompagnon_results_survive_import_and_conclusions_storage() {
    let text = example(
        r#", "bit_depth_evidence": {"stored_bits": 16, "method": "Stored"},
        "lattice_score": 0.19,
        "phase_correlation": 0.77,
        "phase_inverted": false,
        "stereo_balance": {"state": "Measured", "right_minus_left_db": -0.11},
        "high_frequency_stereo": {"side_to_mid_db": -10.4, "narrowed": false},
        "dc_offset": {"channel_means": [-0.0003, -0.0002], "max_abs": 0.0003},
        "local_phase": {"bands": [{"low_hz": 20, "summary": {"correlation": 0.82}}]},
        "loudness_peaks": {"momentary": {"lufs": -9.67, "start_secs": 324.62}},
        "loudness_range_lu": 6.02,
        "discontinuities": {"clicks": {"count": 1080, "events": [{"channel": 1, "start_secs": 0.42}]}},
        "future_measurement": {"nested": [false, null, 3.25]}
        "#,
    )
    .replace("\"transcoding\": \"none\"", "\"transcoding\": true");
    let source = crate::json::parse(&text).expect("source report");
    let expected = source
        .get("report")
        .unwrap()
        .get("files")
        .unwrap()
        .as_arr()
        .unwrap()[0]
        .clone();
    let report = parse_report(&text).expect("report with advanced results");
    assert_eq!(report.files[0].transcoding.as_deref(), Some("detected"));
    assert!(report.files[0].suspect_encoding());
    assert_eq!(report.files[0].source_data.as_ref(), Some(&expected));

    let dir = TestDirectory::new("persist_full_report");
    let catalog = Catalog {
        analyses: report.files,
        ..Default::default()
    };
    let path = dir.path.join("catalog.json");
    crate::store::save(&catalog, &path).expect("save analysis");
    let loaded = crate::store::load(&path)
        .expect("load catalog")
        .expect("catalog exists");
    assert_eq!(loaded.analyses[0].source_data.as_ref(), Some(&expected));
}

#[test]
fn current_flaccompagnon_negative_transcoding_result_is_known() {
    let text = example("").replace("\"transcoding\": \"none\"", "\"transcoding\": false");
    let report = parse_report(&text).expect("report with a boolean verdict");
    assert_eq!(report.files[0].transcoding.as_deref(), Some("none"));
    assert!(!report.files[0].suspect_encoding());
}

struct TestDirectory {
    path: std::path::PathBuf,
}

impl TestDirectory {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("aede_analysis_{name}"));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temporary directory");
        Self { path }
    }

    fn file(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.path.join(name);
        std::fs::write(&path, bytes).expect("fixture bytes");
        path.to_string_lossy().into_owned()
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[test]
fn a_renamed_file_is_found_by_its_bytes_even_when_its_date_changes() {
    let dir = TestDirectory::new("renamed_by_md5");
    let path = dir.file("new-name.flac", b"hello");
    let digest = "5d41402abc4b2a76b9719d911017c592";
    assert_eq!(file_md5(Path::new(&path)).unwrap(), digest);
    let mtime = crate::clock::mtime_seconds(&std::fs::metadata(&path).unwrap());
    let mut catalog = catalog_holding(&path, 5, mtime);
    let record = FileAnalysis {
        file_md5: Some(digest.to_ascii_uppercase()),
        ..record_for("/old-library/old-name.flac", 5, 10)
    };

    let outcome = merge_into(&mut catalog, vec![record], 99);
    assert_eq!(outcome.moved, 1);
    assert_eq!(catalog.analyses[0].path, path);
    assert_eq!(catalog.analyses[0].modified_unix, mtime);
    assert_eq!(
        catalog.analyses[0].file_md5,
        Some(digest.to_ascii_uppercase())
    );
    assert_eq!(catalog.pending_analyses(), 0);
}

#[test]
fn a_digest_can_recover_moved_audio_after_its_former_path_is_reused() {
    use std::time::{Duration, UNIX_EPOCH};

    let dir = TestDirectory::new("digest_with_reused_path");
    let old = dir.file("old.flac", b"first");
    let modified = |path: &str| crate::clock::mtime_seconds(&std::fs::metadata(path).unwrap());
    let set_time = |path: &str, seconds| {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    };
    set_time(&old, 1_750_000_010);
    let mut record = record_for(&old, 5, modified(&old));
    record.file_md5 = Some(file_md5(Path::new(&old)).unwrap());
    let moved = dir.path.join("moved.flac");
    std::fs::rename(&old, &moved).unwrap();
    set_time(moved.to_str().unwrap(), 1_750_000_020);
    std::fs::write(&old, b"other").unwrap();
    set_time(&old, 1_750_000_030);
    let moved = moved.to_str().unwrap();
    let mut catalog = catalog_holding(&old, 5, modified(&old));
    catalog.files.push(AudioFile {
        id: 1,
        path: moved.to_owned(),
        size: 5,
        mtime: modified(moved),
        ..Default::default()
    });

    let mut imported = catalog.clone();
    let outcome = merge_into(&mut imported, vec![record.clone()], 99);
    assert_eq!((outcome.moved, outcome.stale), (1, 0));
    assert_eq!(imported.analyses[0].path, moved);
    assert_eq!(imported.analyses[0].modified_unix, modified(moved));

    catalog.analyses.push(record.clone());
    let mut ambiguous = catalog.clone();
    let duplicate = dir.file("duplicate.flac", b"first");
    ambiguous.files.push(AudioFile {
        id: 2,
        size: 5,
        mtime: modified(&duplicate),
        path: duplicate,
        ..Default::default()
    });
    assert_eq!(reconcile(&mut ambiguous), 0);
    assert_eq!(ambiguous.analyses, [record]);
    assert_eq!(reconcile(&mut catalog), 1);
    assert_eq!(catalog.analyses[0].path, moved);
    assert_eq!(catalog.analyses[0].modified_unix, modified(moved));
}

#[test]
fn a_digest_match_waits_until_the_catalog_has_the_current_file_stamp() {
    use std::time::{Duration, UNIX_EPOCH};

    let dir = TestDirectory::new("stale_digest_catalog_entry");
    let path = dir.file("renamed.flac", b"hello");
    let control = std::fs::File::options().write(true).open(&path).unwrap();
    control
        .set_modified(UNIX_EPOCH + Duration::new(1_750_000_000, 100_000_000))
        .unwrap();
    let before = control.metadata().unwrap();
    let mut catalog = catalog_holding(&path, before.len(), crate::clock::mtime_seconds(&before));
    catalog
        .file_mtime_subseconds
        .insert(path.clone(), crate::clock::mtime_subseconds(&before));
    control
        .set_modified(UNIX_EPOCH + Duration::new(1_750_000_000, 900_000_000))
        .unwrap();
    let after = control.metadata().unwrap();
    // Filesystems with whole-second timestamp precision still exercise the guard.
    if after.modified().unwrap() == before.modified().unwrap() {
        control
            .set_modified(UNIX_EPOCH + Duration::from_secs(1_750_000_002))
            .unwrap();
    }
    drop(control);

    let record = FileAnalysis {
        file_md5: Some(file_md5(Path::new(&path)).unwrap()),
        ..record_for("/previous-location/track.flac", before.len(), 10)
    };
    let outcome = merge_into(&mut catalog, vec![record.clone()], 99);
    assert_eq!((outcome.moved, outcome.waiting), (0, 1));
    assert_eq!(catalog.analyses[0].path, record.path);
    assert_eq!(reconcile(&mut catalog), 0);

    let current = std::fs::metadata(&path).unwrap();
    catalog.files[0].mtime = crate::clock::mtime_seconds(&current);
    catalog
        .file_mtime_subseconds
        .insert(path.clone(), crate::clock::mtime_subseconds(&current));
    assert_eq!(reconcile(&mut catalog), 1);
    assert_eq!(catalog.analyses[0].path, path);
    assert_eq!(catalog.analyses[0].modified_unix, catalog.files[0].mtime);
}

#[test]
fn a_matching_name_and_size_with_different_bytes_is_not_attached() {
    let dir = TestDirectory::new("different_bytes");
    let path = dir.file("track.flac", b"world");
    let mtime = crate::clock::mtime_seconds(&std::fs::metadata(&path).unwrap());
    let mut catalog = catalog_holding(&path, 5, mtime);
    let record = FileAnalysis {
        file_md5: Some("5d41402abc4b2a76b9719d911017c592".into()),
        ..record_for("/old-library/track.flac", 5, 10)
    };

    let outcome = merge_into(&mut catalog, vec![record], 0);
    assert_eq!(outcome.waiting, 1);
    assert_eq!(outcome.moved, 0);
}

#[test]
fn a_digest_is_rejected_if_its_source_changes_while_reading() {
    let dir = TestDirectory::new("changed_digest_source");
    let path = dir.file("track.flac", b"hello");
    let path = Path::new(&path);
    let error = file_md5_snapshot(path, |file, _| {
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        assert_eq!(bytes, b"hello");
        std::fs::write(path, b"changed")?;
        Ok(format!("{:x}", Md5::digest(bytes)))
    })
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
    assert_eq!(std::fs::read(path).unwrap(), b"changed");
}

#[test]
fn identical_copies_do_not_claim_a_moved_analysis() {
    let dir = TestDirectory::new("identical_copies");
    let first = dir.file("first.flac", b"hello");
    let second = dir.file("second.flac", b"hello");
    let mtime = |path| crate::clock::mtime_seconds(&std::fs::metadata(path).unwrap());
    let mut catalog = catalog_holding(&first, 5, mtime(&first));
    catalog.files.push(crate::model::AudioFile {
        id: 1,
        mtime: mtime(&second),
        path: second,
        size: 5,
        ..Default::default()
    });
    let record = FileAnalysis {
        file_md5: Some("5d41402abc4b2a76b9719d911017c592".into()),
        ..record_for("/old-library/track.flac", 5, 10)
    };

    let outcome = merge_into(&mut catalog, vec![record], 0);
    assert_eq!(outcome.waiting, 1);
    assert_eq!(outcome.moved, 0);
    catalog.files[1].mtime += 1;
    assert_eq!(reconcile(&mut catalog), 0);
    assert_eq!(catalog.pending_analyses(), 1);
}

#[test]
fn a_waiting_digest_attaches_after_the_new_location_is_scanned() {
    let dir = TestDirectory::new("reconcile_digest");
    let path = dir.file("renamed.flac", b"hello");
    let mtime = crate::clock::mtime_seconds(&std::fs::metadata(&path).unwrap());
    let record = FileAnalysis {
        file_md5: Some("5D41402ABC4B2A76B9719D911017C592".into()),
        ..record_for("/old-library/track.flac", 5, 10)
    };
    let mut catalog = Catalog::default();
    assert_eq!(merge_into(&mut catalog, vec![record], 0).waiting, 1);
    catalog.files.push(crate::model::AudioFile {
        id: 0,
        path: path.clone(),
        size: 5,
        mtime,
        ..Default::default()
    });

    assert_eq!(reconcile(&mut catalog), 1);
    assert_eq!(catalog.analyses[0].path, path);
    assert_eq!(catalog.analyses[0].modified_unix, mtime);
}

#[test]
fn ambiguous_name_and_size_never_attach_to_the_first_album() {
    let mut catalog = catalog_holding("/music/first/01 Intro.flac", 500, 10);
    catalog.files.push(crate::model::AudioFile {
        id: 1,
        path: "/music/second/01 Intro.flac".into(),
        size: 500,
        mtime: 10,
        ..Default::default()
    });
    let record = record_for("/old-library/01 Intro.flac", 500, 10);
    let outcome = merge_into(&mut catalog, vec![record], 0);
    assert_eq!(outcome.moved, 0);
    assert_eq!(outcome.waiting, 1);
    assert_eq!(catalog.analyses[0].path, "/old-library/01 Intro.flac");
}

#[test]
fn a_measurement_the_reader_does_not_know_is_not_an_error() {
    // The other tool will grow fields; a report carrying one still imports.
    let path = write(
        "aede_report_new_field.json",
        &example(", \"loudness_lufs\": -9.4"),
    );
    let report = read_report(&path).expect("unknown fields are ignored");
    std::fs::remove_file(&path).ok();
    assert_eq!(report.files.len(), 1);
}

#[test]
fn another_tools_json_is_refused_by_name() {
    let path = write(
        "aede_report_foreign.json",
        r#"{"format": "something-else"}"#,
    );
    let error = read_report(&path).expect_err("not a report");
    std::fs::remove_file(&path).ok();
    match error {
        ImportError::NotAReport { found } => assert_eq!(found, "something-else"),
        other => panic!("wrong error: {other:?}"),
    }
}

#[test]
fn a_report_is_recognised_without_being_parsed() {
    // A scan walks past every file in the library; it must be able to tell
    // a report from any other .json without reading the whole of it.
    let report = write("aede_sniff_report.json", &example(""));
    let other = write("aede_sniff_other.json", r#"{"hello": "world"}"#);
    let nested = write(
        "aede_sniff_nested_format.json",
        r#"{"comment":{"format":"flaccompagnon-report"},"abandoned":["#,
    );
    let reordered = write(
        "aede_sniff_reordered_format.json",
        r#"{"version":1,"format":"flaccompagnon\u002dreport","report":{"files":["#,
    );
    let padded = write(
        "aede_sniff_padded.json",
        &format!("{}{}", " ".repeat(SNIFF_BYTES * 2), example("")),
    );
    assert!(looks_like_a_report(&report));
    assert!(!looks_like_a_report(&other), "someone else's JSON");
    assert!(
        !looks_like_a_report(&nested),
        "a nested value is only commentary"
    );
    assert!(
        looks_like_a_report(&reordered),
        "the format can follow earlier fields"
    );
    assert!(
        !looks_like_a_report(&padded),
        "the marker has to be near the head, or the sniff is not cheap"
    );
    assert!(
        !looks_like_a_report(Path::new("/nowhere/at/all.json")),
        "an unreadable file is not a report"
    );
    for path in [report, other, nested, reordered, padded] {
        std::fs::remove_file(&path).ok();
    }
}

#[test]
fn a_report_from_a_later_tool_is_refused_rather_than_half_read() {
    let text = example("").replace("\"version\": 1", "\"version\": 99");
    let path = write("aede_report_future.json", &text);
    let error = read_report(&path).expect_err("too new");
    std::fs::remove_file(&path).ok();
    assert!(matches!(error, ImportError::Version { found: 99 }));
}

/// A catalog holding one file, built by hand: matching needs a path, a
/// size and a date, and nothing else.
fn catalog_holding(path: &str, size: u64, mtime: u64) -> Catalog {
    let mut catalog = Catalog::default();
    catalog.files.push(crate::model::AudioFile {
        id: 0,
        path: path.to_string(),
        size,
        mtime,
        ..Default::default()
    });
    catalog
}

fn record_for(path: &str, size: u64, mtime: u64) -> FileAnalysis {
    FileAnalysis {
        path: path.to_string(),
        source: "flaccompagnon".into(),
        source_version: 1,
        size_bytes: size,
        modified_unix: mtime,
        md5_state: Some("Match".into()),
        ..Default::default()
    }
}

#[test]
fn a_record_naming_the_file_by_another_route_still_finds_it() {
    // Watched folders are stored canonical, so a report written against a
    // symbolic link — or against /var where macOS says /private/var — names
    // the same file by a string that will never compare equal.
    let mut catalog = catalog_holding("/private/var/music/01 So What.flac", 500, 10);
    let record = record_for("/var/music/01 So What.flac", 500, 10);

    let outcome = merge_into(&mut catalog, vec![record], 99);
    assert_eq!(outcome.matched, 0, "the path itself does not match");
    assert_eq!(outcome.moved, 1, "but the name and the size do");
    assert_eq!(outcome.attached(), 1);
    assert_eq!(
        catalog.analyses[0].path, "/private/var/music/01 So What.flac",
        "and it is refiled under where the file is, so it attaches directly next time"
    );
    assert_eq!(catalog.analyses[0].imported_at, 99);
    assert_eq!(catalog.pending_analyses(), 0);
}

#[test]
fn matching_a_file_is_not_the_same_as_describing_it() {
    // The trap: name and size agree, so the record is *about* this file —
    // but the date says it was written to since, so it no longer describes
    // it. Matching by name and size must not skip that test.
    let mut catalog = catalog_holding("/music/01 So What.flac", 500, 20);
    let record = record_for("/elsewhere/01 So What.flac", 500, 10);

    let outcome = merge_into(&mut catalog, vec![record], 0);
    assert_eq!(outcome.moved, 0);
    assert_eq!(outcome.stale, 1);
    assert!(catalog.analyses.is_empty(), "nothing is stored");
    // Named by where the *file* actually is, not by what the report called
    // it — the record found the file by name and size, and that is the
    // folder somebody needs to point FlacCompagnon at again.
    assert_eq!(
        outcome.stale_folders,
        BTreeMap::from([("/music".to_string(), 1)]),
        "a discarded record still says where FlacCompagnon has to run again"
    );
}

#[test]
fn a_record_stale_by_its_own_path_still_names_the_folder() {
    // The other route to the same outcome: the path matches exactly, so
    // there was never a name-and-size lookup to read a folder from — the
    // record's own path is the only one there is.
    let mut catalog = catalog_holding("/music/Blizzard of Ozz/01.flac", 500, 20);
    let record = record_for("/music/Blizzard of Ozz/01.flac", 500, 10);

    let outcome = merge_into(&mut catalog, vec![record], 0);
    assert_eq!(outcome.matched, 0);
    assert_eq!(outcome.stale, 1);
    assert_eq!(
        outcome.stale_folders,
        BTreeMap::from([("/music/Blizzard of Ozz".to_string(), 1)])
    );
}

#[test]
fn stale_folders_are_capped_the_same_way_waiting_ones_are() {
    // The exact shape `the_cap_bounds_the_rows_and_not_the_counts` checks
    // for `waiting_folders`: more distinct folders than can be listed must
    // not lose the true count of the ones that are.
    let mut catalog = Catalog::default();
    let mut records = Vec::new();
    for folder in 0..FOLDERS_SHOWN + 5 {
        let path = format!("/music/album{folder:02}/01.flac");
        catalog.files.push(crate::model::AudioFile {
            id: folder as u32,
            path: path.clone(),
            size: 500,
            mtime: 20,
            ..Default::default()
        });
        for track in 0..3 {
            let _ = track;
            records.push(record_for(&path, 500, 10));
        }
    }
    let outcome = merge_into(&mut catalog, records, 0);
    assert_eq!(outcome.stale, (FOLDERS_SHOWN + 5) * 3);
    assert_eq!(outcome.stale_folders.len(), FOLDERS_SHOWN);
    assert!(
        outcome.stale_folders.values().all(|&n| n == 3),
        "a folder that is shown is shown whole: {:?}",
        outcome.stale_folders
    );
}

#[test]
fn a_record_waits_when_nothing_matches_it_yet() {
    let mut catalog = Catalog::default();
    let outcome = merge_into(&mut catalog, vec![record_for("/music/a.flac", 500, 10)], 0);
    assert_eq!(outcome.waiting, 1);
    assert_eq!(
        outcome.waiting_folders,
        BTreeMap::from([("/music".to_string(), 1)]),
        "reported by the folder to scan, not by the file name in it"
    );
    assert_eq!(catalog.analyses.len(), 1, "kept, not thrown away");

    // The scan brings the file in — under another name for the same path.
    catalog.files.push(crate::model::AudioFile {
        id: 0,
        path: "/library/a.flac".into(),
        size: 500,
        mtime: 10,
        ..Default::default()
    });
    assert_eq!(reconcile(&mut catalog), 1);
    assert_eq!(catalog.analyses[0].path, "/library/a.flac");
    assert_eq!(reconcile(&mut catalog), 0, "and it is not done twice");
}

#[test]
fn an_album_of_waiting_records_is_reported_as_one_folder() {
    // A report of a whole album is one decision — scan that folder, or
    // decide it is gone — and naming every track spends fourteen rows to
    // say it once. The count is what carries the volume.
    let mut catalog = Catalog::default();
    let records: Vec<FileAnalysis> = (1..=14)
        .map(|n| {
            record_for(
                &format!("/music/Blizzard of Ozz/{n:02} track.flac"),
                500,
                10,
            )
        })
        .collect();
    let outcome = merge_into(&mut catalog, records, 0);
    assert_eq!(outcome.waiting, 14);
    assert_eq!(
        outcome.waiting_folders,
        BTreeMap::from([("/music/Blizzard of Ozz".to_string(), 14)]),
        "one row, and it says how many"
    );
}

#[test]
fn the_cap_bounds_the_rows_and_not_the_counts() {
    // More folders than can be shown: the ones listed must still carry
    // their true totals, or the report understates what is waiting in the
    // very folders it does name.
    let mut catalog = Catalog::default();
    let mut records = Vec::new();
    for folder in 0..FOLDERS_SHOWN + 5 {
        for track in 0..3 {
            records.push(record_for(
                &format!("/music/album{folder:02}/{track}.flac"),
                500,
                10,
            ));
        }
    }
    let outcome = merge_into(&mut catalog, records, 0);
    assert_eq!(outcome.waiting, (FOLDERS_SHOWN + 5) * 3);
    assert_eq!(outcome.waiting_folders.len(), FOLDERS_SHOWN);
    assert!(
        outcome.waiting_folders.values().all(|&n| n == 3),
        "a folder that is shown is shown whole: {:?}",
        outcome.waiting_folders
    );
}

#[test]
fn a_record_filed_under_the_real_path_beats_one_that_is_guessed_at() {
    // Two records of the same source could otherwise land on one file: the
    // one that was attached deliberately must survive.
    let mut catalog = catalog_holding("/music/a.flac", 500, 10);
    catalog.analyses.push(FileAnalysis {
        detail: Some("attached".into()),
        ..record_for("/music/a.flac", 500, 10)
    });
    catalog.analyses.push(FileAnalysis {
        detail: Some("waiting".into()),
        ..record_for("/elsewhere/a.flac", 500, 10)
    });

    assert_eq!(reconcile(&mut catalog), 0);
    assert_eq!(catalog.analyses.len(), 2, "the waiting one is left waiting");
    let attached: Vec<&str> = catalog
        .analyses
        .iter()
        .filter(|a| a.path == "/music/a.flac")
        .filter_map(|a| a.detail.as_deref())
        .collect();
    assert_eq!(attached, vec!["attached"]);
}

#[test]
fn an_analysis_expires_with_the_bytes_it_describes() {
    let a = FileAnalysis {
        size_bytes: 100,
        modified_unix: 10,
        ..FileAnalysis::default()
    };
    assert!(a.still_applies(100, 10));
    assert!(!a.still_applies(101, 10), "re-encoded");
    assert!(!a.still_applies(100, 11), "re-tagged");
}

#[test]
fn a_lossy_ancestry_is_suspect_however_it_was_found() {
    let detected = FileAnalysis {
        transcoding: Some("detected".into()),
        ..FileAnalysis::default()
    };
    let suspected = FileAnalysis {
        transcoding: Some("suspected".into()),
        ..FileAnalysis::default()
    };
    let upscaled = FileAnalysis {
        upscaling: Some(true),
        ..FileAnalysis::default()
    };
    let clean = FileAnalysis {
        transcoding: Some("none".into()),
        upscaling: Some(false),
        upsampling: Some(false),
        ..FileAnalysis::default()
    };
    assert!(detected.suspect_encoding());
    assert!(suspected.suspect_encoding());
    assert!(upscaled.suspect_encoding());
    assert!(!clean.suspect_encoding());
    // Nothing measured is not a suspicion.
    assert!(!FileAnalysis::default().suspect_encoding());
}

#[test]
fn m0_audit_a_newer_waiting_report_can_replace_current_exact_evidence_after_ambiguity_clears() {
    fn dated_report(
        dir: &TestDirectory,
        name: &str,
        row: Json,
        seconds: u64,
    ) -> (FileAnalysis, std::path::PathBuf, Vec<u8>) {
        let explicit_zero = row.get(RESULT_DATE_FIELD).is_some();
        let mut report = Json::obj();
        report.set("root", dir.path.to_str().unwrap().into());
        report.set("files", Json::Arr(vec![row]));
        let mut document = Json::obj();
        document.set("format", FLACCOMPAGNON_FORMAT.into());
        document.set("version", 1u32.into());
        document.set("report", report);
        let path =
            std::path::PathBuf::from(dir.file(name, document.to_string_compact().as_bytes()));
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds))
            .unwrap();
        let actual_date = crate::clock::mtime_nanoseconds(&std::fs::metadata(&path).unwrap());
        assert!(actual_date > 0);
        let record = read_report(&path).unwrap().files.remove(0);
        assert_eq!(
            record.result_at_ns,
            if explicit_zero { 0 } else { actual_date },
            "measurement dates come from the real report or its explicit legacy-zero field"
        );
        let bytes = std::fs::read(&path).unwrap();
        (record, path, bytes)
    }

    let anchor = 1_700_000_000;
    let mut failures = Vec::new();
    for (case, exact_undated, waiting_undated, waiting_seconds, newer) in [
        ("newer", false, false, anchor + 2, true),
        ("older", false, false, anchor - 2, false),
        ("equal", false, false, anchor, false),
        ("waiting-undated", false, true, anchor + 2, false),
        ("exact-undated", true, false, anchor + 2, false),
    ] {
        for sqlite in [false, true] {
            for full in [false, true] {
                let label = format!("{case}_sqlite{sqlite}_full{full}");
                let dir = TestDirectory::new(&format!("current_exact_waiting_date_{label}"));
                let music = dir.path.join("Music");
                let data = dir.path.join("data");
                std::fs::create_dir(&music).unwrap();
                std::fs::create_dir(&data).unwrap();
                let first = music.join("a.flac");
                let duplicate = music.join("b.flac");
                let bytes = include_bytes!("../tests/fixtures/track.flac");
                std::fs::write(&first, bytes).unwrap();
                std::fs::write(&duplicate, bytes).unwrap();
                let roots = [music];
                let options = crate::scan::ScanOptions {
                    threads: 1,
                    force_read: full,
                    ..Default::default()
                };
                let (mut previous, _) = crate::scan::scan(&roots, None, &options, |_| {}).unwrap();
                assert_eq!(
                    previous.files.len(),
                    2,
                    "two real byte-identical catalogue candidates"
                );
                let file = previous
                    .files
                    .iter()
                    .find(|file| file.path == first.to_str().unwrap())
                    .unwrap()
                    .clone();
                let digest = file_md5(&first).unwrap();
                let row = |path: &str, summary: &str, undated: bool| {
                    let mut row = Json::obj();
                    row.set("path", path.into());
                    row.set("size_bytes", file.size.into());
                    row.set("modified_unix", file.mtime.into());
                    row.set("file_md5", digest.clone().into());
                    let mut detections = Json::obj();
                    detections.set("summary", summary.into());
                    row.set("detections", detections);
                    row.set("unknown_measurement", format!("retained {summary}").into());
                    if undated {
                        row.set(RESULT_DATE_FIELD, "0".into());
                    }
                    row
                };
                // Reports stay outside the watched root: rescanning must use
                // retained conclusions rather than re-importing the files.
                let (exact, exact_report, exact_bytes) = dated_report(
                    &dir,
                    "exact.json",
                    row(&file.path, "exact current", exact_undated),
                    anchor,
                );
                assert_eq!(merge_into(&mut previous, vec![exact], 10).matched, 1);
                let exact = previous.analyses[0].clone();
                let independent = FileAnalysis {
                    source: "independent-tool".into(),
                    summary: Some("keep another source".into()),
                    ..exact.clone()
                };
                assert_eq!(
                    merge_into(&mut previous, vec![independent.clone()], 10).matched,
                    1
                );
                let former = dir.path.join("former").join("track.flac");
                let (waiting, waiting_report, waiting_bytes) = dated_report(
                    &dir,
                    "waiting.json",
                    row(
                        former.to_str().unwrap(),
                        "waiting candidate",
                        waiting_undated,
                    ),
                    waiting_seconds,
                );
                let imported = merge_into(&mut previous, vec![waiting], 20);
                assert_eq!(
                    imported.waiting, 1,
                    "two identical files must initially refuse a guessed destination"
                );
                assert_eq!(previous.pending_analyses(), 1);
                let waiting = previous
                    .analyses
                    .iter()
                    .find(|record| record.path == former.to_str().unwrap())
                    .unwrap()
                    .clone();
                let _lock = crate::store_lock::StoreLock::acquire(&data).unwrap();
                let catalog_path = data.join(if sqlite {
                    crate::store::sqlite::FILE
                } else {
                    crate::store::CATALOG_FILE
                });
                crate::store::save(&previous, &catalog_path).unwrap();
                let previous = crate::store::load(&catalog_path).unwrap().unwrap();
                assert_eq!(previous.pending_analyses(), 1);
                std::fs::remove_file(&duplicate).unwrap();
                let (refreshed, report) =
                    crate::scan::scan(&roots, Some(&previous), &options, |_| {}).unwrap();
                assert_eq!(refreshed.files.len(), 1);
                assert_eq!(report.removed, 1);
                assert_eq!(
                    report.reports, 0,
                    "external report files were not re-imported during the scan"
                );
                let selected = refreshed
                    .analyses
                    .iter()
                    .find(|record| record.path == file.path && record.source == "flaccompagnon")
                    .unwrap();
                let expected = if newer { &waiting } else { &exact };
                if selected.result_at_ns != expected.result_at_ns
                    || selected.summary != expected.summary
                    || selected.source_data != expected.source_data
                    || selected.imported_at != expected.imported_at
                {
                    failures.push(format!(
                        "{label}: selected {:?} at {} instead of {:?} at {}",
                        selected.summary,
                        selected.result_at_ns,
                        expected.summary,
                        expected.result_at_ns
                    ));
                }
                if refreshed.pending_analyses() != usize::from(!newer)
                    || report.attached != usize::from(newer)
                {
                    failures.push(format!(
                        "{label}: pending={} attached={}",
                        refreshed.pending_analyses(),
                        report.attached
                    ));
                }
                assert!(selected.still_applies(file.size, file.mtime));
                assert_eq!(
                    refreshed
                        .analyses
                        .iter()
                        .find(|record| record.source == "independent-tool")
                        .unwrap(),
                    &independent
                );

                if case == "newer" {
                    // Legacy conclusions can retain several exact rows for
                    // one source. A later vector position is not authority
                    // over a newer dated row or an undated current result.
                    let (mut latest, latest_report, latest_bytes) = dated_report(
                        &dir,
                        "legacy-latest.json",
                        row(&file.path, "current legacy maximum", false),
                        anchor + 4,
                    );
                    latest.imported_at = exact.imported_at;
                    let (mut undated, undated_report, undated_bytes) = dated_report(
                        &dir,
                        "legacy-undated.json",
                        row(&file.path, "current legacy unknown", true),
                        anchor + 4,
                    );
                    undated.imported_at = exact.imported_at;
                    assert!(latest.result_at_ns > waiting.result_at_ns);
                    assert!(waiting.result_at_ns > exact.result_at_ns);
                    assert_eq!(undated.result_at_ns, 0);
                    for (duplicates, decisive) in
                        [("known-maximum", &latest), ("unknown-veto", &undated)]
                    {
                        for reverse in [false, true] {
                            let mut current = [decisive.clone(), exact.clone()];
                            if reverse {
                                current.reverse();
                            }
                            let before = vec![
                                waiting.clone(),
                                current[0].clone(),
                                independent.clone(),
                                current[1].clone(),
                            ];
                            let mut legacy = refreshed.clone();
                            legacy.analyses = before.clone();
                            crate::store::save(&legacy, &catalog_path).unwrap();
                            let mut legacy = crate::store::load(&catalog_path).unwrap().unwrap();
                            assert_eq!(
                                legacy.analyses, before,
                                "legacy exact duplicates and vector order are admitted without a read-side rewrite"
                            );
                            let attached = reconcile(&mut legacy);
                            if attached != 0 || legacy.analyses != before {
                                failures.push(format!("{label} {duplicates} reversed={reverse}: attached={attached}; protected current/waiting rows changed"));
                            }
                        }
                    }
                    assert_eq!(std::fs::read(&latest_report).unwrap(), latest_bytes);
                    assert_eq!(std::fs::read(&undated_report).unwrap(), undated_bytes);
                }

                crate::store::save(&refreshed, &catalog_path).unwrap();
                let stored = crate::store::load(&catalog_path).unwrap().unwrap();
                assert_eq!(
                    stored.analyses, refreshed.analyses,
                    "dates, source entry, attribution and waiting evidence survive publication"
                );
                assert_eq!(std::fs::read(&first).unwrap(), bytes);
                assert!(!duplicate.exists());
                assert_eq!(std::fs::read(&exact_report).unwrap(), exact_bytes);
                assert_eq!(std::fs::read(&waiting_report).unwrap(), waiting_bytes);
                assert!(!crate::user::user_path(&data).exists());
                assert!(!crate::sources::sources_path(&data).exists());
            }
        }
    }
    assert!(
        failures.is_empty(),
        "newer dated waiting evidence must converge after byte identity becomes unique: {failures:#?}"
    );
}

#[test]
fn skipped_checks_never_become_negative_results_after_import_or_reload() {
    let report = example(r#", "analyses_run":["loudness","future"], "integrated_lufs":-18.25"#);
    let parsed = parse_report(&report).unwrap();
    let row = &parsed.files[0];
    assert_eq!(row.integrated_lufs, Some(-18.25));
    assert_eq!(row.clipped, None);
    assert_eq!(row.clip_events, None);
    assert_eq!(row.true_peak_dbtp, None);
    assert_eq!(row.md5_state, None);
    assert_eq!(row.summary, None);
    assert_eq!(row.upscaling, None);
    assert_eq!(row.transcoding, None);
    assert_eq!(row.real_bit_depth, None);
    assert_eq!(row.cutoff_hz, None);
    assert_eq!(row.dr_db, None);
    assert_eq!(row.fake_stereo, None);
    let mut old = row.clone();
    old.clipped = Some(false);
    old.transcoding = Some("none".into());
    let saved = crate::store::analysis_to_json(&old);
    assert_eq!(&crate::store::analysis_from_json(&saved).unwrap(), row);
}

#[test]
fn malformed_check_lists_cannot_imply_full_coverage() {
    for names in [r#""all""#, "[1]", "[false]", "[{}]"] {
        let report = example(&format!(r#", "analyses_run": {names}"#));
        assert!(parse_report(&report).is_err());
    }
}
