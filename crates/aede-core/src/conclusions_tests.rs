use super::*;

#[test]
fn malformed_present_tables_are_not_read_as_empty_conclusions() {
    for table in ["file", "analysis", "loudness_track", "loudness_programme"] {
        let mut value = to_json(&Conclusions::default());
        value.set(table, Json::obj());
        assert!(
            from_json(&value).is_err(),
            "{table} must be an array when present"
        );
    }
}

#[test]
fn legacy_decoder_loudness_is_expired_without_erasing_attributed_reports() {
    let mut stored = Conclusions::default();
    stored.loudness_tracks.insert(
        "/music/float.wv".into(),
        CachedTrack {
            size: 42,
            mtime: 7,
            mtime_subseconds: Some(0),
            file_revision: "fixture-v1".into(),
            measurement: None,
        },
    );
    stored.loudness_programmes.push(CachedProgramme {
        listening_stereo: false,
        files: vec![ProgrammeFile {
            dsd_pcm_rate: 88200,
            assume_alac_layout: false,
            selection: None,
            path: "/music/float.wv".into(),
            size: 42,
            mtime: 7,
            mtime_subseconds: Some(0),
            file_revision: "fixture-v1".into(),
        }],
        measurement: None,
    });
    let imported = FileAnalysis {
        path: "/music/float.wv".into(),
        source: "flaccompagnon".into(),
        integrated_lufs: Some(-16.),
        ..Default::default()
    };
    stored.analyses.push(imported.clone());
    let mut legacy = to_json(&stored);
    if let Json::Obj(fields) = &mut legacy {
        fields.remove("loudness_decoder_revision");
    }
    let restored = from_json(&legacy).unwrap();
    assert!(restored.loudness_tracks.is_empty());
    assert!(restored.loudness_programmes.is_empty());
    assert_eq!(restored.analyses, vec![imported]);
    assert_eq!(stored.loudness_tracks.len(), 1);
    let mut prior_admission = to_json(&stored);
    if let Json::Obj(fields) = &mut prior_admission {
        fields.remove("pcm_admission_revision");
    }
    let restored = from_json(&prior_admission).unwrap();
    assert!(restored.loudness_tracks.is_empty());
    assert!(restored.loudness_programmes.is_empty());
    assert_eq!(restored.analyses, stored.analyses);
    let mut unverified_md5_admission = to_json(&stored);
    unverified_md5_admission.set(
        "pcm_admission_revision",
        "native-format-admission-v10".into(),
    );
    let restored = from_json(&unverified_md5_admission).unwrap();
    assert!(
        restored.loudness_tracks.is_empty(),
        "the pre-MD5 source policy must not bypass current admission"
    );
    assert!(restored.loudness_programmes.is_empty());
    assert_eq!(
        restored.analyses, stored.analyses,
        "attributed reports remain readable"
    );
}

#[test]
fn malformed_analysis_rows_are_refused_without_rewriting_either_store() {
    #[cfg(unix)]
    let directory = crate::store_lock::test_support::Directory::new("analysis_rows");
    #[cfg(unix)]
    let catalog_path = store::catalog_path(directory.path());
    #[cfg(unix)]
    let held_path = conclusions_path(directory.path());
    let catalog = Catalog::default();
    #[cfg(unix)]
    let catalog_bytes = store::to_json(&catalog).to_string_compact();
    #[cfg(unix)]
    std::fs::write(&catalog_path, &catalog_bytes).unwrap();
    for row in [
        "null",
        "{}",
        r#"{"path":12}"#,
        r#"{"path":""}"#,
        r#"{"path":"/music/invalid\u0000.flac"}"#,
        r#"{"path":"/music/a.flac","real_bit_depth":65552}"#,
        r#"{"path":"/music/a.flac","size_bytes":"42"}"#,
        r#"{"path":"/music/a.flac","fake_stereo":"false"}"#,
        r#"{"path":"/music/a.flac","source_data":[]}"#,
        r#"{"path":"/music/a.flac","summary":12}"#,
        r#"{"path":"/music/a.flac","result_at_ns":1,"result_at_ns_exact":"2"}"#,
        r#"{"path":"/music/a.flac","result_at_ns":1,"result_at_ns_exact":"+1"}"#,
        r#"{"path":"/music/a.flac","result_at_ns":1,"result_at_ns_exact":null}"#,
        r#"{"path":"/music/a.flac","result_at_ns":1,"result_at_ns_exact":"18446744073709551616"}"#,
    ] {
        let mut document = to_json(&Conclusions::default());
        document.set("analysis", Json::Arr(vec![json::parse(row).unwrap()]));
        assert!(from_json(&document).is_err(), "invalid analysis: {row}");
        #[cfg(unix)]
        {
            let bytes = document.to_string_compact();
            std::fs::write(&held_path, &bytes).unwrap();
            assert!(store::save(&catalog, &catalog_path).is_err());
            assert_eq!(std::fs::read_to_string(&held_path).unwrap(), bytes);
            assert_eq!(
                std::fs::read_to_string(&catalog_path).unwrap(),
                catalog_bytes
            );
        }
        let mut legacy = store::to_json(&catalog);
        legacy.set("analysis", document.get("analysis").unwrap().clone());
        assert!(
            store::from_json(&legacy).is_err(),
            "invalid legacy analysis: {row}"
        );
    }
}

