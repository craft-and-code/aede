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
    assert_eq!(
        projection(
            &state,
            catalog,
            &other,
            &[rule],
            Window {
                chosen: Some("calm"),
                offset: 0,
                limit: 50,
                expected: None
            }
        )
        .unwrap()["total"],
        0
    );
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
