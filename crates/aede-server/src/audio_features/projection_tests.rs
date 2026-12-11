use super::*;
use aede_core::user::EntityRef;
use aede_moods::{Features, Statistics};

struct SourceFiles(PathBuf);

impl SourceFiles {
    fn new(state: &ApiState) -> Self {
        std::fs::create_dir_all(&state.data_dir).unwrap();
        Self(state.data_dir.clone())
    }

    fn retain_sources(&self, catalog: &mut Catalog) {
        for file in &mut catalog.files {
            let path = self.0.join(format!("{}.flac", file.id));
            std::fs::write(&path, [0_u8; 42]).unwrap();
            let metadata = std::fs::metadata(&path).unwrap();
            let modified = metadata
                .modified()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap();
            file.path = path.to_str().unwrap().into();
            file.size = metadata.len();
            file.mtime = modified.as_secs();
            catalog
                .file_mtime_subseconds
                .insert(file.path.clone(), modified.subsec_nanos());
        }
    }
}

impl Drop for SourceFiles {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn feature() -> Features {
    Features {
        profile: aede_moods::PROFILE,
        frames: 44100,
        windows: 64,
        centroid_hz: Statistics {
            mean: 440.,
            deviation: 0.,
        },
        rolloff_hz: Statistics {
            mean: 500.,
            deviation: 0.,
        },
        flatness: Statistics {
            mean: 0.01,
            deviation: 0.,
        },
        zero_crossing: 0.04,
        chroma: [0.; 12],
        tempo_bpm: None,
        periodicity: None,
        rms_dbfs: Some(-20.),
    }
}
#[test]
fn acoustic_paging_rejects_an_old_revision_after_engine_restart() {
    let state = crate::test_support::sample_state();
    let sources = SourceFiles::new(&state);
    let mut guard = state.catalog.try_write().unwrap();
    let catalog = guard.as_mut().unwrap();
    sources.retain_sources(catalog);
    let file = &catalog.files[0];
    let row = Evidence {
        file_id: file.id,
        track_id: 0,
        reference: EntityRef::of(catalog, EntityKind::Track, 0).unwrap(),
        tags: vec![],
        genres: vec![],
        scope: TagScope::Genre,
    };
    let mut restarted = state.clone();
    restarted.audio_features = Default::default();
    for (instance, centre) in [(&state, 440.), (&restarted, 910.)] {
        let mut features = feature();
        features.centroid_hz.mean = centre;
        let mut facts = instance.audio_features.facts.lock().unwrap();
        facts.revision = 1;
        facts.rows.insert(
            file.path.clone(),
            Record {
                input: InputIdentity {
                    path: file.path.clone(),
                    size: file.size,
                    modified: file.mtime,
                    nanos: catalog.file_mtime_subseconds[&file.path],
                },
                features,
            },
        );
    }
    let read = |state: &ApiState, expected| {
        projection(
            state,
            catalog,
            std::slice::from_ref(&row),
            &[],
            Window {
                chosen: Some("@aede/audio/dark"),
                offset: 0,
                limit: 1,
                expected,
            },
        )
    };
    let original = read(&state, None).unwrap();
    let revision = original["selection_revision"].as_str().unwrap();
    let same = read(&state, Some(revision)).unwrap();
    assert_eq!(same, original);
    let changed = read(&restarted, None).unwrap();
    assert_eq!(changed["total"], original["total"]);
    assert_ne!(changed["items"], original["items"]);
    let error = read(&restarted, Some(revision)).unwrap_err();
    assert_eq!(error.status, StatusCode::CONFLICT);
    assert_eq!(error.code, "selection_changed");
}

#[test]
fn starter_atmospheres_can_use_audio_with_no_genre_or_owner_examples() {
    let state = crate::test_support::sample_state();
    let sources = SourceFiles::new(&state);
    let mut guard = state.catalog.try_write().unwrap();
    let catalog = guard.as_mut().unwrap();
    sources.retain_sources(catalog);
    let file = &catalog.files[0];
    let mut row = Evidence {
        file_id: file.id,
        track_id: 0,
        reference: EntityRef::of(catalog, EntityKind::Track, 0).unwrap(),
        tags: vec![],
        genres: vec![],
        scope: TagScope::Genre,
    };
    let rules: Vec<_> = aede_moods::presets()
        .into_iter()
        .map(RuleView::from)
        .collect();
    let read = |rows: &[Evidence], rules: &[RuleView], chosen| {
        projection(
            &state,
            catalog,
            rows,
            rules,
            Window {
                chosen: Some(chosen),
                offset: 0,
                limit: 50,
                expected: None,
            },
        )
        .unwrap()
    };
    for (mood, bpm, pulse, centroid, matches) in [
        ("calm", 78., 0.8, 900., true),
        ("calm", 78., 0.8, 2500., false),
        ("party", 119., 0.86, 900., true),
        ("party", 119., 0.55, 900., false),
        ("energy", 147., 0.8, 900., true),
        ("melancholy", 78., 0.8, 900., false),
    ] {
        let mut features = feature();
        features.tempo_bpm = Some(bpm);
        features.periodicity = Some(pulse);
        features.centroid_hz.mean = centroid;
        state.audio_features.facts.lock().unwrap().rows.insert(
            file.path.clone(),
            Record {
                input: InputIdentity {
                    path: file.path.clone(),
                    size: file.size,
                    modified: file.mtime,
                    nanos: catalog.file_mtime_subseconds[&file.path],
                },
                features,
            },
        );
        let result = read(std::slice::from_ref(&row), &rules, mood);
        assert_eq!(result["total"], usize::from(matches), "{mood} at {bpm} BPM");
        if matches {
            let reason = &result["items"][0]["reason"];
            assert_eq!(reason["scope"], "acoustic");
            assert_eq!(reason["audio"]["value"].as_f64(), Some(f64::from(bpm)));
            assert_eq!(reason["audio"]["unit"], "bpm");
        }
    }
    let custom_calm = serde_json::from_value(serde_json::to_value(&rules[0]).unwrap()).unwrap();
    let overridden = read(std::slice::from_ref(&row), &[custom_calm], "calm");
    assert_eq!(overridden["total"], 0);
    let starter = read(std::slice::from_ref(&row), &rules[..1], "calm");
    assert_eq!(starter["total"], 1);
    assert_ne!(
        overridden["selection_revision"],
        starter["selection_revision"]
    );

    for (spread, count) in [(400., 0), (76., 1)] {
        let mut features = feature();
        features.centroid_hz = Statistics {
            mean: 410.,
            deviation: spread,
        };
        state
            .audio_features
            .facts
            .lock()
            .unwrap()
            .rows
            .get_mut(&file.path)
            .unwrap()
            .features = features;
        let calm = read(std::slice::from_ref(&row), &rules, "calm");
        assert_eq!(calm["total"], count, "spectral spread {spread}");
        if count == 1 {
            let reason = &calm["items"][0]["reason"]["audio"];
            assert_eq!(reason["unit"], "hz");
            assert_eq!(reason["value"].as_f64(), Some(410.));
        }
    }

    row.tags = vec!["sad".into()];
    row.scope = TagScope::Track;
    assert_eq!(read(&[row], &rules, "calm")["total"], 0);
}

#[test]
fn acoustic_examples_are_owner_private_and_changed_evidence_invalidates_paging() {
    let state = crate::test_support::sample_state();
    let sources = SourceFiles::new(&state);
    let mut guard = state.catalog.try_write().unwrap();
    let catalog = guard.as_mut().unwrap();
    for n in 1..=2 {
        let mut file = catalog.files[0].clone();
        file.id = n;
        file.path = format!("/music/album/{n}.flac");
        catalog.files.push(file);
        let mut track = catalog.tracks[0].clone();
        track.id = n;
        track.file_id = n;
        catalog.tracks.push(track);
        catalog.releases[0].track_ids.push(n);
    }
    sources.retain_sources(catalog);
    let refs = catalog
        .files
        .iter()
        .map(|f| EntityRef::new(EntityKind::Track, f.path.clone()))
        .collect::<Vec<_>>();
    let rows = refs
        .iter()
        .enumerate()
        .map(|(index, reference)| Evidence {
            file_id: index as Id,
            track_id: index as Id,
            reference: reference.clone(),
            tags: if index < 2 {
                vec!["calm".into()]
            } else {
                vec![]
            },
            genres: vec![],
            scope: if index < 2 {
                TagScope::Track
            } else {
                TagScope::Genre
            },
        })
        .collect::<Vec<_>>();
    {
        let mut facts = state.audio_features.facts.lock().unwrap();
        for file in &catalog.files {
            facts.rows.insert(
                file.path.clone(),
                Record {
                    input: InputIdentity {
                        path: file.path.clone(),
                        size: file.size,
                        modified: file.mtime,
                        nanos: catalog.file_mtime_subseconds[&file.path],
                    },
                    features: feature(),
                },
            );
        }
    }
    let rule = RuleView::from(aede_moods::presets().remove(0));
    let one = projection(
        &state,
        catalog,
        &rows,
        std::slice::from_ref(&rule),
        Window {
            chosen: Some("calm"),
            offset: 0,
            limit: 50,
            expected: None,
        },
    )
    .unwrap();
    assert_eq!(one["total"], 3);
    assert_eq!(one["items"][2]["reason"]["scope"], "acoustic");
    assert_eq!(one["items"][2]["reason"]["audio"]["kind"], "neighbor");
    let token = one["selection_revision"].as_str().unwrap();
    let other = rows
        .iter()
        .map(|row| Evidence {
            file_id: row.file_id,
            track_id: row.track_id,
            reference: row.reference.clone(),
            tags: vec![],
            genres: vec![],
            scope: TagScope::Genre,
        })
        .collect::<Vec<_>>();
    assert!(
        projection(
            &state,
            catalog,
            &other,
            std::slice::from_ref(&rule),
            Window {
                chosen: Some("calm"),
                offset: 0,
                limit: 50,
                expected: Some(token)
            }
        )
        .is_err()
    );
    let other_reply = projection(
        &state,
        catalog,
        &other,
        &[rule],
        Window {
            chosen: Some("calm"),
            offset: 0,
            limit: 50,
            expected: None,
        },
    )
    .unwrap();
    assert!(other_reply["moods"][0]["model"].is_null());
    assert_eq!(other_reply["total"], 3);
    for item in other_reply["items"].as_array().unwrap() {
        assert_eq!(item["reason"]["audio"]["kind"], "descriptor");
        assert_eq!(item["reason"]["audio"]["unit"], "hz");
    }
    state.audio_features.facts.lock().unwrap().revision += 1;
    assert!(
        projection(
            &state,
            catalog,
            &rows,
            &[RuleView::from(aede_moods::presets().remove(0))],
            Window {
                chosen: Some("calm"),
                offset: 0,
                limit: 50,
                expected: Some(token)
            }
        )
        .is_err()
    );
}

#[test]
fn large_acoustic_projection_preserves_counts_and_requires_distinct_source_examples() {
    let state = crate::test_support::sample_state();
    let sources = SourceFiles::new(&state);
    let mut guard = state.catalog.try_write().unwrap();
    let catalog = guard.as_mut().unwrap();
    for n in 1..2048 {
        let mut file = catalog.files[0].clone();
        file.id = n;
        file.path = format!("/music/large/{n}.flac");
        catalog.files.push(file);
        let mut track = catalog.tracks[0].clone();
        track.id = n;
        track.file_id = n;
        catalog.tracks.push(track);
        catalog.releases[0].track_ids.push(n);
    }
    sources.retain_sources(catalog);
    let rows = catalog
        .files
        .iter()
        .enumerate()
        .map(|(index, file)| Evidence {
            file_id: file.id,
            track_id: index as Id,
            reference: EntityRef::new(EntityKind::Track, file.path.clone()),
            tags: if index < 2 {
                vec!["calm".into()]
            } else {
                vec![]
            },
            genres: vec![],
            scope: if index < 2 {
                TagScope::Track
            } else {
                TagScope::Genre
            },
        })
        .collect::<Vec<_>>();
    let rule = RuleView::from(aede_moods::presets().remove(0));
    {
        let mut facts = state.audio_features.facts.lock().unwrap();
        for file in &catalog.files {
            facts.rows.insert(
                file.path.clone(),
                Record {
                    input: InputIdentity {
                        path: file.path.clone(),
                        size: file.size,
                        modified: file.mtime,
                        nanos: catalog.file_mtime_subseconds[&file.path],
                    },
                    features: feature(),
                },
            );
        }
        let duplicated = (0..2)
            .map(|_| Evidence {
                file_id: rows[0].file_id,
                track_id: rows[0].track_id,
                reference: rows[0].reference.clone(),
                tags: rows[0].tags.clone(),
                genres: vec![],
                scope: TagScope::Track,
            })
            .collect::<Vec<_>>();
        assert!(
            personal(&facts, catalog, &duplicated, &rule, false)
                .2
                .is_none()
        );
    }
    let start = Instant::now();
    let page = projection(
        &state,
        catalog,
        &rows,
        std::slice::from_ref(&rule),
        Window {
            chosen: None,
            offset: 0,
            limit: 50,
            expected: None,
        },
    )
    .unwrap();
    eprintln!("acoustic projection: 2048 sources in {:?}", start.elapsed());
    assert_eq!(page["moods"][0]["count"], 2048);
    assert_eq!(page["moods"][0]["model"]["examples"], 2);
    assert_eq!(page["moods"][3]["count"], 2048);
}
