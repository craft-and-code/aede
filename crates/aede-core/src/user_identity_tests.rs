use super::*;

#[test]
fn m1_audit_artist_alias_reconciliation_matches_direct_uuid_identity_resolution() {
    let lower = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let upper = lower.to_ascii_uppercase();
    let other = "12345678-1234-4234-8234-123456789abc";
    let exact_lower = format!("mbid:{lower}");
    let exact_upper = format!("mbid:{upper}");
    for (artists, selected, expected) in [
        (vec![("first", lower)], upper.as_str(), Some(0)),
        (vec![("first", upper.as_str())], lower, Some(0)),
        (
            vec![("first", lower), ("second", upper.as_str())],
            lower,
            None,
        ),
        (
            vec![("first", lower), ("second", upper.as_str())],
            upper.as_str(),
            None,
        ),
        (vec![("first", lower), ("second", lower)], lower, None),
        (vec![("first", "legacy-id")], "LEGACY-ID", None),
        (vec![("first", "legacy-id")], "legacy-id", Some(0)),
        (
            vec![("first", "legacy-id"), ("second", "LEGACY-ID")],
            "LEGACY-ID",
            Some(1),
        ),
        (
            vec![("first", lower), (exact_upper.as_str(), other)],
            upper.as_str(),
            Some(1),
        ),
        (
            vec![("first", lower), (exact_lower.as_str(), other)],
            upper.as_str(),
            Some(0),
        ),
    ] {
        let catalog = Catalog {
            artists: artists
                .into_iter()
                .enumerate()
                .map(|(id, (key, mbid))| crate::model::Artist {
                    id: id as crate::model::Id,
                    name: key.into(),
                    key: key.into(),
                    mbid: Some(mbid.into()),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let alias = EntityRef::new(EntityKind::Artist, format!("mbid:{selected}"));
        assert_eq!(alias.resolve(&catalog), expected);
        let first = EntityRef::of(&catalog, EntityKind::Artist, 0).unwrap();
        let mut data = UserData::default();
        data.entry("first", &alias, 1).note = Some("Retained artist note".into());
        data.entry("second", &first, 2).rating = Some(5);
        let report = reconcile(&mut data, &catalog);
        assert_eq!(data.find("second", &first).unwrap().rating, Some(5));
        if let Some(id) = expected {
            let canonical = EntityRef::of(&catalog, EntityKind::Artist, id).unwrap();
            assert_eq!(
                (report.moved, report.waiting),
                (usize::from(canonical != alias), 0),
                "the indexed pass must agree with direct resolution of {selected}"
            );
            assert_eq!(
                data.find("first", &canonical).unwrap().note.as_deref(),
                Some("Retained artist note")
            );
        } else {
            assert_eq!(
                (report.moved, report.waiting),
                (0, 1),
                "an ambiguous UUID cannot choose a local homonym: {selected}"
            );
            assert_eq!(
                data.find("first", &alias).unwrap().note.as_deref(),
                Some("Retained artist note")
            );
        }
    }
}

#[test]
fn clearing_a_canonical_annotation_does_not_expose_a_retained_alias() {
    let mut catalog = super::super::test_support::library(&["/m/Legion/01.flac"]);
    let mbid = "47cf972a-9e90-4e27-836c-df4187e0303f";
    catalog.artists[0].mbid = Some(mbid.into());
    let alias = EntityRef::new(EntityKind::Artist, format!("mbid:{mbid}"));
    let canonical = EntityRef::of(&catalog, EntityKind::Artist, 0).unwrap();
    let mut data = UserData::default();
    data.entry("first", &canonical, 1).loved = true;
    data.entry("first", &alias, 2).rating = Some(3);
    data.entry("second", &alias, 3).rating = Some(2);
    reconcile(&mut data, &catalog);
    assert_eq!(data.find("first", &alias).unwrap().rating, Some(3));
    assert_eq!(data.find("second", &canonical).unwrap().rating, Some(2));

    data.entry("first", &canonical, 4).loved = false;
    let before = data.annotations.clone();
    assert!(data.forget_empty_for_catalog(&catalog).is_err());
    assert_eq!(data.annotations, before);

    data.entry("first", &alias, 5).rating = None;
    data.forget_empty_for_catalog(&catalog).unwrap();
    assert!(data.find("first", &canonical).is_none());
    assert!(data.find("first", &alias).is_none());
    assert_eq!(data.find("second", &canonical).unwrap().rating, Some(2));
}

#[test]
fn artist_mbid_aliases_reconcile_without_crossing_owners_or_ambiguous_identities() {
    let mut catalog = super::super::test_support::library(&["/m/Legion/01.flac"]);
    catalog.artists[0].mbid = Some("artist-id".into());
    let alias = EntityRef::new(EntityKind::Artist, "mbid:artist-id");
    let canonical = EntityRef::of(&catalog, EntityKind::Artist, 0).unwrap();
    let mut data = UserData::default();
    data.entry("first", &alias, 1).note = Some("old reference".into());
    data.entry("second", &canonical, 2).rating = Some(5);
    let report = reconcile(&mut data, &catalog);
    assert_eq!((report.moved, report.waiting), (1, 0));
    assert_eq!(
        data.find("first", &canonical).unwrap().note.as_deref(),
        Some("old reference")
    );
    assert_eq!(data.find("second", &canonical).unwrap().rating, Some(5));
    assert!(data.find("first", &alias).is_none());

    data.entry("first", &alias, 3).rating = Some(3);
    assert_eq!(
        reconcile(&mut data, &catalog).moved,
        0,
        "conflicting records remain intact"
    );
    assert_eq!(data.find("first", &alias).unwrap().rating, Some(3));

    let mut other = catalog.artists[0].clone();
    other.id = catalog.artists.len() as u32;
    other.key = "different-artist".into();
    catalog.artists.push(other);
    let mut waiting = UserData::default();
    waiting.entry("first", &alias, 1).rating = Some(4);
    assert!(alias.resolve(&catalog).is_none());
    let report = reconcile(&mut waiting, &catalog);
    assert_eq!((report.moved, report.waiting), (0, 1));
    assert_eq!(waiting.find("first", &alias).unwrap().rating, Some(4));

    catalog.artists[1].key = alias.key.clone();
    assert_eq!(alias.resolve(&catalog), Some(1));
    let index = ReferenceIndex::new(&catalog, [EntityKind::Artist].into_iter().collect());
    assert_eq!(
        index.resolve(&alias),
        Some(1),
        "an exact key takes precedence over MBID fallback"
    );
}

#[test]
fn recording_reconciliation_preserves_annotations_after_a_uuid_case_change() {
    let mut catalog = super::super::test_support::library(&["/m/Legion/01.flac"]);
    let uuid = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    catalog.recordings[0].mbid = Some(uuid.into());
    let previous = EntityRef::new(EntityKind::Recording, uuid.to_ascii_uppercase());
    let current = EntityRef::of(&catalog, EntityKind::Recording, 0).unwrap();
    let mut data = UserData::default();
    data.entry("first", &previous, 1).rating = Some(5);
    let report = reconcile(&mut data, &catalog);
    assert_eq!(report.moved, 1);
    assert_eq!(report.waiting, 0);
    assert_eq!(data.find("first", &current).unwrap().rating, Some(5));
}

#[test]
fn a_local_recording_key_shared_by_an_opaque_identifier_stays_ambiguous() {
    let shared = "local:/music/first.flac";
    let catalog = Catalog {
        files: ["first", "reissue", "other"]
            .into_iter()
            .enumerate()
            .map(|(id, name)| crate::model::AudioFile {
                id: id as Id,
                path: format!("/music/{name}.flac"),
                ..Default::default()
            })
            .collect(),
        tracks: (0..3)
            .map(|id| crate::model::Track {
                id,
                file_id: id,
                recording_id: u32::from(id == 2),
                ..Default::default()
            })
            .collect(),
        recordings: vec![
            crate::model::Recording {
                id: 0,
                track_ids: vec![0, 1],
                ..Default::default()
            },
            crate::model::Recording {
                id: 1,
                mbid: Some(shared.into()),
                track_ids: vec![2],
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let alias = EntityRef::new(EntityKind::Recording, shared);
    let index = ReferenceIndex::new(&catalog, [EntityKind::Recording].into_iter().collect());
    assert_eq!(alias.resolve(&catalog), None);
    assert_eq!(index.resolve(&alias), None);
    assert_eq!(
        catalog
            .find_recordings(shared)
            .iter()
            .map(|recording| recording.id)
            .collect::<Vec<_>>(),
        [0, 1]
    );
    for (id, key) in ["local:/music/reissue.flac", "local:/music/other.flac"]
        .into_iter()
        .enumerate()
    {
        let current = EntityRef::of(&catalog, EntityKind::Recording, id as Id).unwrap();
        assert_eq!(current.key, key);
        assert_eq!(current.resolve(&catalog), Some(id as Id));
        assert_eq!(index.resolve(&current), Some(id as Id));
    }
}

#[test]
fn blank_recording_ids_fall_back_to_the_local_placement() {
    let path = "/m/Legion/Disc 2/02.flac";
    let mut catalog = super::super::test_support::library(&[path]);
    for blank in ["", " \t"] {
        catalog.recordings[0].mbid = Some(blank.into());
        let index = ReferenceIndex::new(&catalog, [EntityKind::Recording].into_iter().collect());
        let empty = EntityRef::new(EntityKind::Recording, blank);
        assert_eq!(empty.resolve(&catalog), None);
        assert_eq!(index.resolve(&empty), None);
        assert!(catalog.find_recordings(blank).is_empty());

        let reference = EntityRef::of(&catalog, EntityKind::Recording, 0).unwrap();
        assert_eq!(reference.key, format!("local:{path}"));
        assert_eq!(reference.resolve(&catalog), Some(0));
        assert_eq!(index.resolve(&reference), Some(0));
        assert_eq!(catalog.find_recordings(&reference.key)[0].id, 0);
    }
}

#[test]
fn indexed_resolution_keeps_canonical_and_legacy_reference_behaviour() {
    let mut catalog = super::super::test_support::library(&["/m/Legion/Disc 2/02.flac"]);
    catalog.recordings[0].mbid = Some("recording-id".into());
    let kinds = [
        EntityKind::Track,
        EntityKind::Release,
        EntityKind::Artist,
        EntityKind::Recording,
        EntityKind::Work,
        EntityKind::ReleaseGroup,
        EntityKind::Label,
        EntityKind::Genre,
    ]
    .into_iter()
    .collect();
    let index = ReferenceIndex::new(&catalog, kinds);
    for reference in [
        EntityRef::of(&catalog, EntityKind::Track, 0).unwrap(),
        EntityRef::of(&catalog, EntityKind::Release, 0).unwrap(),
        EntityRef::of(&catalog, EntityKind::Artist, 0).unwrap(),
        EntityRef::of(&catalog, EntityKind::Recording, 0).unwrap(),
        EntityRef::new(EntityKind::Release, "deicide|legion|/m/Legion/Disc 1"),
        EntityRef::new(EntityKind::Recording, "local:/m/Legion/Disc 2/02.flac"),
        EntityRef::new(EntityKind::Release, "deicide|legion|/another/Disc 1"),
        EntityRef::new(EntityKind::Artist, "missing"),
    ] {
        assert_eq!(
            index.resolve(&reference),
            reference.resolve(&catalog),
            "{}",
            reference.to_token()
        );
    }
}

#[test]
fn identity_with_a_fingerprint_requires_the_same_known_fingerprint() {
    let mut file = AudioFile {
        path: "/old/a.flac".into(),
        size: 100,
        ..Default::default()
    };
    file.fingerprint = Some(crate::fingerprint::Fingerprint {
        data: "first".into(),
        seconds: 1,
    });
    let identity = TrackIdentity::of(&file);
    file.path = "/new/a.flac".into();
    assert!(identity.matches(&file));
    file.fingerprint = None;
    assert!(!identity.matches(&file));
    file.fingerprint = Some(crate::fingerprint::Fingerprint {
        data: "other".into(),
        seconds: 1,
    });
    assert!(!identity.matches(&file));
    assert_eq!(
        TrackIdentity::from_json(&identity.to_json()).unwrap(),
        identity
    );
}

#[test]
fn reconciling_the_original_path_keeps_known_fingerprints_for_future_moves() {
    let old = "/m/Old/song.flac";
    let new = "/m/New/song.flac";
    let original = super::super::test_support::library(&[old]);
    let from = EntityRef::of(&original, EntityKind::Track, 0).unwrap();
    let to = EntityRef::new(EntityKind::Track, new);
    let mut personal = UserData::default();
    personal.entry(LOCAL_USER, &from, 1).note = Some("Keep with the song".into());
    personal.remember_played_source(&original.files[0], Some("observed"));

    reconcile(&mut personal, &original);
    let mut personal = crate::user::from_json(&crate::user::to_json(&personal)).unwrap();
    assert_eq!(
        personal.track_identities[0].fingerprint.as_deref(),
        Some("observed")
    );

    let mut moved = super::super::test_support::library(&[new]);
    assert_eq!(reconcile(&mut personal, &moved).moved, 0);
    assert_eq!(personal.annotations[0].target, from);
    moved.files[0].fingerprint = Some(crate::fingerprint::Fingerprint {
        data: "observed".into(),
        seconds: 1,
    });
    assert_eq!(reconcile(&mut personal, &moved).moved, 1);
    assert_eq!(personal.annotations[0].target, to);
    assert_eq!(
        personal.annotations[0].note.as_deref(),
        Some("Keep with the song")
    );

    let mut changed = moved;
    changed.files[0].size += 1;
    changed.files[0].fingerprint = None;
    reconcile(&mut personal, &changed);
    assert_eq!(personal.track_identities[0].fingerprint, None);
}

#[test]
fn personal_reads_refuse_damaged_relocation_evidence_before_a_move_can_use_it() {
    let fixture = super::super::test_support::TemporaryUser::new();
    let target = EntityRef::new(EntityKind::Track, "/old/song.flac");
    let mut personal = UserData::default();
    personal.entry(LOCAL_USER, &target, 1).note = Some("Keep this note".into());
    let identity = TrackIdentity::of(&AudioFile {
        path: target.key.clone(),
        size: 100,
        ..Default::default()
    });
    for version in 1..=USER_FORMAT_VERSION {
        let mut document = super::super::to_json(&personal);
        document.set("format_version", version.into());
        for (field, invalid) in [
            ("path", "null"),
            ("path", r#""""#),
            ("path", r#""/old/invalid\u0000.flac""#),
            ("duration_ms", "\"1000\""),
            ("sample_rate", "4294967296"),
            ("bit_depth", "65536"),
            ("channels", "-1"),
            ("fingerprint", "42"),
            ("metadata", "{\"title\":[7]}"),
        ] {
            let mut row = identity.to_json();
            row.set(field, crate::json::parse(invalid).unwrap());
            document.set("track_identities", Json::Arr(vec![row]));
            let original = document.to_string_pretty();
            std::fs::write(fixture.path(), &original).unwrap();
            assert!(
                super::super::from_json(&document).is_err(),
                "{version} {field}"
            );
            assert!(load(&fixture.path()).is_err(), "{version} {field}");
            assert_eq!(std::fs::read_to_string(fixture.path()).unwrap(), original);
        }

        let mut row = identity.to_json();
        row.set("fingerprint", Json::Null);
        document.set("track_identities", Json::Arr(vec![row]));
        let restored = super::super::from_json(&document).unwrap();
        assert_eq!(restored.track_identities, vec![identity.clone()]);
        assert_eq!(
            restored.find(LOCAL_USER, &target),
            personal.find(LOCAL_USER, &target)
        );
    }
}

#[test]
fn personal_reads_refuse_conflicting_relocation_rows_for_the_same_path() {
    let fixture = super::super::test_support::TemporaryUser::new();
    let identity = TrackIdentity::of(&AudioFile {
        path: "/music/song.flac".into(),
        size: 100,
        ..Default::default()
    });
    let mut distinct = identity.clone();
    distinct.path = "/music/another.flac".into();
    let mut conflicting = identity.clone();
    conflicting.size += 1;

    let mut document = super::super::to_json(&UserData::default());
    document.set(
        "track_identities",
        Json::Arr(vec![
            identity.to_json(),
            distinct.to_json(),
            identity.to_json(),
        ]),
    );
    let restored = super::super::from_json(&document).unwrap();
    assert_eq!(restored.track_identities, vec![identity.clone(), distinct]);

    for rows in [
        vec![identity.to_json(), conflicting.to_json()],
        vec![conflicting.to_json(), identity.to_json()],
    ] {
        document.set("track_identities", Json::Arr(rows));
        let original = document.to_string_pretty();
        std::fs::write(fixture.path(), &original).unwrap();
        assert!(matches!(
            super::super::from_json(&document),
            Err(StoreError::Invalid("conflicting track relocation evidence"))
        ));
        assert!(load(&fixture.path()).is_err());
        assert_eq!(std::fs::read_to_string(fixture.path()).unwrap(), original);
    }
}

#[test]
fn relocation_requires_the_same_plural_artist_evidence() {
    let library = |path: &str, field: &str, value: &str| {
        crate::model::build(
            vec![crate::model::tests::track(
                path,
                &[
                    ("title", "Song"),
                    ("artist", "Fallback Artist"),
                    ("albumartist", "Fallback Album Artist"),
                    ("album", "Album"),
                    (field, value),
                ],
                1000,
            )],
            vec!["/m".into()],
            0,
            &[],
        )
    };
    let from = EntityRef::new(EntityKind::Track, "/old/song.flac");
    let to = EntityRef::new(EntityKind::Track, "/new/song.flac");
    for field in ["artists", "albumartists"] {
        let old = library(&from.key, field, "First Artist");
        let matching = library(&to.key, field, "First Artist");
        let different = library(&to.key, field, "Different Artist");
        let mut data = UserData::default();
        for owner in [LOCAL_USER, "other-listener"] {
            data.entry(owner, &from, 1).note = Some(format!("{owner}'s original note"));
        }
        reconcile(&mut data, &old);

        let mut moved = data.clone();
        assert_eq!(reconcile(&mut moved, &matching).moved, 2, "{field}");
        for owner in [LOCAL_USER, "other-listener"] {
            assert!(moved.find(owner, &from).is_none());
            assert_eq!(
                moved.find(owner, &to).unwrap().note,
                data.find(owner, &from).unwrap().note,
                "{field} preserves each owner's note"
            );
        }

        let mut legacy = data.clone();
        for identity in &mut legacy.track_identities {
            identity.metadata.remove(field);
        }
        let mut waiting = data.clone();
        for (records, catalog) in [(&mut waiting, &different), (&mut legacy, &matching)] {
            let report = reconcile(records, catalog);
            assert_eq!((report.moved, report.waiting), (0, 2), "{field}");
            for owner in [LOCAL_USER, "other-listener"] {
                assert_eq!(records.find(owner, &from), data.find(owner, &from));
                assert!(records.find(owner, &to).is_none());
            }
        }

        reconcile(&mut legacy, &old);
        assert_eq!(reconcile(&mut legacy, &matching).moved, 2, "{field}");
    }
}
