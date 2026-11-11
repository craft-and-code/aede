use super::*;
use aede_core::json::{self, Json};

fn wave(path: &Path, amplitude: f64) {
    let frames = 24_000u32;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + frames * 2).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&48_000u32.to_le_bytes());
    bytes.extend_from_slice(&96_000u32.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(frames * 2).to_le_bytes());
    for frame in 0..frames {
        let sample =
            (amplitude * (std::f64::consts::TAU * 1000. * f64::from(frame) / 48_000.).sin()) as i16;
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, bytes).unwrap();
}

fn files(value: &Json) -> &[Json] {
    value
        .get("report")
        .unwrap()
        .get("files")
        .unwrap()
        .as_arr()
        .unwrap()
}
fn files_mut(value: &mut Json) -> &mut Vec<Json> {
    let Json::Obj(root) = value else {
        panic!("report document")
    };
    let Json::Obj(report) = root.get_mut("report").unwrap() else {
        panic!("report")
    };
    let Json::Arr(files) = report.get_mut("files").unwrap() else {
        panic!("report files")
    };
    files
}

#[test]
fn cached_album_analysis_retains_complete_programme_evidence_and_original_track_dates() {
    let sandbox = Sandbox::new("complete_album_loudness");
    let album = sandbox.dir.join("Album");
    std::fs::create_dir_all(&album).unwrap();
    let album = album.canonicalize().unwrap();
    let first = album.join("01.wav");
    let second = album.join("02.wav");
    wave(&first, 2000.);
    wave(&second, 8000.);
    let (_, err, ok) = sandbox.run(&["scan", album.to_str().unwrap()]);
    assert!(ok, "{err}");
    let saved = flaccompagnon_core::FolderReport {
        root: album.to_string_lossy().into_owned(),
        files: vec![flaccompagnon_core::analyze_file(
            &first,
            &Default::default(),
        )],
        has_flac: false,
    };
    assert!(saved.files[0].error.is_none());
    let date = 100_000_000_000u64;
    let text = aede_core::acoustic::report_json_with_dates(
        &saved,
        &std::collections::BTreeMap::from([(saved.files[0].path.clone(), date)]),
        &Default::default(),
    )
    .unwrap();
    let mut value = json::parse(&text).unwrap();
    files_mut(&mut value)[0].set("future_measurement", "retained fixture evidence".into());
    let destination = album.join("Album.json");
    std::fs::write(&destination, value.to_string_pretty()).unwrap();
    let run = || {
        let (out, err, ok) = sandbox.run(&["analyze", album.to_str().unwrap(), "--json"]);
        assert!(ok, "{out}\n{err}");
        err
    };
    let err = run();
    assert!(err.contains("Reusing"), "{err}");
    assert!(
        err.contains("[1/1]"),
        "only the uncached track needs file analysis: {err}"
    );
    let mut value = json::parse(&std::fs::read_to_string(&destination).unwrap()).unwrap();
    let assert_complete = |value: &Json, stored_date| {
        let files = files(value);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].get("path").and_then(Json::as_str), first.to_str());
        assert_eq!(files[1].get("path").and_then(Json::as_str), second.to_str());
        let proof = files[0]
            .get("album_loudness")
            .expect("complete album evidence");
        assert!(
            proof
                .get("measurement")
                .and_then(|m| m.field_f64("integrated_lufs"))
                .is_some(),
            "{proof:?}"
        );
        assert_eq!(
            proof.get("source_paths"),
            Some(&Json::Arr(vec![
                first.to_str().unwrap().into(),
                second.to_str().unwrap().into()
            ]))
        );
        assert!(files[1].get("album_loudness").is_none());
        assert_eq!(
            files[0].field_str("aede_result_at_ns"),
            Some(date.to_string())
        );
        assert_eq!(
            files[0].get("future_measurement").and_then(Json::as_str),
            Some("retained fixture evidence")
        );
        let catalog = aede_core::store::load(&aede_core::store::catalog_path(&sandbox.dir))
            .unwrap()
            .unwrap();
        let stored = catalog
            .analyses
            .iter()
            .find(|file| Path::new(&file.path) == first)
            .unwrap();
        assert_eq!(stored.result_at_ns, stored_date);
        assert_eq!(
            stored.source_data.as_ref().unwrap().get("album_loudness"),
            Some(proof),
            "catalogue retains the same attributed programme evidence"
        );
    };
    assert_complete(&value, date);
    let newer_date = date + 1;
    let catalog_path = aede_core::store::catalog_path(&sandbox.dir);
    let mut catalog = aede_core::store::load(&catalog_path).unwrap().unwrap();
    let stored = catalog
        .analyses
        .iter_mut()
        .find(|file| Path::new(&file.path) == first)
        .unwrap();
    stored.result_at_ns = newer_date;
    stored.dr_db = Some(9.0);
    let source = stored.source_data.as_mut().unwrap();
    source.set("dr_db", Json::Num(9.0));
    source.set("aede_result_at_ns", newer_date.to_string().into());
    source.set("future_measurement", "newer source evidence".into());
    let Json::Obj(fields) = source else {
        panic!("retained source entry")
    };
    fields.remove("album_loudness");
    aede_core::store::save(&catalog, &catalog_path).unwrap();
    let dates: Vec<_> = files(&value)
        .iter()
        .map(|file| file.field_str("aede_result_at_ns"))
        .collect();
    for stale in [false, true] {
        if stale {
            let mut proof = files(&value)[0].get("album_loudness").unwrap().clone();
            proof.set("decoder", "outdated fixture decoder".into());
            files_mut(&mut value)[0].set("album_loudness", proof);
        } else {
            let Json::Obj(first) = &mut files_mut(&mut value)[0] else {
                panic!("first report entry")
            };
            first.remove("album_loudness");
        }
        std::fs::write(&destination, value.to_string_pretty()).unwrap();
        let err = run();
        assert!(
            !err.contains("Starting"),
            "complete track cache is reused: {err}"
        );
        value = json::parse(&std::fs::read_to_string(&destination).unwrap()).unwrap();
        assert_complete(&value, newer_date);
        let catalog = aede_core::store::load(&catalog_path).unwrap().unwrap();
        let stored = catalog
            .analyses
            .iter()
            .find(|file| Path::new(&file.path) == first)
            .unwrap();
        assert_eq!(stored.dr_db, Some(9.0));
        assert_eq!(
            stored.source_data.as_ref().unwrap().field_f64("dr_db"),
            Some(9.0)
        );
        assert_eq!(
            stored
                .source_data
                .as_ref()
                .unwrap()
                .get("future_measurement")
                .and_then(Json::as_str),
            Some("newer source evidence")
        );
        assert_eq!(
            files(&value)
                .iter()
                .map(|file| file.field_str("aede_result_at_ns"))
                .collect::<Vec<_>>(),
            dates
        );
    }
    let complete = std::fs::read(&destination).unwrap();
    let err = run();
    assert!(!err.contains("Starting"), "{err}");
    assert_eq!(
        std::fs::read(&destination).unwrap(),
        complete,
        "current complete evidence is reused unchanged"
    );
}

