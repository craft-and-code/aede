use super::*;
use crate::{
    analysis::FileAnalysis,
    json,
    model::{AudioFile, Release, Track},
};
fn fixture() -> Catalog {
    let mut catalog = Catalog::default();
    for id in 0..3 {
        let path = format!("/music/album/{id}.flac");
        catalog.files.push(AudioFile {
            id,
            path: path.clone(),
            size: 10,
            mtime: 2,
            ..Default::default()
        });
        catalog.tracks.push(Track {
            id,
            file_id: id,
            ..Default::default()
        });
        catalog.analyses.push(FileAnalysis { path: path.clone(), source: "flaccompagnon".into(), source_version: 1, size_bytes: 10, modified_unix: 2,
            source_data: Some(json::parse(&format!(r#"{{"path":"{path}","flac_md5":{{"state":"Match"}},"unknown_future":{{"value":42}},"size_bytes":10,"modified_unix":2}}"#)).unwrap()), ..Default::default() });
    }
    catalog.releases.push(Release {
        id: 0,
        folder: "/music/album".into(),
        track_ids: vec![1, 0],
        ..Default::default()
    });
    catalog
}

#[test]
fn export_keeps_large_unsigned_source_fields_exact_after_storage() {
    let original = r#"{
        "format": "flaccompagnon-report",
        "version": 1,
        "report": {"files": [{
            "path": "/music/album/0.flac",
            "size_bytes": 10,
            "modified_unix": 2,
            "clipping": {"clipped_samples": 9007199254740993},
            "future_evidence": {"counters": [18446744073709551615, 9007199254740995]}
        }]}
    }"#;
    let mut catalog = fixture();
    let imported = crate::analysis::parse_report(original).unwrap();
    assert_eq!(
        crate::analysis::merge_into(&mut catalog, imported.files, 3).matched,
        1
    );

    let retained = crate::conclusions::Conclusions::from_catalog(&catalog);
    let serialized = crate::conclusions::to_json(&retained).to_string_compact();
    let reloaded = crate::conclusions::from_json(&json::parse(&serialized).unwrap()).unwrap();
    reloaded.attach(&mut catalog);

    let output = report(&catalog, EntityKind::Track, 0).unwrap();
    let output: serde_json::Value = serde_json::from_str(&output).unwrap();
    let entry = &output["report"]["files"][0];
    assert_eq!(
        entry["clipping"]["clipped_samples"].as_u64(),
        Some(9_007_199_254_740_993)
    );
    assert_eq!(
        entry["future_evidence"]["counters"],
        serde_json::json!([u64::MAX, 9_007_199_254_740_995u64])
    );
}

#[test]
fn a_virtual_track_cannot_export_a_report_about_its_complete_source() {
    for (path, member) in [
        ("/music/album/disc.iso", "Album/02.flac"),
        ("/music/album/disc.ape", "02.flac"),
    ] {
        let mut catalog = fixture();
        catalog.files[1].path = path.into();
        catalog.analyses[1].path = path.into();
        catalog.analyses[1]
            .source_data
            .as_mut()
            .unwrap()
            .set("path", path.into());
        catalog.tracks[1].image_member = Some(member.into());

        assert_eq!(
            report(&catalog, EntityKind::Track, 1),
            Err(ExportError::MissingAnalysis)
        );
        assert_eq!(
            report(&catalog, EntityKind::Release, 0),
            Err(ExportError::MissingAnalysis)
        );
        assert!(report(&catalog, EntityKind::Track, 0).is_ok());
    }
}

#[test]
fn downloaded_reports_keep_legacy_measurement_dates_when_imported_again() {
    let mut catalog = fixture();
    let date = 1_750_000_000_000_000_100;
    catalog.analyses[0].result_at_ns = date;
    let original = catalog.analyses[0].clone();
    let downloaded = report(&catalog, EntityKind::Track, 0).unwrap();
    assert_eq!(catalog.analyses[0], original, "export remains read-only");
    let imported = crate::analysis::parse_report_at(&downloaded, date + 200).unwrap();
    assert_eq!(imported.files[0].result_at_ns, date);
    let mut entry = imported.files[0].source_data.clone().unwrap();
    if let json::Json::Obj(fields) = &mut entry {
        fields.remove(crate::analysis::RESULT_DATE_FIELD);
    }
    assert_eq!(entry, original.source_data.clone().unwrap());
    catalog.analyses[0].result_at_ns = date + 100;
    let outcome = crate::analysis::merge_into(&mut catalog, imported.files, 42);
    assert_eq!(outcome.older, 1);
    assert_eq!(catalog.analyses[0].result_at_ns, date + 100);

    let undated = report(&fixture(), EntityKind::Track, 0).unwrap();
    assert_eq!(
        crate::analysis::parse_report_at(&undated, date)
            .unwrap()
            .files[0]
            .result_at_ns,
        0,
        "an explicit unknown date must not become the download date"
    );
}

#[test]
fn extracts_one_track_from_an_album_or_artist_import_without_losing_source_fields() {
    let c = fixture();
    let output = json::parse(&report(&c, EntityKind::Track, 1).unwrap()).unwrap();
    assert_eq!(
        output.field_str("format").as_deref(),
        Some("flaccompagnon-report")
    );
    let inner = output.get("report").unwrap();
    let mut expected = c.analyses[1].source_data.clone().unwrap();
    expected.set("aede_result_at_ns", "0".into());
    assert_eq!(inner.get("files").unwrap().as_arr().unwrap(), &[expected]);
    assert_eq!(inner.get("has_flac").unwrap().as_bool(), Some(true));
    assert_eq!(
        crate::analysis::parse_report(&report(&c, EntityKind::Track, 1).unwrap())
            .unwrap()
            .files
            .len(),
        1
    );
}
#[test]
fn combines_individual_track_reports_in_album_order_without_unrelated_files() {
    let c = fixture();
    let output = json::parse(&report(&c, EntityKind::Release, 0).unwrap()).unwrap();
    let mut expected_first = c.analyses[1].source_data.clone().unwrap();
    expected_first.set("aede_result_at_ns", "0".into());
    let mut expected_second = c.analyses[0].source_data.clone().unwrap();
    expected_second.set("aede_result_at_ns", "0".into());
    assert_eq!(
        output
            .get("report")
            .unwrap()
            .get("files")
            .unwrap()
            .as_arr()
            .unwrap(),
        &[expected_first, expected_second]
    );
    assert_eq!(
        output.get("report").unwrap().field_str("root").as_deref(),
        Some("/music/album")
    );
}
#[test]
fn refuses_partial_stale_legacy_and_newer_reports_without_inventing_measurements() {
    let mut c = fixture();
    c.analyses.remove(0);
    assert_eq!(
        report(&c, EntityKind::Release, 0),
        Err(ExportError::MissingAnalysis)
    );
    let mut c = fixture();
    c.analyses[0].modified_unix = 1;
    assert_eq!(
        report(&c, EntityKind::Track, 0),
        Err(ExportError::StaleAnalysis)
    );
    let mut c = fixture();
    c.analyses[0].source_data = None;
    assert_eq!(
        report(&c, EntityKind::Track, 0),
        Err(ExportError::IncompleteAnalysis)
    );
    let mut c = fixture();
    c.analyses[0].source_version = 2;
    assert_eq!(
        report(&c, EntityKind::Track, 0),
        Err(ExportError::UnsupportedVersion)
    );
    assert_eq!(
        report(&c, EntityKind::Artist, 0),
        Err(ExportError::InvalidSelection)
    );
    assert_eq!(
        report(&c, EntityKind::Track, 99),
        Err(ExportError::InvalidSelection)
    );
}
#[test]
fn moved_source_entries_retain_their_original_attribution() {
    let mut c = fixture();
    c.analyses[0]
        .source_data
        .as_mut()
        .unwrap()
        .set("path", json::Json::Str("/old-library/0.flac".into()));
    let output = json::parse(&report(&c, EntityKind::Track, 0).unwrap()).unwrap();
    assert_eq!(
        output
            .get("report")
            .unwrap()
            .get("files")
            .unwrap()
            .as_arr()
            .unwrap()[0]
            .field_str("path")
            .as_deref(),
        Some("/old-library/0.flac")
    );
}

#[test]
fn export_budget_and_duplicate_files_are_explicit() {
    let mut c = fixture();
    c.releases[0].track_ids = vec![0, 0];
    assert_eq!(
        crate::analysis::parse_report(&report(&c, EntityKind::Release, 0).unwrap())
            .unwrap()
            .files
            .len(),
        1
    );
    c.releases[0].track_ids = vec![0; 2049];
    assert_eq!(
        report(&c, EntityKind::Release, 0),
        Err(ExportError::TooLarge)
    );
    c.analyses[0]
        .source_data
        .as_mut()
        .unwrap()
        .set("oversize", json::Json::Str("x".repeat(16 * 1024 * 1024)));
    assert_eq!(report(&c, EntityKind::Track, 0), Err(ExportError::TooLarge));
}

#[test]
fn scoped_download_keeps_event_coordinates_and_selection_after_reloading() {
    for partial in [false, true] {
        let mut entry = serde_json::json!({
            "path":"/music/album/0.flac", "file_name":"0.flac", "format":"FLAC",
            "size_bytes":10, "modified_unix":2, "integrated_lufs":-21.537266,
            "discontinuities":{
                "clicks":{"count":1,"events":[{"start_secs":3.25,"duration_secs":0.000020833,"channel":1}]},
                "dropouts":{"count":1,"events":[{"start_secs":6.55,"duration_secs":0.03,"channel":2}]}
            }
        });
        if partial {
            entry["analyses_run"] = serde_json::json!(["loudness", "clicks", "dropouts"]);
            entry["clipping"] = serde_json::json!({"clipped":false,"clip_events":0});
        } else {
            entry["clipping"] = serde_json::json!({"clipped":false,"true_peak_dbtp":-3.074442});
            entry["rms_dbfs"] = serde_json::json!(-23.783731);
            entry["crest_factor_db"] = serde_json::json!(20.70929);
        }
        let source = serde_json::json!({"format":"flaccompagnon-report","version":1,"report":{"files":[entry]}});
        let mut catalog = fixture();
        let imported = crate::analysis::parse_report_at(&source.to_string(), 42).unwrap();
        assert_eq!(
            crate::analysis::merge_into(&mut catalog, imported.files, 3).matched,
            1
        );
        let saved = crate::conclusions::Conclusions::from_catalog(&catalog);
        let serialized = crate::conclusions::to_json(&saved).to_string_compact();
        catalog.analyses.clear();
        crate::conclusions::from_json(&json::parse(&serialized).unwrap())
            .unwrap()
            .attach(&mut catalog);
        let exported = report(&catalog, EntityKind::Track, 0).unwrap();
        let output: serde_json::Value = serde_json::from_str(&exported).unwrap();
        entry["aede_result_at_ns"] = "42".into();
        assert_eq!(output["report"]["files"][0], entry);
    }
}
