use super::*;

#[test]
fn a_printed_name_is_one_safe_shell_argument() {
    assert_eq!(shell_arg("Guns N' Roses"), "'Guns N'\\'' Roses'");
}

#[test]
fn genre_links_use_the_catalogue_id_in_a_partial_graph() {
    let catalog = Catalog {
        genres: vec![
            aede_core::model::Genre {
                id: 1,
                name: "Bé-bop".into(),
                key: "be bop".into(),
            },
            aede_core::model::Genre {
                id: 4,
                name: "Hard Bop".into(),
                key: "hard bop".into(),
            },
        ],
        ..Default::default()
    };
    assert_eq!(
        open_command(&catalog, EntityKind::Genre, 1).as_deref(),
        Some("aede genre 'Bé-bop'")
    );
    assert_eq!(
        open_command(&catalog, EntityKind::Genre, 4).as_deref(),
        Some("aede genre 'Hard Bop'")
    );
}

#[test]
fn graph_pages_prefer_identifiers_that_remove_title_ambiguity() {
    let mut catalog = Catalog::default();
    catalog.recordings.push(aede_core::model::Recording {
        id: 0,
        title: "Same Title".into(),
        mbid: Some("recording-id".into()),
        ..Default::default()
    });
    let recording = &catalog.recordings[0];
    let command = open_command(&catalog, EntityKind::Recording, recording.id).expect("command");
    assert_eq!(command, "aede recording 'recording-id'");
}

#[test]
fn local_recording_commands_keep_same_title_performances_reachable() {
    let mut catalog = Catalog::default();
    let paths = [
        "/music/Studio/01.flac".to_string(),
        format!(
            "/music/{}/Live's edition/01.flac",
            "long-folder/".repeat(12)
        ),
    ];
    for (id, path) in paths.iter().enumerate() {
        let id = id as Id;
        catalog.files.push(aede_core::model::AudioFile {
            id,
            path: path.clone(),
            ..Default::default()
        });
        catalog.tracks.push(aede_core::model::Track {
            id,
            file_id: id,
            recording_id: id,
            ..Default::default()
        });
        catalog.recordings.push(aede_core::model::Recording {
            id,
            title: "Same Song".into(),
            key: "same song".into(),
            track_ids: vec![id],
            ..Default::default()
        });
    }
    let mut navigation = Navigation::default();
    for (id, path) in paths.iter().enumerate() {
        let id = id as Id;
        let reference = format!("local:{path}");
        let command = open_command(&catalog, EntityKind::Recording, id).expect("command");
        assert_eq!(command, format!("aede recording {}", shell_arg(&reference)));
        assert_eq!(
            catalog
                .find_recordings(&reference)
                .iter()
                .map(|recording| recording.id)
                .collect::<Vec<_>>(),
            [id]
        );
        navigation.entity(&catalog, "Recording", EntityKind::Recording, id);
    }
    assert_eq!(navigation.rows.len(), 2, "each performance stays reachable");
    let rendered = navigation.render();
    for path in paths {
        let command = format!("aede recording {}", shell_arg(&format!("local:{path}")));
        assert!(rendered.contains(&command), "complete command: {rendered}");
    }
}

#[test]
fn credited_artists_open_by_musicbrainz_id_even_when_absent_from_tags() {
    let mut navigation = Navigation::default();
    navigation.source_artist("artist-id");
    assert_eq!(
        navigation.rows,
        vec![("Credited artist".into(), "aede artist 'artist-id'".into())]
    );
    navigation.source_artist("artist-id");
    assert_eq!(navigation.rows.len(), 1);
}

#[test]
fn m1_audit_source_artist_continuations_group_only_uuid_case_and_keep_supplied_spelling() {
    let uuid = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    for (first, second, count) in [
        (uuid.to_ascii_uppercase(), uuid, 1),
        ("LEGACY-ARTIST".into(), "legacy-artist", 2),
    ] {
        let mut navigation = Navigation::default();
        navigation.source_artist(&first);
        navigation.source_artist(second);
        assert_eq!(navigation.rows.len(), count);
        let rendered = navigation.render();
        assert!(
            rendered.contains(&format!("aede artist '{}'", first)),
            "{rendered}"
        );
        assert_eq!(
            rendered.contains(&format!("aede artist '{second}'")),
            count == 2,
            "{rendered}"
        );
    }
}

#[test]
fn m1_audit_virtual_recording_navigation_keeps_each_selected_member() {
    for sacd in [false, true] {
        let catalog = Catalog {
            files: vec![aede_core::model::AudioFile {
                path: "/music/disc.iso".into(),
                ..Default::default()
            }],
            tracks: (0..2)
                .map(|id| aede_core::model::Track {
                    id,
                    recording_id: id,
                    image_member: (!sacd).then(|| format!("audio/{id}.flac")),
                    sacd: sacd.then_some(aede_core::sacd::Selection {
                        area: 0,
                        track: id as u8,
                        first_frame: id * 750,
                        frames: 750,
                    }),
                    ..Default::default()
                })
                .collect(),
            recordings: (0..2)
                .map(|id| aede_core::model::Recording {
                    id,
                    track_ids: vec![id],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let mut navigation = Navigation::default();
        for id in 0..2 {
            let reference =
                aede_core::user::EntityRef::of(&catalog, EntityKind::Recording, id).unwrap();
            assert_eq!(
                open_command(&catalog, EntityKind::Recording, id).unwrap(),
                format!("aede recording {}", shell_arg(&reference.key)),
                "SACD={sacd}, recording={id}"
            );
            navigation.entity(&catalog, "Recording", EntityKind::Recording, id);
        }
        assert_eq!(navigation.rows.len(), 2);
    }
}

#[test]
fn m1_audit_local_artist_navigation_preserves_an_exact_name_when_the_mbid_is_ambiguous() {
    let catalog = Catalog {
        artists: ["Example Musician", "E. Musician"]
            .into_iter()
            .enumerate()
            .map(|(id, name)| aede_core::model::Artist {
                id: id as Id,
                name: name.into(),
                key: aede_core::text::normalize(name),
                mbid: Some("abcdefab-cdef-4abc-8def-abcdefabcdef".into()),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    for artist in &catalog.artists {
        let (matching, _) = catalog.find_artists(&artist.name);
        assert_eq!(
            matching.iter().map(|row| row.id).collect::<Vec<_>>(),
            [artist.id]
        );
        assert_eq!(
            open_command(&catalog, EntityKind::Artist, artist.id).unwrap(),
            format!("aede artist {}", shell_arg(&artist.name)),
            "a shared identifier must not silently open another local row"
        );
    }
}
