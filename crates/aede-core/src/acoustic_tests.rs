use super::*;

#[test]
fn dated_reports_remain_readable_upstream_without_losing_integer_precision() {
    let folder = std::env::temp_dir().join(format!("aede_dated_report_{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("track.flac");
    std::fs::write(&path, include_bytes!("../tests/fixtures/track.flac")).unwrap();
    let mut report = analyze_album(
        &folder,
        std::slice::from_ref(&path),
        &ScanOptions::default(),
        1,
    );
    assert!(report.files[0].error.is_none());
    report.files[0].size_bytes = u64::MAX;
    let date = 1_750_000_000_000_000_100;
    let dates = BTreeMap::from([(report.files[0].path.clone(), date)]);
    let output = report_json_with_dates(&report, &dates, &BTreeMap::new()).unwrap();
    let upstream = fc::report::parse_json(&output).unwrap();
    assert_eq!(upstream.files[0].size_bytes, u64::MAX);
    assert_eq!(
        upstream.files[0].dr_db,
        report.files[0]
            .dr_db
            .map(|value| (value * 1e9).round() / 1e9)
    );
    let value: serde_json::Value = serde_json::from_str(&output).unwrap();
    let exact_date = date.to_string();
    assert_eq!(
        value["report"]["files"][0]["aede_result_at_ns"].as_str(),
        Some(exact_date.as_str())
    );
    let mut extended = value;
    extended["report"]["files"][0]["future_integer"] = serde_json::json!(u64::MAX);
    extended["report"]["files"][0]["clipping"]["future_peak"] = serde_json::json!(0.125);
    let text = serde_json::to_string(&extended).unwrap();
    let saved = saved_report(&text, date + 100).unwrap();
    assert_eq!(saved[0].result_at_ns, date);
    let reused = BTreeMap::from([(saved[0].analysis.path.clone(), &saved[0])]);
    let output = report_json_with_dates(&report, &dates, &reused).unwrap();
    let reused_value: serde_json::Value = serde_json::from_str(&output).unwrap();
    assert_eq!(reused_value, extended);
    let proof =
        serde_json::json!({"version":1,"complete":false,"error":"new programme observation"});
    report.files[0].album_loudness = Some(proof.clone());
    let output = report_json_with_dates(&report, &dates, &reused).unwrap();
    let enriched: serde_json::Value = serde_json::from_str(&output).unwrap();
    assert_eq!(enriched["report"]["files"][0]["album_loudness"], proof);
    assert_eq!(
        enriched["report"]["files"][0]["future_integer"],
        serde_json::json!(u64::MAX)
    );
    assert_eq!(
        enriched["report"]["files"][0]["aede_result_at_ns"],
        exact_date
    );
    let saved = saved_report(&format!("\u{feff}{output}"), date + 200).unwrap();
    let reused = BTreeMap::from([(saved[0].analysis.path.clone(), &saved[0])]);
    report.files[0].album_loudness = None;
    let output = report_json_with_dates(&report, &dates, &reused).unwrap();
    let cleared: serde_json::Value = serde_json::from_str(&output).unwrap();
    assert!(
        cleared["report"]["files"][0]
            .get("album_loudness")
            .is_none()
    );
    assert_eq!(
        cleared["report"]["files"][0]["clipping"]["future_peak"],
        serde_json::json!(0.125)
    );
    assert!(report_json_with_dates(&report, &BTreeMap::new(), &BTreeMap::new()).is_err());
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_multi_disc_release_writes_one_report_in_its_album_folder() {
    use crate::model::{AudioFile, Release, Track};

    let catalog = Catalog {
        files: vec![
            AudioFile {
                id: 0,
                path: "/music/album/Disc 1/01.flac".into(),
                ..Default::default()
            },
            AudioFile {
                id: 1,
                path: "/music/album/Disc 2/01.flac".into(),
                ..Default::default()
            },
        ],
        tracks: vec![
            Track {
                id: 0,
                file_id: 0,
                release_id: Some(0),
                ..Default::default()
            },
            Track {
                id: 1,
                file_id: 1,
                release_id: Some(0),
                ..Default::default()
            },
        ],
        releases: vec![Release {
            id: 0,
            folder: "/music/album".into(),
            track_ids: vec![0, 1],
            ..Default::default()
        }],
        ..Default::default()
    };

    let grouped = album_files(&catalog, &[]);
    assert_eq!(grouped.len(), 1);
    assert_eq!(grouped[Path::new("/music/album")].files.len(), 2);
}

#[test]
fn albums_with_same_track_name_remain_in_separate_reports() {
    use crate::model::AudioFile;
    let catalog = Catalog {
        files: vec![
            AudioFile {
                id: 0,
                path: "/music/first/01.flac".into(),
                ..Default::default()
            },
            AudioFile {
                id: 1,
                path: "/music/second/01.flac".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    assert_eq!(album_files(&catalog, &[]).len(), 2);
}

#[test]
fn progress_is_reported_before_decoding_the_file() {
    let folder = std::env::temp_dir().join(format!("aede_start_progress_{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("track.wav");
    std::fs::write(&path, b"not audio").unwrap();
    let report = analyze_album_with_progress(
        &folder,
        std::slice::from_ref(&path),
        &ScanOptions::default(),
        1,
        |index, total, file| {
            assert_eq!((index, total), (1, 1));
            // Removal in the callback proves it runs before the decoder opens the file.
            std::fs::remove_file(file).unwrap();
        },
    );
    assert_eq!(report.files.len(), 1);
    assert_eq!(report.files[0].size_bytes, 0);
    assert!(report.files[0].error.is_some());
    std::fs::remove_dir(&folder).unwrap();
}

#[test]
fn current_album_evidence_enriches_newer_track_rows_without_replacing_their_fields() {
    let folder = std::env::temp_dir().join(format!("aede_album_overlay_{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let first = folder.join("01.flac");
    let second = folder.join("02.flac");
    for path in [&first, &second] {
        std::fs::write(path, include_bytes!("../tests/fixtures/track.flac")).unwrap();
    }
    let programmes = [vec![first.clone(), second]];
    let mut report = analyze_album(&folder, &programmes[0], &ScanOptions::default(), 1);
    assert!(complete_album_loudness(&mut report, &programmes).unwrap());
    let dates = report
        .files
        .iter()
        .map(|file| (file.path.clone(), 100))
        .collect();
    let text = report_json_with_dates(&report, &dates, &BTreeMap::new()).unwrap();
    let mut catalog = Catalog {
        analyses: crate::analysis::parse_report(&text).unwrap().files,
        ..Catalog::default()
    };
    let held = &mut catalog.analyses[0];
    held.result_at_ns = 200;
    held.dr_db = Some(9.0);
    let source = held.source_data.as_mut().unwrap();
    source.set("future_measurement", "newer attributed field".into());
    source.set("dr_db", crate::json::Json::Num(9.0));
    source.set(crate::analysis::RESULT_DATE_FIELD, "200".into());
    let crate::json::Json::Obj(fields) = source else {
        panic!("source report entry")
    };
    fields.remove("album_loudness");
    let mut expected = catalog.analyses.clone();
    let proof =
        crate::json::parse(&report.files[0].album_loudness.as_ref().unwrap().to_string()).unwrap();
    expected[0]
        .source_data
        .as_mut()
        .unwrap()
        .set("album_loudness", proof);
    let prepared = prepare_album_loudness(&report, &programmes).unwrap();
    assert_eq!(prepared.attach(&mut catalog), 1);
    assert_eq!(catalog.analyses, expected);
    assert_eq!(prepared.attach(&mut catalog), 0);
    assert!(
        !complete_album_loudness(&mut report, &programmes).unwrap(),
        "current ordered proof is reused"
    );
    let mut partial = report.clone();
    partial.files.pop();
    assert_eq!(
        prepare_album_loudness(&partial, &programmes)
            .unwrap()
            .attach(&mut catalog),
        0
    );
    let mut foreign = report.clone();
    foreign.files[0].album_loudness.as_mut().unwrap()["decoder"] = "different decoder".into();
    assert_eq!(
        prepare_album_loudness(&foreign, &programmes)
            .unwrap()
            .attach(&mut catalog),
        0
    );
    let mut wrong_source = catalog.clone();
    wrong_source.analyses[0].source = "different producer".into();
    assert_eq!(prepared.attach(&mut wrong_source), 0);
    let mut stale_row = catalog.clone();
    stale_row.analyses[0].size_bytes += 1;
    assert_eq!(prepared.attach(&mut stale_row), 0);
    std::fs::write(first, b"changed source").unwrap();
    assert_eq!(
        prepare_album_loudness(&report, &programmes)
            .unwrap()
            .attach(&mut catalog),
        0
    );
    assert_eq!(catalog.analyses, expected);
    let mut detached = catalog.clone();
    let crate::json::Json::Obj(fields) = detached.analyses[0].source_data.as_mut().unwrap() else {
        panic!("source entry")
    };
    fields.remove("album_loudness");
    std::fs::remove_dir_all(folder).unwrap();
    assert_eq!(
        prepared.attach(&mut detached),
        1,
        "publication uses the prepared snapshot without source filesystem access"
    );
    assert_eq!(detached.analyses, expected);
}