#[test]
fn generated_album_proof_follows_catalogue_order_instead_of_filename_order() {
    let sandbox = Sandbox::new("ordered_album_loudness");
    let album = sandbox.dir.join("Album");
    std::fs::create_dir_all(&album).unwrap();
    let album = album.canonicalize().unwrap();
    let first = album.join("01.wav");
    let second = album.join("02.wav");
    wave(&first, 2000.);
    wave(&second, 8000.);
    let (_, err, ok) = sandbox.run(&["scan", album.to_str().unwrap()]);
    assert!(ok, "{err}");
    let catalog_path = aede_core::store::catalog_path(&sandbox.dir);
    let mut catalog = aede_core::store::load(&catalog_path).unwrap().unwrap();
    let track_ids = catalog
        .tracks
        .iter_mut()
        .rev()
        .map(|track| {
            track.release_id = Some(0);
            track.id
        })
        .collect::<Vec<_>>();
    assert_eq!(track_ids.len(), 2);
    catalog.releases.push(aede_core::model::Release {
        id: 0,
        title: "Album".into(),
        folder: album.to_str().unwrap().into(),
        track_ids,
        ..Default::default()
    });
    aede_core::store::save(&catalog, &catalog_path).unwrap();
    let (_, err, ok) = sandbox.run(&["analyze", album.to_str().unwrap(), "--json"]);
    assert!(ok, "{err}");
    let value = json::parse(&std::fs::read_to_string(album.join("Album.json")).unwrap()).unwrap();
    let proof = files(&value)
        .iter()
        .find_map(|entry| entry.get("album_loudness"))
        .unwrap();
    assert_eq!(
        proof.get("source_paths"),
        Some(&Json::Arr(vec![
            second.to_str().unwrap().into(),
            first.to_str().unwrap().into(),
        ]))
    );
}
