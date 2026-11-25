use super::*;
#[test]
fn clipping_only_reports_supply_a_peak_but_stale_or_unknown_measurements_do_not() {
    let mut format = crate::json::Json::obj();
    format.set("format", "FLAC".into());
    let file = AudioFile {
        id: 0,
        path: "/music/fixture.flac".into(),
        size: 42,
        mtime: 7,
        ..Default::default()
    };
    let a = FileAnalysis {
        path: file.path.clone(),
        source: "flaccompagnon".into(),
        size_bytes: 42,
        modified_unix: 7,
        source_data: Some(format),
        true_peak_dbtp: Some(-3.),
        peak_dbfs: Some(-2.),
        ..Default::default()
    };
    assert!(a.integrated_lufs.is_none());
    assert!(
        (analysis_peak(std::slice::from_ref(&a), &file).unwrap() - 10_f64.powf(-2. / 20.)).abs()
            < 1e-6
    );
    for changed in [
        FileAnalysis {
            modified_unix: 8,
            ..a.clone()
        },
        FileAnalysis {
            true_peak_dbtp: None,
            ..a.clone()
        },
        FileAnalysis {
            source_data: None,
            ..a.clone()
        },
        FileAnalysis {
            true_peak_dbtp: Some(f64::NAN),
            ..a.clone()
        },
    ] {
        assert!(analysis_peak(&[changed], &file).is_none());
    }
    let mut catalog = Catalog {
        files: vec![
            file.clone(),
            AudioFile {
                id: 1,
                path: "/music/second.flac".into(),
                ..file.clone()
            },
        ],
        tracks: vec![
            crate::model::Track {
                file_id: 0,
                release_id: Some(0),
                ..Default::default()
            },
            crate::model::Track {
                id: 1,
                file_id: 1,
                release_id: Some(0),
                ..Default::default()
            },
        ],
        analyses: vec![a.clone()],
        ..Default::default()
    };
    let cache = Conclusions::default();
    assert!(source_peak(&catalog, &cache, &file, true).is_none());
    catalog.analyses.push(FileAnalysis {
        path: catalog.files[1].path.clone(),
        true_peak_dbtp: Some(0.),
        ..a
    });
    assert_eq!(source_peak(&catalog, &cache, &file, true), Some(1.));
}