#[test]
fn retained_file_conclusions_require_usable_paths() {
    for (path, accepted) in [
        (r"\\nas\music\track.flac", true),
        ("", false),
        ("/music/invalid\0.flac", false),
    ] {
        let mut file = Json::obj();
        file.set("path", path.into());
        file.set("size", 42u64.into());
        file.set("mtime", 7u64.into());
        let mut track = file.clone();
        track.set("file_revision", "fixture-v1".into());
        track.set("measurement", Json::Null);
        let mut programme = Json::obj();
        programme.set("file", Json::Arr(vec![track.clone()]));
        programme.set("measurement", Json::Null);
        for (table, row) in [
            ("file", file),
            ("loudness_track", track),
            ("loudness_programme", programme),
        ] {
            let mut document = to_json(&Conclusions::default());
            document.set(table, Json::Arr(vec![row]));
            assert_eq!(from_json(&document).is_ok(), accepted, "{table}: {path:?}");
        }
    }
}

#[cfg(unix)]
#[test]
fn conclusions_save_cannot_follow_a_preexisting_temporary_symlink() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let sandbox = std::env::temp_dir().join(format!(
        "aede_conclusions_safety_{}_{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&sandbox).unwrap();
    let path = conclusions_path(&sandbox);
    let protected = sandbox.join("protected.txt");
    std::fs::write(&protected, b"keep these bytes").unwrap();
    let temporary = path.with_extension("json.tmp");
    std::os::unix::fs::symlink(&protected, &temporary).unwrap();
    save(&Conclusions::default(), &path).unwrap();
    assert_eq!(std::fs::read(&protected).unwrap(), b"keep these bytes");
    assert!(
        !std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(load(&path).unwrap().is_some());
    assert_eq!(std::fs::read_link(temporary).unwrap(), protected);
    std::fs::remove_dir_all(sandbox).unwrap();
}

#[test]
fn persisted_analysis_retains_measurements_and_legacy_absence() {
    let analysis = FileAnalysis {
        path: "/music/one.flac".into(),
        source: "flaccompagnon".into(),
        source_version: 8,
        imported_at: 10,
        result_at_ns: 9_007_199_254_740_993,
        size_bytes: 42,
        modified_unix: 7,
        file_md5: Some("0123456789abcdef0123456789abcdef".into()),
        source_data: Some(json::parse(r#"{"future_measurement":[1,2,3]}"#).unwrap()),
        md5_state: Some("Match".into()),
        md5_detail: Some("verified".into()),
        real_bit_depth: Some(24),
        requant_rate: Some(0.0),
        fake_stereo: Some(false),
        ext_mismatch: Some(false),
        transcoding: Some("none".into()),
        upscaling: Some(false),
        upsampling: Some(false),
        summary: Some("lossless".into()),
        detail: Some("retained source wording".into()),
        cutoff_hz: Some(20_000.0),
        cutoff_ratio: Some(0.9),
        dr_db: Some(12.0),
        peak_dbfs: Some(-1.0),
        true_peak_dbtp: Some(-0.5),
        integrated_lufs: Some(-14.0),
        clipped_samples: Some(0),
        clip_events: Some(0),
        clipped: Some(false),
        error: None,
    };
    let stored = Conclusions {
        analyses: vec![analysis.clone()],
        ..Default::default()
    };
    let serialized = to_json(&stored).to_string_compact();
    assert_eq!(
        from_json(&json::parse(&serialized).unwrap())
            .unwrap()
            .analyses,
        vec![analysis]
    );
    let legacy = store::analysis_from_json(
        &json::parse(r#"{"path":"/music/old.flac","fake_stereo":null}"#).unwrap(),
    )
    .unwrap();
    assert!(legacy.fake_stereo.is_none());
    assert!(legacy.real_bit_depth.is_none());
    assert_eq!(legacy.result_at_ns, 0);
    for date in [0, 1, (1 << 53) - 1, (1 << 53) + 1, u64::MAX] {
        let original = FileAnalysis {
            path: "/music/date.flac".into(),
            result_at_ns: date,
            ..Default::default()
        };
        let bytes = store::analysis_to_json(&original).to_string_compact();
        assert_eq!(
            store::analysis_from_json(&json::parse(&bytes).unwrap())
                .unwrap()
                .result_at_ns,
            date
        );
    }
}
use crate::audit::integrity::Verdict;
use crate::model::{AudioFile, IntegrityRecord};

fn catalog() -> Catalog {
    Catalog {
        files: vec![AudioFile {
            id: 0,
            path: "/music/track.flac".into(),
            size: 42,
            mtime: 7,
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn verdict() -> IntegrityRecord {
    IntegrityRecord {
        verdict: Verdict::Intact,
        method: "flac-frame-crc".into(),
        checked_at: 10,
    }
}

#[test]
fn legacy_blank_fingerprints_keep_the_other_evidence_but_malformed_records_are_refused() {
    let mut graph = catalog();
    graph.files[0].integrity = Some(verdict());
    graph.analyses.push(FileAnalysis {
        path: graph.files[0].path.clone(),
        source: "flaccompagnon".into(),
        integrated_lufs: Some(-16.0),
        ..Default::default()
    });
    let mut document = to_json(&Conclusions::from_catalog(&graph));
    let mut row = document.get("file").unwrap().as_arr().unwrap()[0].clone();
    let mut with_print = |raw: &str| {
        row.set("fingerprint", json::parse(raw).unwrap());
        document.set("file", Json::Arr(vec![row.clone()]));
        from_json(&document)
    };
    for raw in [
        "null",
        r#"{"data":"","seconds":30}"#,
        r#"{"data":" \t\r\n","seconds":30}"#,
        r#"{"data":"\u00a0","seconds":30}"#,
    ] {
        let held = with_print(raw).unwrap();
        let file = &held.files[&graph.files[0].path];
        assert_eq!(file.integrity, Some(verdict()));
        assert!(file.fingerprint.is_none(), "{raw}");
        assert_eq!(held.analyses, graph.analyses);
    }
    for raw in [
        "false",
        "[]",
        "{}",
        r#"{"data":true,"seconds":30}"#,
        r#"{"data":"AQAA"}"#,
        r#"{"seconds":30}"#,
        r#"{"data":"AQAA","seconds":0}"#,
        r#"{"data":" ","seconds":-1}"#,
        r#"{"data":" ","seconds":"30"}"#,
    ] {
        assert!(
            matches!(
                with_print(raw),
                Err(StoreError::ConclusionsInvalid("unreadable fingerprint"))
            ),
            "{raw}"
        );
    }
}

#[test]
fn results_live_outside_catalog_and_match_bytes() {
    let mut original = catalog();
    original.files[0].integrity = Some(verdict());
    original.files[0].fingerprint = Some(Fingerprint {
        data: "abc".into(),
        seconds: 12,
    });
    let stored = Conclusions::from_catalog(&original);
    let encoded = to_json(&stored);
    let read = from_json(&encoded).unwrap();
    assert_eq!(read.files.len(), 1);
    assert!(
        !crate::store::to_json(&original)
            .to_string_compact()
            .contains("integrity")
    );
    let mut fresh = catalog();
    read.attach(&mut fresh);
    assert_eq!(fresh.files[0].integrity, Some(verdict()));
    assert_eq!(fresh.files[0].fingerprint.as_ref().unwrap().data, "abc");
    fresh.files[0].mtime += 1;
    read.attach(&mut fresh);
    assert!(fresh.files[0].integrity.is_none());
    assert!(fresh.files[0].fingerprint.is_none());
}

#[test]
fn fallback_zero_timestamps_cannot_establish_unchanged_audio() {
    let mut original = catalog();
    original.files[0].mtime = 0;
    original.files[0].integrity = Some(verdict());
    let stored = Conclusions::from_catalog(&original);
    let before = to_json(&stored);
    let mut fresh = original.clone();
    stored.attach(&mut fresh);
    assert!(fresh.files[0].integrity.is_none());
    assert_eq!(
        to_json(&stored),
        before,
        "an uncertain read does not alter held evidence"
    );

    original
        .file_mtime_subseconds
        .insert(original.files[0].path.clone(), 0);
    let precise = Conclusions::from_catalog(&original);
    precise.attach(&mut original);
    assert_eq!(
        original.files[0].integrity,
        Some(verdict()),
        "an exact epoch timestamp remains usable"
    );
}

#[test]
fn subsecond_file_identity_roundtrips_and_expires_same_second_results() {
    let mut original = catalog();
    original
        .file_mtime_subseconds
        .insert(original.files[0].path.clone(), 123_456_789);
    original.files[0].integrity = Some(verdict());
    let stored = from_json(&to_json(&Conclusions::from_catalog(&original))).unwrap();
    let mut fresh = crate::store::from_json(&crate::store::to_json(&original)).unwrap();
    stored.attach(&mut fresh);
    assert_eq!(fresh.files[0].integrity, Some(verdict()));
    fresh
        .file_mtime_subseconds
        .insert(fresh.files[0].path.clone(), 123_456_790);
    stored.attach(&mut fresh);
    assert!(fresh.files[0].integrity.is_none());
    fresh.file_mtime_subseconds.clear();
    stored.attach(&mut fresh);
    assert!(
        fresh.files[0].integrity.is_none(),
        "unknown precision cannot establish the same bytes"
    );
}

#[test]
fn absent_files_wait_and_analyses_survive_a_full_scan() {
    let mut original = catalog();
    original.files[0].integrity = Some(verdict());
    original.analyses.push(FileAnalysis {
        path: "/music/missing.flac".into(),
        ..Default::default()
    });
    let mut gathered = Conclusions::from_catalog(&original);
    gathered.update_from_catalog(&Catalog {
        analyses: original.analyses.clone(),
        ..Default::default()
    });
    assert!(gathered.files.contains_key("/music/track.flac"));
    let mut returned = catalog();
    gathered.attach(&mut returned);
    assert_eq!(returned.files[0].integrity, Some(verdict()));
    assert_eq!(returned.analyses.len(), 1);
}

#[test]
fn unknown_format_is_refused_independently() {
    let mut document = to_json(&Conclusions::default());
    document.set("format_version", 99u32.into());
    assert!(matches!(
        from_json(&document),
        Err(StoreError::ConclusionsVersion { .. })
    ));
}

#[test]
fn playback_loudness_roundtrips_and_survives_catalog_updates() {
    let mut stored = Conclusions::default();
    let imported = FileAnalysis {
        path: "/music/one.wav".into(),
        source: "flaccompagnon".into(),
        source_version: 8,
        ..Default::default()
    };
    stored.analyses.push(imported.clone());
    let file = ProgrammeFile {
        dsd_pcm_rate: 88200,
        assume_alac_layout: false,
        selection: None,
        path: "/music/one.wav".into(),
        size: 100,
        mtime: 4,
        mtime_subseconds: Some(123_456_789),
        file_revision: "fixture-v1".into(),
    };
    let measurement = Measurement {
        integrated_lufs: -19.0,
        true_peak: Some(0.8),
    };
    stored.loudness_tracks.insert(
        file.path.clone(),
        CachedTrack {
            size: file.size,
            mtime: file.mtime,
            mtime_subseconds: file.mtime_subseconds,
            file_revision: file.file_revision.clone(),
            measurement: Some(measurement),
        },
    );
    stored.loudness_programmes.push(CachedProgramme {
        listening_stereo: false,
        files: vec![file],
        measurement: Some(measurement),
    });
    let mut restored = from_json(&to_json(&stored)).unwrap();
    let mut updated = catalog();
    updated.analyses.push(imported.clone());
    restored.update_from_catalog(&updated);
    assert_eq!(restored.loudness_tracks.len(), 1);
    assert_eq!(restored.loudness_programmes.len(), 1);
    assert_eq!(
        restored.loudness_programmes[0].measurement,
        Some(measurement)
    );
    assert_eq!(
        restored.loudness_programmes[0].files[0].mtime_subseconds,
        Some(123_456_789)
    );
    assert_eq!(
        restored
            .loudness_tracks
            .values()
            .next()
            .unwrap()
            .mtime_subseconds,
        Some(123_456_789)
    );
    for version in [1u32, 2, 3, 4, 5, 6] {
        let mut old_method = to_json(&restored);
        old_method.set("loudness_method_version", version.into());
        let expired = from_json(&old_method).unwrap();
        assert!(expired.loudness_tracks.is_empty());
        assert!(expired.loudness_programmes.is_empty());
        assert_eq!(expired.analyses, vec![imported.clone()]);
    }
}

#[test]
fn playback_loudness_refuses_malformed_file_evidence_without_discarding_legacy_rows() {
    let mut stored = Conclusions::default();
    stored.loudness_tracks.insert(
        "/music/one.wav".into(),
        CachedTrack {
            size: 100,
            mtime: 4,
            mtime_subseconds: None,
            file_revision: "fixture-v1".into(),
            measurement: None,
        },
    );
    stored.loudness_programmes.push(CachedProgramme {
        listening_stereo: false,
        files: vec![ProgrammeFile {
            dsd_pcm_rate: 88200,
            assume_alac_layout: false,
            selection: None,
            path: "/music/one.wav".into(),
            size: 100,
            mtime: 4,
            mtime_subseconds: None,
            file_revision: "fixture-v1".into(),
        }],
        measurement: None,
    });
    let serialized = to_json(&stored);
    let legacy = from_json(&serialized).expect("optional precision is backward-compatible");
    assert_eq!(legacy.loudness_tracks, stored.loudness_tracks);
    assert_eq!(legacy.loudness_programmes, stored.loudness_programmes);
    let current = ProgrammeFile {
        dsd_pcm_rate: 88200,
        assume_alac_layout: false,
        mtime_subseconds: Some(123),
        ..stored.loudness_programmes[0].files[0].clone()
    };
    assert!(!legacy.loudness_tracks["/music/one.wav"].matches(&current));
    for (field, values) in [
        (
            "mtime_subseconds",
            vec![
                Json::Null,
                (-1_i64).into(),
                1_000_000_000_u64.into(),
                "invalid".into(),
            ],
        ),
        (
            "file_revision",
            vec![
                Json::Null,
                17_u64.into(),
                "".into(),
                "\0".into(),
                "x".repeat(257).into(),
            ],
        ),
    ] {
        for value in values {
            for programme in [false, true] {
                let mut row = if programme {
                    serialized
                        .get("loudness_programme")
                        .unwrap()
                        .as_arr()
                        .unwrap()[0]
                        .get("file")
                        .unwrap()
                        .as_arr()
                        .unwrap()[0]
                        .clone()
                } else {
                    serialized.get("loudness_track").unwrap().as_arr().unwrap()[0].clone()
                };
                row.set(field, value.clone());
                let mut malformed = serialized.clone();
                if programme {
                    let mut programme = serialized
                        .get("loudness_programme")
                        .unwrap()
                        .as_arr()
                        .unwrap()[0]
                        .clone();
                    programme.set("file", Json::Arr(vec![row]));
                    malformed.set("loudness_programme", Json::Arr(vec![programme]));
                } else {
                    malformed.set("loudness_track", Json::Arr(vec![row]));
                }
                assert!(
                    from_json(&malformed).is_err(),
                    "invalid {field} must be an explicit error"
                );
            }
        }
    }
}

#[test]
fn loudness_programmes_keep_their_dsd_clock_and_legacy_caches_default_to_88200() {
    for rate in [88200, 176400, 352800] {
        let mut stored = Conclusions::default();
        stored.loudness_programmes.push(CachedProgramme {
            listening_stereo: false,
            measurement: None,
            files: vec![ProgrammeFile {
                dsd_pcm_rate: rate,
                assume_alac_layout: false,
                selection: None,
                path: "/music/source.dsf".into(),
                size: 100,
                mtime: 4,
                mtime_subseconds: Some(1),
                file_revision: "fixture-v1".into(),
            }],
        });
        let encoded = to_json(&stored).to_string_pretty();
        assert_eq!(
            from_json(&crate::json::parse(&encoded).unwrap())
                .unwrap()
                .loudness_programmes,
            stored.loudness_programmes
        );
        if rate == 88200 {
            let legacy = encoded.replace("\"dsd_pcm_rate\": 88200,", "");
            assert_ne!(legacy, encoded);
            assert_eq!(
                from_json(&crate::json::parse(&legacy).unwrap())
                    .unwrap()
                    .loudness_programmes,
                stored.loudness_programmes
            );
            for bad in ["null", "0", "192000", "\"176400\"", "true", "[]"] {
                let invalid = encoded.replace(
                    "\"dsd_pcm_rate\": 88200",
                    &format!("\"dsd_pcm_rate\": {bad}"),
                );
                assert!(from_json(&crate::json::parse(&invalid).unwrap()).is_err());
            }
        }
    }
}

#[test]
fn m0_audit_independent_integrity_provenance_refuses_malformed_fields_before_publication() {
    fn with_integrity(base: &Json, integrity: Option<Json>) -> Json {
        let mut document = base.clone();
        let mut rows = document.get("file").unwrap().as_arr().unwrap().to_vec();
        let Json::Obj(fields) = &mut rows[0] else {
            panic!("the fixture conclusion is an object");
        };
        match integrity {
            Some(value) => {
                fields.insert("integrity".into(), value);
            }
            None => {
                fields.remove("integrity");
            }
        }
        document.set("file", Json::Arr(rows));
        document
    }

    let mut graph = catalog();
    graph.files[0].integrity = Some(IntegrityRecord {
        verdict: Verdict::Damaged {
            detail: "retained frame failure".into(),
        },
        ..verdict()
    });
    let mut held = Conclusions::from_catalog(&graph);
    held.files.insert(
        "/music/waiting.flac".into(),
        FileConclusion {
            size: 99,
            mtime: 12,
            mtime_subseconds: Some(34),
            integrity: Some(verdict()),
            fingerprint: Some(Fingerprint {
                data: "waiting-fingerprint".into(),
                seconds: 17,
            }),
        },
    );
    held.analyses.push(FileAnalysis {
        path: "/music/waiting.flac".into(),
        source: "flaccompagnon".into(),
        result_at_ns: 123,
        integrated_lufs: Some(-16.0),
        ..Default::default()
    });
    let document = to_json(&held);
    assert_eq!(
        document.get("file").unwrap().as_arr().unwrap()[0]
            .field_str("path")
            .as_deref(),
        Some("/music/track.flac")
    );
    let original = from_json(&document).unwrap();
    assert_eq!(
        original.files[&graph.files[0].path].integrity,
        graph.files[0].integrity
    );
    assert_eq!(original.analyses, held.analyses);
    assert_eq!(
        original.files["/music/waiting.flac"]
            .fingerprint
            .as_ref()
            .unwrap()
            .data,
        "waiting-fingerprint"
    );

    // Missing/null legacy fields are unknown provenance, not malformed evidence.
    for value in [
        r#"{"state":"damaged"}"#,
        r#"{"state":"damaged","method":null,"detail":null,"checked_at":null}"#,
        r#"{"state":"damaged","method":"","detail":"","checked_at":0,"future_evidence":[false]}"#,
    ] {
        let restored = from_json(&with_integrity(
            &document,
            Some(json::parse(value).unwrap()),
        ))
        .unwrap();
        assert_eq!(
            restored.files[&graph.files[0].path].integrity,
            Some(IntegrityRecord {
                verdict: Verdict::Damaged {
                    detail: String::new()
                },
                method: String::new(),
                checked_at: 0,
            })
        );
        assert_eq!(restored.analyses, held.analyses);
    }
    for value in [None, Some(Json::Null)] {
        let restored = from_json(&with_integrity(&document, value)).unwrap();
        assert!(restored.files[&graph.files[0].path].integrity.is_none());
        assert_eq!(restored.files.len(), 2);
    }

    // Only the independent store refuses an unknown verdict. Legacy catalogue
    // readers must retain their documented degradation for future states.
    let future =
        json::parse(r#"{"state":"future-verdict","method":"new-method","checked_at":10}"#).unwrap();
    assert!(from_json(&with_integrity(&document, Some(future.clone()))).is_err());
    for version in 1..=store::FORMAT_VERSION {
        let mut legacy = with_integrity(&store::to_json(&graph), Some(future.clone()));
        legacy.set("format_version", version.into());
        assert!(
            store::from_json(&legacy).unwrap().files[0]
                .integrity
                .is_none()
        );
        let known = document.get("file").unwrap().as_arr().unwrap()[0]
            .get("integrity")
            .unwrap()
            .clone();
        let mut legacy = with_integrity(&store::to_json(&graph), Some(known));
        legacy.set("format_version", version.into());
        assert_eq!(
            store::from_json(&legacy).unwrap().files[0].integrity,
            graph.files[0].integrity
        );
    }

    let mut malformed = Vec::new();
    for field in ["method", "detail"] {
        for value in [
            Json::Bool(false),
            42u32.into(),
            Json::Arr(vec![]),
            Json::obj(),
        ] {
            malformed.push((field, value));
        }
    }
    for value in [
        Json::Bool(false),
        (-1i64).into(),
        0.5f64.into(),
        "10".into(),
        Json::Arr(vec![]),
        Json::obj(),
    ] {
        malformed.push(("checked_at", value));
    }
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let directory = crate::store_lock::test_support::Directory::new("integrity_provenance");
        let _lock = crate::store_lock::StoreLock::acquire(directory.path()).unwrap();
        let catalog_path = directory.path().join(if sqlite {
            "catalog.sqlite3"
        } else {
            store::CATALOG_FILE
        });
        let held_path = conclusions_path(directory.path());
        let mut replacement = graph.clone();
        replacement.roots.push("/newly-scanned-root".into());
        for (field, value) in &malformed {
            let mut integrity = document.get("file").unwrap().as_arr().unwrap()[0]
                .get("integrity")
                .unwrap()
                .clone();
            integrity.set(field, value.clone());
            let invalid = with_integrity(&document, Some(integrity));
            let label = format!("sqlite={sqlite} {field}={value:?}");
            if from_json(&invalid).is_ok() {
                failures.push(format!("{label}: parsed malformed evidence"));
            }
            store::save_catalog_only(&graph, &catalog_path).unwrap();
            let before_catalog = std::fs::read(&catalog_path).unwrap();
            let before_held = invalid.to_string_compact().into_bytes();
            std::fs::write(&held_path, &before_held).unwrap();
            if store::load(&catalog_path).is_ok() {
                failures.push(format!("{label}: loaded malformed independent store"));
            }
            assert_eq!(
                std::fs::read(&catalog_path).unwrap(),
                before_catalog,
                "loading is read-only"
            );
            assert_eq!(
                std::fs::read(&held_path).unwrap(),
                before_held,
                "loading is read-only"
            );
            if store::save(&replacement, &catalog_path).is_ok() {
                failures.push(format!("{label}: published over malformed evidence"));
            }
            if std::fs::read(&catalog_path).unwrap() != before_catalog {
                failures.push(format!("{label}: catalogue changed"));
            }
            if std::fs::read(&held_path).unwrap() != before_held {
                failures.push(format!("{label}: independent conclusions changed"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "malformed known integrity provenance must refuse before either publication: {failures:#?}"
    );
}
