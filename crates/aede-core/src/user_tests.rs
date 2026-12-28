//! Tests for [`super`], split out of `user.rs`.
//!
//! Declared there with `#[path]`, so this is still that module's own
//! child and still reaches its private items through `use super::*`.
//! Only the length of a file changed.

use super::test_support::library;
use super::*;
use crate::model;

#[test]
fn personal_json_refuses_duplicate_keys_before_a_rewrite_or_import() {
    let file = test_support::TemporaryUser::new();
    for fields in [
        r#""annotations":[{"target":"track:/m/a.flac","note":"Keep me"}],"annotations":[]"#,
        r#""annotations":[{"target":"track:/m/a.flac","note":"Keep me","\u006eote":null}]"#,
    ] {
        let document = format!(r#"{{"format_version":{USER_FORMAT_VERSION},{fields}}}"#);
        std::fs::write(file.path(), &document).unwrap();
        let result = load(&file.path()).and_then(|held| save(&held.unwrap(), &file.path()));
        assert!(result.unwrap_err().to_string().contains("duplicate"));
        assert_eq!(std::fs::read_to_string(file.path()).unwrap(), document);
    }
}

#[test]
fn genre_references_keep_the_display_name_when_catalogue_ids_are_sparse() {
    let catalog = Catalog {
        genres: vec![
            model::Genre {
                id: 1,
                name: "Bé-bop".into(),
                key: "be bop".into(),
            },
            model::Genre {
                id: 4,
                name: "Hard Bop".into(),
                key: "hard bop".into(),
            },
        ],
        ..Default::default()
    };
    for (id, name) in [(1, "Bé-bop"), (4, "Hard Bop")] {
        let reference = EntityRef::of(&catalog, EntityKind::Genre, id).unwrap();
        assert_eq!(reference.display_name(&catalog), name);
    }
}

#[test]
fn clock_rollback_does_not_make_an_older_annotation_backup_replace_a_recent_edit() {
    let source = EntityRef::new(EntityKind::Track, "/music/source.flac");
    let target = EntityRef::new(EntityKind::Track, "/music/target.flac");
    let relation = crate::graph::RelationRef {
        source: source.clone(),
        target: target.clone(),
        kind: "alternate".into(),
        provenance: "manual".into(),
        source_id: None,
    };
    let mut current = UserData::default();
    current.entry(LOCAL_USER, &source, 10).note = Some("copied today".into());
    current.entry(LOCAL_USER, &target, 10).note = Some("old note".into());
    current.relation_entry(LOCAL_USER, &relation, 10).note = Some("old relation note".into());
    let mut backup = current.clone();
    backup.entry(LOCAL_USER, &target, 15).mark_updated(15);
    backup
        .relation_entry(LOCAL_USER, &relation, 15)
        .mark_updated(15);

    current.entry(LOCAL_USER, &target, 20).mark_updated(20);
    assert!(current.copy(LOCAL_USER, &source, &target, 12));
    let edge = current.relation_entry(LOCAL_USER, &relation, 20);
    edge.mark_updated(20);
    edge.note = Some("edited today".into());
    edge.mark_updated(12);
    let mut current = from_json(&to_json(&current)).unwrap();
    let result = merge(&mut current, backup);
    assert_eq!(result.updated, 0);
    let target = current.find(LOCAL_USER, &target).unwrap();
    assert_eq!(
        (target.note.as_deref(), target.updated_at),
        (Some("copied today"), 20)
    );
    let edge = current.find_relation(LOCAL_USER, &relation).unwrap();
    assert_eq!(
        (edge.note.as_deref(), edge.updated_at),
        (Some("edited today"), 20)
    );
}

#[test]
fn m1_audit_explicit_musicbrainz_references_preserve_uuid_casing_and_ambiguity() {
    let lower = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let upper = lower.to_ascii_uppercase();
    for kind in [
        EntityKind::Artist,
        EntityKind::Recording,
        EntityKind::Work,
        EntityKind::ReleaseGroup,
    ] {
        let make_catalog = |ids: &[&str]| Catalog {
            artists: ids
                .iter()
                .enumerate()
                .map(|(id, mbid)| model::Artist {
                    id: id as Id,
                    key: format!("example {id}"),
                    mbid: Some((*mbid).into()),
                    ..Default::default()
                })
                .collect(),
            recordings: ids
                .iter()
                .enumerate()
                .map(|(id, mbid)| model::Recording {
                    id: id as Id,
                    mbid: Some((*mbid).into()),
                    ..Default::default()
                })
                .collect(),
            works: ids
                .iter()
                .enumerate()
                .map(|(id, mbid)| model::Work {
                    id: id as Id,
                    mbid: (*mbid).into(),
                    ..Default::default()
                })
                .collect(),
            release_groups: ids
                .iter()
                .enumerate()
                .map(|(id, mbid)| model::ReleaseGroup {
                    id: id as Id,
                    mbid: (*mbid).into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let reference = |mbid: &str| {
            EntityRef::new(
                kind,
                if kind == EntityKind::Artist {
                    format!("mbid:{mbid}")
                } else {
                    mbid.to_string()
                },
            )
        };
        assert_eq!(
            reference(lower).resolve(&make_catalog(&[&upper])),
            Some(0),
            "{kind:?}"
        );
        assert_eq!(
            reference(lower).resolve(&make_catalog(&[lower, &upper])),
            None,
            "{kind:?}: ambiguous"
        );
        assert_eq!(
            reference("legacy-id").resolve(&make_catalog(&["LEGACY-ID"])),
            None,
            "{kind:?}: legacy casing"
        );
        assert_eq!(
            reference("legacy-id").resolve(&make_catalog(&["legacy-id"])),
            Some(0),
            "{kind:?}: literal legacy"
        );
    }
}

#[test]
fn m1_audit_ambiguous_recording_ids_keep_precise_local_reference_round_trips() {
    let lower = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let upper = lower.to_ascii_uppercase();
    for ids in [
        [lower, upper.as_str()],
        ["legacy-recording", "legacy-recording"],
    ] {
        let catalog = Catalog {
            files: (0..2)
                .map(|id| model::AudioFile {
                    id,
                    path: format!("/music/{id}.flac"),
                    ..Default::default()
                })
                .collect(),
            tracks: (0..2)
                .map(|id| model::Track {
                    id,
                    file_id: id,
                    recording_id: id,
                    ..Default::default()
                })
                .collect(),
            recordings: ids
                .into_iter()
                .enumerate()
                .map(|(id, mbid)| model::Recording {
                    id: id as Id,
                    mbid: Some(mbid.into()),
                    track_ids: vec![id as Id],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        assert_eq!(
            EntityRef::new(EntityKind::Recording, ids[0]).resolve(&catalog),
            None
        );
        for id in 0..2 {
            let reference = EntityRef::of(&catalog, EntityKind::Recording, id).unwrap();
            assert_eq!(reference.key, format!("local:/music/{id}.flac"));
            assert_eq!(reference.resolve(&catalog), Some(id));
            assert_eq!(
                catalog.recordings[id as usize].mbid.as_deref(),
                Some(ids[id as usize])
            );
        }
    }
}

#[test]
fn missing_legacy_owners_and_explicit_owners_survive_loading_and_saving() {
    use super::test_support::{TemporaryUser, owner_scoped_rows};
    use crate::json::Json;

    for version in [1, USER_FORMAT_VERSION] {
        for owner in [None, Some("account-alice")] {
            let fixture = TemporaryUser::new();
            let mut document = Json::obj();
            document.set("format_version", version.into());
            for (table, mut row) in owner_scoped_rows() {
                if let Some(owner) = owner {
                    row.set("owner", owner.into());
                }
                document.set(table, Json::Arr(vec![row]));
            }
            let original = document.to_string_pretty();
            std::fs::write(fixture.path(), &original).unwrap();
            let data = load(&fixture.path()).unwrap().unwrap();
            assert_eq!(std::fs::read(fixture.path()).unwrap(), original.as_bytes());
            save(&data, &fixture.path()).unwrap();
            let stored =
                crate::json::parse(&std::fs::read_to_string(fixture.path()).unwrap()).unwrap();
            for (table, _) in owner_scoped_rows() {
                let rows = stored.get(table).unwrap().as_arr().unwrap();
                assert_eq!(rows.len(), 1, "v{version} {table}");
                assert_eq!(
                    rows[0].field_str("owner").as_deref(),
                    Some(owner.unwrap_or(LOCAL_USER)),
                    "v{version} {table}"
                );
            }
        }
    }
}

#[test]
fn malformed_personal_owners_are_rejected_without_rewriting_original_data() {
    use super::test_support::{TemporaryUser, owner_scoped_rows};
    use crate::json::Json;

    let mut failures = Vec::new();
    for version in [1, USER_FORMAT_VERSION] {
        for (table, row) in owner_scoped_rows() {
            for invalid in [
                Json::Null,
                Json::Bool(true),
                Json::Num(42.0),
                Json::obj(),
                Json::Arr(vec![]),
            ] {
                let fixture = TemporaryUser::new();
                let mut document = Json::obj();
                document.set("format_version", version.into());
                let mut row = row.clone();
                row.set("owner", invalid.clone());
                document.set(table, Json::Arr(vec![row]));
                let original = document.to_string_pretty();
                std::fs::write(fixture.path(), &original).unwrap();

                // Exercise an ordinary read/modify/save caller: a rejected load
                // must prevent publication and leave the recovery input intact.
                let outcome = load(&fixture.path()).and_then(|data| {
                    save(&data.expect("the personal store exists"), &fixture.path())
                });
                let preserved = std::fs::read(fixture.path()).unwrap() == original.as_bytes();
                if outcome.is_ok() || !preserved {
                    let after = load(&fixture.path()).unwrap().unwrap();
                    let stored = to_json(&after);
                    let owner = stored.get(table).unwrap().as_arr().unwrap()[0].field_str("owner");
                    failures.push(format!(
                        "v{version} {table}: {invalid:?} accepted={}, original bytes preserved={preserved}, saved owner={owner:?}",
                        outcome.is_ok()
                    ));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} malformed owner cases violated rejection/preservation:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[cfg(unix)]
#[test]
fn saving_user_data_does_not_follow_an_existing_temporary_symlink() {
    use std::os::unix::fs::symlink;
    let root = std::env::temp_dir().join(format!("aede-user-temp-link-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("user.json");
    let victim = root.join("original.flac");
    let original = b"audio must remain untouched";
    std::fs::write(&victim, original).unwrap();
    let old_temporary = path.with_extension("json.tmp");
    symlink(&victim, &old_temporary).unwrap();
    save(&UserData::default(), &path).unwrap();
    assert_eq!(std::fs::read(&victim).unwrap(), original);
    assert!(
        !std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(load(&path).unwrap().is_some());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn importing_tied_listens_preserves_distinct_events_and_multiplicity() {
    let track = EntityRef::new(EntityKind::Track, "/m/a.flac");
    let mut incoming = UserData::default();
    for ms_played in [100, 100, 200] {
        incoming.record_play(Play {
            position_ms: None,
            owner: LOCAL_USER.into(),
            track: track.clone(),
            at: 1,
            ms_played,
            completed: true,
        });
    }
    let mut restored = UserData::default();
    merge(&mut restored, incoming.clone());
    assert_eq!(restored.plays, incoming.plays);
    assert_eq!(restored.play_count(LOCAL_USER, &track), 3);
    let before = to_json(&restored);
    assert_eq!(merge(&mut restored, incoming).plays, 0);
    assert_eq!(to_json(&restored), before);
}

#[test]
fn a_present_but_malformed_user_table_is_refused_before_data_can_be_lost() {
    for table in [
        "annotations",
        "relation_annotations",
        "plays",
        "counts",
        "collections",
        "set_aside",
        "same_artist",
        "track_identities",
        "relinks",
    ] {
        let mut document = to_json(&UserData::default());
        document.set(table, crate::json::Json::obj());
        assert!(from_json(&document).is_err(), "accepted malformed {table}");
    }
}
#[test]
fn late_plays_keep_the_newest_events_and_all_time_counts() {
    let mut data = UserData::default();
    let track = EntityRef::new(EntityKind::Track, "/m/a.flac");
    let play = |at| Play {
        position_ms: None,
        owner: LOCAL_USER.into(),
        track: track.clone(),
        at,
        ms_played: at,
        completed: true,
    };
    for at in (100..100 + HISTORY_LIMIT as u64).rev() {
        data.record_play(play(at));
    }
    data.record_play(play(1));
    assert_eq!(data.plays.len(), HISTORY_LIMIT);
    assert_eq!(data.plays.first().unwrap().at, 100);
    assert_eq!(data.plays.last().unwrap().at, 99 + HISTORY_LIMIT as u64);
    assert!(data.plays.windows(2).all(|pair| pair[0].at <= pair[1].at));
    assert_eq!(
        data.play_count(LOCAL_USER, &track),
        HISTORY_LIMIT as u32 + 1
    );
    assert_eq!(data.counts[0].last_played, 99 + HISTORY_LIMIT as u64);
}

#[test]
fn legacy_history_is_read_chronologically_without_losing_tied_events() {
    let track = EntityRef::new(EntityKind::Track, "/m/a.flac");
    let mut data = UserData::default();
    for (at, ms_played) in [(200, 1), (100, 2), (200, 3)] {
        data.record_play(Play {
            position_ms: None,
            owner: LOCAL_USER.into(),
            track: track.clone(),
            at,
            ms_played,
            completed: true,
        });
    }
    // Restore the legacy arrival order regardless of how new plays are stored.
    data.plays.sort_by_key(|play| play.ms_played);
    let mut restored = from_json(&to_json(&data)).unwrap();
    assert_eq!(
        restored
            .plays
            .iter()
            .map(|play| (play.at, play.ms_played))
            .collect::<Vec<_>>(),
        [(100, 2), (200, 1), (200, 3)]
    );
    assert_eq!(restored.counts, data.counts);
    assert!(restored.forget_last_play(LOCAL_USER, &track));
    assert_eq!(restored.plays.last().unwrap().ms_played, 1);
}

#[test]
fn windows_references_and_personal_data_keep_native_paths_across_rebuilds() {
    for root in [
        r"C:\Music",
        r"\\?\C:\Music",
        r"\\nas\music",
        r"\\?\UNC\nas\music",
    ] {
        let path = format!("{root}\\Legion\\01.flac");
        let first = library(&[&path]);
        let track = EntityRef::of(&first, EntityKind::Track, first.tracks[0].id).unwrap();
        let release = EntityRef::of(&first, EntityKind::Release, first.releases[0].id).unwrap();
        assert_eq!(track.key, path);
        assert!(release.key.ends_with(&format!("{root}\\Legion")));
        let mut data = UserData::default();
        for target in [&track, &release] {
            data.entry(LOCAL_USER, target, 1).note = Some("keep me".into());
        }
        data.record_play(Play {
            position_ms: None,
            owner: LOCAL_USER.into(),
            track: track.clone(),
            at: 1,
            ms_played: 1000,
            completed: true,
        });
        let mut restored = from_json(&to_json(&data)).unwrap();
        let second = library(&[&path]);
        let report = reconcile(&mut restored, &second);
        assert_eq!(report.waiting, 0);
        assert_eq!(report.moved, 0);
        assert_eq!(restored.annotations, data.annotations);
        assert_eq!(restored.plays, data.plays);
        assert_eq!(restored.counts, data.counts);
        assert!(track.resolve(&second).is_some());
        assert!(release.resolve(&second).is_some());
    }
}

#[test]
fn legacy_windows_release_notes_are_preserved_without_guessing_an_edition() {
    let catalog = library(&[r"C:\Music\Original\01.flac", r"C:\Music\Remaster\01.flac"]);
    assert_eq!(catalog.releases.len(), 2);
    let legacy = EntityRef::new(EntityKind::Release, "deicide|legion|");
    let mut data = UserData::default();
    data.entry(LOCAL_USER, &legacy, 1).note = Some("keep me".into());
    let report = reconcile(&mut data, &catalog);
    assert_eq!(report.waiting, 1);
    assert_eq!(data.annotations[0].target, legacy);
    assert_eq!(data.annotations[0].note.as_deref(), Some("keep me"));
}

#[test]
fn a_reference_survives_the_renumbering_a_scan_does() {
    // Catalog identifiers are positions in a vector, and a scan hands them
    // out afresh. Keying anything a user wrote by one of those is how the
    // imported analyses were lost the first time.
    let first = library(&["/m/a.flac", "/m/b.flac"]);
    let reference = EntityRef::of(&first, EntityKind::Track, 1).expect("a second track");

    // The same library, walked in another order, gives other identifiers.
    let second = library(&["/m/b.flac", "/m/a.flac"]);
    let resolved = reference.resolve(&second).expect("still found");
    assert_eq!(
        second
            .file(second.track(resolved).unwrap().file_id)
            .unwrap()
            .path,
        reference.key,
        "the reference names the file, not its position"
    );
}

#[test]
fn a_note_whose_target_is_gone_is_kept_waiting() {
    // The drive is unplugged, not the note deleted. Dropping what a user
    // wrote because a file is momentarily absent is the one unforgivable
    // failure in this program.
    let catalog = library(&["/m/a.flac"]);
    let mut data = UserData::default();
    let missing = EntityRef::new(EntityKind::Track, "/elsewhere/gone.flac");
    data.entry(LOCAL_USER, &missing, 10).note = Some("keep me".into());

    let report = reconcile(&mut data, &catalog);
    assert_eq!(report.waiting, 1);
    assert_eq!(data.annotations.len(), 1, "nothing was dropped");
    assert_eq!(data.annotations[0].note.as_deref(), Some("keep me"));
}

#[test]
fn a_file_that_moved_takes_its_note_with_it() {
    let mut data = UserData::default();
    let old = EntityRef::new(EntityKind::Track, "/old/place/a.flac");
    data.entry(LOCAL_USER, &old, 10).rating = Some(5);
    reconcile(&mut data, &library(&["/old/place/a.flac"]));

    let catalog = library(&["/m/a.flac"]);
    let report = reconcile(&mut data, &catalog);
    assert_eq!(report.moved, 1);
    assert_eq!(data.annotations[0].target.key, "/m/a.flac");
    assert_eq!(data.annotations[0].rating, Some(5));
}

#[test]
fn an_unrelated_same_named_file_does_not_take_a_legacy_note() {
    let mut data = UserData::default();
    let old = EntityRef::new(EntityKind::Track, "/old/a.flac");
    data.entry(LOCAL_USER, &old, 10).note = Some("original recording".into());
    let catalog = library(&["/new/a.flac"]);
    let report = reconcile(&mut data, &catalog);
    assert_eq!(report.moved, 0);
    assert_eq!(report.waiting, 1);
    assert_eq!(data.annotations[0].target, old);
}

#[test]
fn a_changed_size_does_not_match_saved_file_identity() {
    let mut data = UserData::default();
    let old = EntityRef::new(EntityKind::Track, "/old/a.flac");
    data.entry(LOCAL_USER, &old, 10).loved = true;
    reconcile(&mut data, &library(&["/old/a.flac"]));
    let mut catalog = library(&["/new/a.flac"]);
    catalog.files[0].size += 1;
    let report = reconcile(&mut data, &catalog);
    assert_eq!(report.moved, 0);
    assert_eq!(data.annotations[0].target, old);
}

#[test]
fn a_multidisc_album_keeps_its_note_when_the_first_disc_is_removed() {
    let before = library(&["/m/Legion/Disc 1/01.flac", "/m/Legion/Disc 2/02.flac"]);
    assert_eq!(before.releases.len(), 1);
    let reference = EntityRef::of(&before, EntityKind::Release, 0).unwrap();
    let after = library(&["/m/Legion/Disc 2/02.flac"]);
    assert!(reference.resolve(&after).is_some());
    assert!(reference.key.ends_with("/m/Legion"));
}

#[test]
fn two_files_of_the_same_name_are_not_guessed_between() {
    // Moving a note onto the wrong track is worse than leaving it waiting,
    // because nothing on screen would ever say so.
    let mut data = UserData::default();
    let old = EntityRef::new(EntityKind::Track, "/old/a.flac");
    data.entry(LOCAL_USER, &old, 10).loved = true;

    reconcile(&mut data, &library(&["/old/a.flac"]));
    let catalog = library(&["/m/one/a.flac", "/m/two/a.flac"]);
    let report = reconcile(&mut data, &catalog);
    assert_eq!(report.moved, 0);
    assert_eq!(report.waiting, 1);
    assert_eq!(data.annotations[0].target.key, "/old/a.flac");
}

#[test]
fn a_moved_file_requires_matching_metadata_and_preserves_evidence_on_disk() {
    let from = EntityRef::new(EntityKind::Track, "/old/a.flac");
    let mut data = UserData::default();
    data.entry(LOCAL_USER, &from, 1).note = Some("keep me".into());
    reconcile(&mut data, &library(&["/old/a.flac"]));
    let mut restored = from_json(&to_json(&data)).unwrap();
    assert_eq!(restored.track_identities, data.track_identities);
    let mut changed = library(&["/new/a.flac"]);
    changed.files[0]
        .tags
        .insert("title".into(), vec!["another recording".into()]);
    assert_eq!(reconcile(&mut restored, &changed).moved, 0);
    assert_eq!(restored.annotations[0].target, from);
    assert_eq!(
        reconcile(&mut restored, &library(&["/new/a.flac"])).moved,
        1
    );
    assert_eq!(restored.annotations[0].note.as_deref(), Some("keep me"));
}

#[test]
fn legacy_disc_folder_references_migrate_to_the_surviving_album() {
    for (old, remaining) in [
        ("/m/Legion/Disc 1", "/m/Legion/Disc 2/02.flac"),
        (
            "/m/Legion|Original/Disc 1",
            "/m/Legion|Original/Disc 2/02.flac",
        ),
        (r"C:\Music\Legion\Disc 1", r"C:\Music\Legion\Disc 2\02.flac"),
    ] {
        let catalog = library(&[remaining]);
        let legacy = EntityRef::new(EntityKind::Release, format!("deicide|legion|{old}"));
        let canonical = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
        assert_eq!(legacy.resolve(&catalog), Some(0));
        let mut data = UserData::default();
        data.entry(LOCAL_USER, &legacy, 1).note = Some("original note".into());
        assert_eq!(reconcile(&mut data, &catalog).waiting, 0);
        assert_eq!(data.annotations[0].target, canonical);
        assert_eq!(data.annotations[0].note.as_deref(), Some("original note"));
    }
    let pipes = library(&["/m/Legion|Original/01.flac"]);
    assert_eq!(
        EntityRef::of(&pipes, EntityKind::Release, 0)
            .unwrap()
            .resolve(&pipes),
        Some(0)
    );
}

#[test]
fn automatic_relocation_never_merges_personal_records() {
    let mut data = UserData::default();
    let old = EntityRef::new(EntityKind::Track, "/old/a.flac");
    let next = EntityRef::new(EntityKind::Track, "/new/a.flac");
    data.entry(LOCAL_USER, &old, 1).note = Some("old note".into());
    reconcile(&mut data, &library(&["/old/a.flac"]));
    data.entry(LOCAL_USER, &next, 2).note = Some("new note".into());
    assert_eq!(reconcile(&mut data, &library(&["/new/a.flac"])).moved, 0);
    assert_eq!(
        data.find(LOCAL_USER, &old).unwrap().note.as_deref(),
        Some("old note")
    );
    assert_eq!(
        data.find(LOCAL_USER, &next).unwrap().note.as_deref(),
        Some("new note")
    );
}

#[test]
fn two_old_references_never_converge_on_one_personal_record() {
    let first = EntityRef::new(EntityKind::Track, "/old/one/a.flac");
    let second = EntityRef::new(EntityKind::Track, "/old/two/a.flac");
    let mut data = UserData::default();
    data.entry(LOCAL_USER, &first, 1).note = Some("first copy".into());
    data.entry(LOCAL_USER, &second, 1).note = Some("second copy".into());
    reconcile(&mut data, &library(&["/old/one/a.flac", "/old/two/a.flac"]));
    let before = data.annotations.clone();
    let report = reconcile(&mut data, &library(&["/new/a.flac"]));
    assert_eq!(report.moved, 0);
    assert_eq!(report.waiting, 2);
    assert_eq!(data.annotations, before);
}

#[test]
fn legacy_album_migration_never_overwrites_an_existing_canonical_note() {
    let catalog = library(&["/m/Legion/Disc 2/02.flac"]);
    let legacy = EntityRef::new(EntityKind::Release, "deicide|legion|/m/Legion/Disc 1");
    let canonical = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let mut data = UserData::default();
    data.entry(LOCAL_USER, &legacy, 1).note = Some("legacy".into());
    data.entry(LOCAL_USER, &canonical, 2).note = Some("current".into());
    let before = data.annotations.clone();
    assert_eq!(reconcile(&mut data, &catalog).moved, 0);
    assert_eq!(data.annotations, before);
}

#[test]
fn copying_annotations_between_kinds_preserves_track_visibility_and_album_correction() {
    let track = EntityRef::new(EntityKind::Track, "/music/01.flac");
    let album = EntityRef::new(EntityKind::Release, "artist|album|/music");
    let other_album = EntityRef::new(EntityKind::Release, "artist|other|/music/other");
    let mut playback = aede_audio::playback::PlaybackProfile::neutral();
    playback.preamp = -3.0;
    let correction = std::sync::Arc::new(AlbumProfile::from_profile(&playback).unwrap());

    let mut data = UserData::default();
    let marked_track = data.entry(LOCAL_USER, &track, 1);
    marked_track.note = Some("Track note".into());
    marked_track.album_hidden = true;
    let marked_album = data.entry(LOCAL_USER, &album, 1);
    marked_album.note = Some("Album note".into());
    marked_album.album_dsp = Some(correction.clone());

    assert!(data.copy(LOCAL_USER, &track, &album, 2));
    let marked_album = data.find(LOCAL_USER, &album).unwrap();
    assert_eq!(marked_album.note.as_deref(), Some("Track note"));
    assert_eq!(marked_album.album_dsp.as_ref(), Some(&correction));

    assert!(data.copy(LOCAL_USER, &album, &other_album, 3));
    let other = data.entry(LOCAL_USER, &other_album, 4);
    assert_eq!(other.album_dsp.as_ref(), Some(&correction));
    other.note = Some("Other album note".into());

    assert!(data.copy(LOCAL_USER, &other_album, &track, 5));
    let saved = from_json(&to_json(&data)).unwrap();
    let marked_track = saved.find(LOCAL_USER, &track).unwrap();
    assert_eq!(marked_track.note.as_deref(), Some("Other album note"));
    assert!(marked_track.album_hidden);
    assert!(marked_track.album_dsp.is_none());
}

#[test]
fn one_record_holds_every_kind_of_opinion() {
    let mut data = UserData::default();
    let album = EntityRef::new(EntityKind::Release, "deicide|legion|/m");
    {
        let a = data.entry(LOCAL_USER, &album, 10);
        a.loved = true;
        a.rating = Some(4);
        a.note = Some("the reissue is better".into());
        a.tags.insert("to rip again".into());
    }
    assert_eq!(data.annotations.len(), 1, "one record, not four");

    // And copying it all onto another album is one operation.
    let other = EntityRef::new(EntityKind::Release, "deicide|once upon|/m");
    assert!(data.copy(LOCAL_USER, &album, &other, 20));
    let copied = data.find(LOCAL_USER, &other).expect("copied");
    assert_eq!(copied.rating, Some(4));
    assert!(copied.loved);
    assert_eq!(copied.tags.len(), 1);

    // Copying from a target nobody said anything about says so.
    let empty = EntityRef::new(EntityKind::Release, "nobody|nothing|/m");
    assert!(!data.copy(LOCAL_USER, &empty, &other, 30));
}

#[test]
fn annotation_cleanup_preserves_retained_duplicates_before_removing_any_empty_record() {
    let target = EntityRef::new(EntityKind::Release, "artist|album|/music/album");
    let empty = Annotation {
        owner: "alice".into(),
        target: target.clone(),
        created_at: 10,
        updated_at: 20,
        ..Default::default()
    };
    let mut retained = empty.clone();
    retained.loved = true;
    retained.rating = Some(4);
    retained.note = Some("Retained duplicate".into());
    retained.tags.insert("retained tag".into());
    retained.created_at = 1;
    retained.updated_at = 2;
    let mut other_owner = retained.clone();
    other_owner.owner = "bob".into();
    let mut other_target = retained.clone();
    other_target.target = EntityRef::new(EntityKind::Release, "artist|other|/music/other");
    let relation = crate::graph::RelationRef {
        source: EntityRef::new(EntityKind::Artist, "known artist"),
        kind: "credit:performer".into(),
        target: EntityRef::new(EntityKind::Recording, "recording-id"),
        provenance: "musicbrainz".into(),
        source_id: Some("empty-relation".into()),
    };
    let mut relations = UserData::default();
    relations.relation_entry("alice", &relation, 3);
    let mut retained_relation = relations.relation_annotations[0].clone();
    retained_relation.relation.source_id = Some("retained-relation".into());
    retained_relation.note = Some("Retained relation note".into());
    relations
        .relation_annotations
        .push(retained_relation.clone());

    let cases = [
        (
            "first empty before retained content",
            vec![empty.clone(), retained.clone()],
            None,
        ),
        (
            "intervening empty duplicate does not hide the conflict",
            vec![empty.clone(), empty.clone(), retained.clone()],
            None,
        ),
        ("singleton empty", vec![empty.clone()], Some(Vec::new())),
        (
            "all duplicates empty",
            vec![empty.clone(), empty.clone()],
            Some(Vec::new()),
        ),
        (
            "first populated record keeps precedence",
            vec![retained.clone(), empty.clone(), retained.clone()],
            Some(vec![retained.clone(), retained.clone()]),
        ),
        (
            "another owner is independent",
            vec![empty.clone(), other_owner.clone()],
            Some(vec![other_owner]),
        ),
        (
            "another target is independent",
            vec![empty, other_target.clone()],
            Some(vec![other_target]),
        ),
    ];
    let mut failures = Vec::new();
    for (name, annotations, expected) in cases {
        let mut data = UserData {
            annotations,
            relation_annotations: relations.relation_annotations.clone(),
            ..Default::default()
        };
        let before = data.clone();
        let document = to_json(&data).to_string_pretty();
        let result = data.forget_empty();
        match expected {
            None => {
                if result.is_ok() {
                    failures.push(format!("{name}: ambiguous cleanup was accepted"));
                }
                let annotations_unchanged = data.annotations == before.annotations;
                let relations_unchanged = data.relation_annotations == before.relation_annotations;
                let document_unchanged = to_json(&data).to_string_pretty() == document;
                if !annotations_unchanged || !relations_unchanged || !document_unchanged {
                    failures.push(format!(
                        "{name}: annotations unchanged={annotations_unchanged}, relations unchanged={relations_unchanged}, document unchanged={document_unchanged}"
                    ));
                }
            }
            Some(annotations) => {
                if result.is_err() {
                    failures.push(format!("{name}: safe cleanup was refused"));
                }
                let expected = UserData {
                    annotations,
                    relation_annotations: vec![retained_relation.clone()],
                    ..Default::default()
                };
                if data.annotations != expected.annotations
                    || data.relation_annotations != expected.relation_annotations
                    || to_json(&data).to_string_pretty() != to_json(&expected).to_string_pretty()
                {
                    failures.push(format!("{name}: safe cleanup changed retained data"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_record_that_says_nothing_is_forgotten() {
    let mut data = UserData::default();
    let target = EntityRef::new(EntityKind::Artist, "deicide");
    data.entry(LOCAL_USER, &target, 10).loved = true;
    data.entry(LOCAL_USER, &target, 10).loved = false;
    data.forget_empty().unwrap();
    assert!(data.annotations.is_empty(), "no empty shell left behind");
}

#[test]
fn a_note_with_nothing_written_in_it_is_forgotten_too() {
    // `Some("")` — typed as empty text, read from an empty `--file`, or
    // arrived at through export and import — says exactly as much as no
    // note at all, and a record kept alive for it would be a heading and a
    // timestamp shown over nothing.
    let mut data = UserData::default();
    let target = EntityRef::new(EntityKind::Artist, "deicide");
    data.entry(LOCAL_USER, &target, 10).note = Some(String::new());
    data.forget_empty().unwrap();
    assert!(
        data.annotations.is_empty(),
        "a blank note is not content to keep the record for"
    );

    // Whitespace only is the same answer: a note of two blank lines says
    // nothing more than one of zero.
    let mut data = UserData::default();
    data.entry(LOCAL_USER, &target, 10).note = Some("  \n\n ".into());
    data.forget_empty().unwrap();
    assert!(data.annotations.is_empty());

    // Real text still keeps the record, exactly as before.
    let mut data = UserData::default();
    data.entry(LOCAL_USER, &target, 10).note = Some("the reissue is better".into());
    data.forget_empty().unwrap();
    assert_eq!(data.annotations.len(), 1, "a real note is content");
}

#[test]
fn the_log_is_bounded_and_the_counters_are_not() {
    // The log answers "what did I listen to last night"; the counters
    // answer "what have I never heard", which a truncated log cannot.
    let mut data = UserData::default();
    let track = EntityRef::new(EntityKind::Track, "/m/a.flac");
    for i in 0..(HISTORY_LIMIT as u64 + 40) {
        data.record_play(Play {
            position_ms: None,
            owner: LOCAL_USER.into(),
            track: track.clone(),
            at: 1000 + i,
            ms_played: 200_000,
            completed: true,
        });
    }
    assert_eq!(data.plays.len(), HISTORY_LIMIT, "the log is bounded");
    assert_eq!(
        data.play_count(LOCAL_USER, &track),
        HISTORY_LIMIT as u32 + 40,
        "the counter forgets nothing"
    );
    assert_eq!(
        data.plays.first().map(|p| p.at),
        Some(1040),
        "it is the oldest events that fall off"
    );
}

#[test]
fn a_round_trip_through_the_file_changes_nothing() {
    let mut data = UserData::default();
    let album = EntityRef::new(EntityKind::Release, "deicide|legion|/m");
    {
        let a = data.entry(LOCAL_USER, &album, 10);
        a.loved = true;
        a.rating = Some(5);
        a.note = Some("with a \"quote\" and a\nnewline".into());
        a.tags.insert("vinyl".into());
        a.tags.insert("to rip again".into());
    }
    data.record_play(Play {
        position_ms: None,
        owner: LOCAL_USER.into(),
        track: EntityRef::new(EntityKind::Track, "/m/a: b.flac"),
        at: 99,
        ms_played: 1234,
        completed: false,
    });

    let back = from_json(&to_json(&data)).expect("read back");
    assert_eq!(back.annotations, data.annotations);
    assert_eq!(back.plays, data.plays);
    assert_eq!(back.counts, data.counts);
}

#[test]
fn a_blank_note_leaves_no_key_for_an_import_to_read_back() {
    // `forget_empty` already drops a record that says only a blank note
    // before it is ever saved — this is the record that still has something
    // else to say (a rating, here) and is written anyway. The key itself
    // must not appear: a reader hand-inspecting the file, or another `aede`
    // importing it, would otherwise meet exactly the record this project
    // just spent a bug fixing.
    let mut data = UserData::default();
    let target = EntityRef::new(EntityKind::Track, "/m/a.flac");
    {
        let a = data.entry(LOCAL_USER, &target, 10);
        a.rating = Some(3);
        a.note = Some("   ".into());
    }
    let text = to_json(&data).to_string_pretty();
    assert!(
        !text.contains("\"note\""),
        "the key itself is absent: {text}"
    );

    let back = from_json(&crate::json::parse(&text).expect("valid JSON")).expect("user data");
    assert_eq!(
        back.annotations[0].note, None,
        "read back as no note at all"
    );
    assert_eq!(
        back.annotations[0].rating,
        Some(3),
        "the rest of the record survives"
    );
}

#[test]
fn an_unreadable_annotation_refuses_the_store_without_losing_other_notes() {
    use crate::json::Json;
    let mut root = Json::obj();
    root.set("format_version", USER_FORMAT_VERSION.into());
    let mut good = Json::obj();
    good.set("owner", LOCAL_USER.into());
    good.set("target", "artist:deicide".into());
    good.set("loved", Json::Bool(true));
    let mut broken = Json::obj();
    broken.set("owner", LOCAL_USER.into());
    broken.set("target", "nonsense-without-a-kind".into());
    broken.set("loved", Json::Bool(true));
    root.set("annotations", Json::Arr(vec![broken, good.clone()]));
    let fixture = super::test_support::TemporaryUser::new();
    let original = root.to_string_pretty();
    std::fs::write(fixture.path(), &original).unwrap();
    assert!(matches!(
        load(&fixture.path()),
        Err(crate::store::StoreError::Invalid(
            "invalid personal annotation target"
        ))
    ));
    assert_eq!(std::fs::read_to_string(fixture.path()).unwrap(), original);

    root.set("annotations", Json::Arr(vec![good]));
    let data = from_json(&root).unwrap();
    assert_eq!(data.annotations.len(), 1);
    assert_eq!(data.annotations[0].target.key, "deicide");
}

#[test]
fn a_file_from_another_version_is_refused_rather_than_half_read() {
    use crate::json::Json;
    let mut root = Json::obj();
    root.set("format_version", (USER_FORMAT_VERSION + 1).into());
    root.set("annotations", Json::Arr(vec![]));
    assert!(
        matches!(
            from_json(&root),
            Err(crate::store::StoreError::Version { .. })
        ),
        "a newer file must not be silently emptied"
    );
}

#[test]
fn a_merge_keeps_both_halves_and_says_which_won() {
    // Someone restoring half a backup wants their two halves. An import
    // that replaced would be the one operation here able to lose
    // everything at once.
    let target = EntityRef::new(EntityKind::Artist, "deicide");
    let other = EntityRef::new(EntityKind::Artist, "ozzy osbourne");

    let mut mine = UserData::default();
    mine.entry(LOCAL_USER, &target, 100).note = Some("mine, newer".into());
    mine.annotations[0].updated_at = 100;

    let mut theirs = UserData::default();
    theirs.entry(LOCAL_USER, &target, 50).note = Some("theirs, older".into());
    theirs.annotations[0].updated_at = 50;
    theirs.entry(LOCAL_USER, &other, 50).loved = true;
    theirs.annotations[1].updated_at = 50;

    let report = merge(&mut mine, theirs);
    assert_eq!(report.added, 1, "what was missing came in");
    assert_eq!(report.kept, 1, "what was newer here stayed");
    assert_eq!(
        mine.find(LOCAL_USER, &target).unwrap().note.as_deref(),
        Some("mine, newer")
    );
    assert!(mine.find(LOCAL_USER, &other).unwrap().loved);
}

#[test]
fn importing_the_same_backup_twice_changes_nothing() {
    let track = EntityRef::new(EntityKind::Track, "/m/a.flac");
    let mut source = UserData::default();
    source.entry(LOCAL_USER, &track, 10).rating = Some(4);
    source.record_play(Play {
        position_ms: None,
        owner: LOCAL_USER.into(),
        track: track.clone(),
        at: 999,
        ms_played: 1000,
        completed: true,
    });
    source
        .save_collection(LOCAL_USER, "metal", "genre:metal", 10)
        .unwrap();

    let mut into = UserData::default();
    merge(&mut into, source.clone());
    let second = merge(&mut into, source);

    assert_eq!(into.annotations.len(), 1);
    assert_eq!(into.plays.len(), 1, "an event is who, what and when");
    assert_eq!(into.collections.len(), 1);
    assert_eq!(second.plays, 0, "nothing new the second time");
    assert_eq!(
        into.play_count(LOCAL_USER, &track),
        1,
        "a counter is a total, and takes the larger"
    );
}

#[test]
fn a_saved_query_holds_the_question_and_not_the_answer() {
    // A collection that stored its result would be a playlist. Keeping the
    // expression is what makes it answer with what the library holds now.
    let mut data = UserData::default();
    assert!(
        !data
            .save_collection(LOCAL_USER, "Metal", "genre:metal", 10)
            .unwrap()
    );
    assert_eq!(
        data.collection(LOCAL_USER, "metal")
            .map(|c| c.expression.as_str()),
        Some("genre:metal"),
        "found whatever the case it was typed in"
    );
    assert!(
        data.save_collection(LOCAL_USER, "metal", "genre:metal loved", 20)
            .unwrap(),
        "saving over one says so"
    );
    assert_eq!(data.collections.len(), 1, "one name, one collection");
    assert!(data.forget_collection(LOCAL_USER, "METAL"));
    assert!(!data.forget_collection(LOCAL_USER, "metal"));
}

#[test]
fn a_token_survives_a_path_full_of_colons() {
    let reference = EntityRef::new(EntityKind::Track, "/m/a: b: c.flac");
    let back = EntityRef::parse_token(&reference.to_token()).expect("read back");
    assert_eq!(back, reference, "only the first colon separates");
}

#[test]
fn a_record_set_aside_survives_the_round_trip_and_a_merge() {
    let mut data = UserData::default();
    data.set_aside.push(SetAside {
        owner: LOCAL_USER.to_string(),
        release_group: "c9fdb94c".to_string(),
        title: "Sweet Dreams".to_string(),
        created_at: 1_700_000_000,
    });
    let text = to_json(&data).to_string_pretty();
    let back = from_json(&crate::json::parse(&text).expect("valid JSON")).expect("user data");
    assert_eq!(back.set_aside, data.set_aside);

    // The title is stored beside the identifier so a listing can show
    // something a person recognises: a decision nobody can read is one nobody
    // can undo.
    assert_eq!(back.set_aside[0].title, "Sweet Dreams");

    // Importing the same backup twice must not file the decision twice: it was
    // taken or it was not, and there are no versions of it to arbitrate.
    let mut into = back;
    let report = merge(&mut into, data.clone());
    assert_eq!(into.set_aside.len(), 1, "still one");
    assert_eq!(report.added, 0);

    // A different record is a different decision.
    let mut other = UserData::default();
    other.set_aside.push(SetAside {
        release_group: "aa11".to_string(),
        title: "The Manson Family Album".to_string(),
        ..data.set_aside[0].clone()
    });
    merge(&mut into, other);
    assert_eq!(into.set_aside.len(), 2);
}

#[test]
fn an_import_keeps_one_set_aside_decision_per_owner_for_the_same_uuid() {
    let group = "a61faa67-3ec1-4daf-a015-b1c3245621f7";
    let held = SetAside {
        owner: LOCAL_USER.into(),
        release_group: group.to_owned(),
        title: "Local title".into(),
        created_at: 20,
    };
    let mut current = UserData {
        set_aside: vec![held.clone()],
        ..Default::default()
    };
    let copied = SetAside {
        release_group: group.to_ascii_uppercase(),
        title: "Imported title".into(),
        created_at: 10,
        ..held.clone()
    };
    let other = SetAside {
        owner: "other".into(),
        ..copied.clone()
    };
    let legacy = SetAside {
        release_group: "Opaque-Group".into(),
        ..held.clone()
    };
    current.set_aside.push(legacy.clone());
    let different_legacy = SetAside {
        release_group: "opaque-group".into(),
        ..held.clone()
    };
    let incoming = UserData {
        set_aside: vec![copied, other.clone(), different_legacy.clone()],
        ..Default::default()
    };
    let incoming = from_json(&to_json(&incoming)).unwrap();
    assert_eq!(merge(&mut current, incoming.clone()).added, 2);
    assert_eq!(merge(&mut current, incoming).added, 0);
    assert_eq!(current.set_aside, [held, legacy, other, different_legacy]);
}

#[test]
fn malformed_filing_metadata_cannot_be_replaced_with_defaults() {
    use super::test_support::{TemporaryUser, owner_scoped_rows};
    use crate::json::Json;

    let fixture = TemporaryUser::new();
    for (table, row) in owner_scoped_rows().into_iter().skip(5) {
        let document = |row| {
            let mut document = Json::obj();
            document.set("format_version", USER_FORMAT_VERSION.into());
            document.set(table, Json::Arr(vec![row]));
            document
        };
        let bundle = |personal| {
            let mut bundle =
                crate::portable_rules::to_json(&UserData::default(), &Default::default());
            bundle.set("user", personal);
            bundle
        };
        for (field, invalid) in [
            ("created_at", Json::Bool(false)),
            ("created_at", "12".into()),
            ("created_at", Json::Num(-1.0)),
            ("created_at", Json::Num(1.5)),
            ("title", Json::Bool(false)),
            ("release_group", Json::Bool(false)),
            ("spelling", Json::Unsigned(23)),
            ("filed_as", Json::Arr(Vec::new())),
        ] {
            if field != "created_at" && row.get(field).is_none() {
                continue;
            }
            let mut malformed = row.clone();
            malformed.set(field, invalid);
            let personal = document(malformed);
            let before = personal.to_string_pretty();
            std::fs::write(fixture.path(), &before).unwrap();
            assert!(load(&fixture.path()).is_err(), "{table}.{field}: {before}");
            assert!(
                crate::portable_rules::parse(&bundle(personal)).is_err(),
                "{before}"
            );
            assert_eq!(std::fs::read(fixture.path()).unwrap(), before.as_bytes());
        }
        for date in [
            None,
            Some(Json::Null),
            Some(0u64.into()),
            Some(12u64.into()),
        ] {
            let mut legacy = row.clone();
            let expected = date.as_ref().and_then(Json::as_u64).unwrap_or(0);
            if let Some(date) = date {
                legacy.set("created_at", date);
            }
            let (loaded, _) = crate::portable_rules::parse(&bundle(document(legacy))).unwrap();
            let actual = if table == "set_aside" {
                loaded.set_aside[0].created_at
            } else {
                loaded.same_artist[0].created_at
            };
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn duplicated_artist_filing_keys_do_not_join_two_destinations_after_load() {
    let mut data = UserData::default();
    for (owner, spelling, filed_as) in [
        (LOCAL_USER, "O. Osbourne", "Ozzy Osbourne"),
        (LOCAL_USER, "o osbourne", "Another Artist"),
        ("other-listener", "O. Osbourne", "Private Artist"),
    ] {
        data.same_artist.push(SameArtist {
            owner: owner.into(),
            spelling: spelling.into(),
            filed_as: filed_as.into(),
            created_at: 1,
        });
    }
    let loaded = from_json(&to_json(&data)).unwrap();
    assert_eq!(loaded.same_artist.len(), 2);
    assert_eq!(loaded.same_artist[0].spelling, "o osbourne");
    assert_eq!(loaded.same_artist[0].filed_as, "ozzy osbourne");
    assert_eq!(loaded.same_artist[1].owner, "other-listener");
    assert_eq!(loaded.same_artist[1].filed_as, "private artist");
}

#[test]
fn a_set_aside_row_without_an_identifier_is_not_read_back() {
    // The title alone cannot say which record was meant, and a wish list
    // quietly shortened by one is worse than one item too long.
    let text = format!(
        r#"{{"format_version":{USER_FORMAT_VERSION},"annotations":[],"plays":[],
             "counts":[],"collections":[],
             "set_aside":[{{"title":"No identifier"}},
                          {{"release_group":"aa11","title":"Kept"}}]}}"#
    );
    let back = from_json(&crate::json::parse(&text).expect("valid JSON")).expect("user data");
    assert_eq!(back.set_aside.len(), 1);
    assert_eq!(back.set_aside[0].release_group, "aa11");
}

#[test]
fn externally_identified_graph_objects_have_stable_references() {
    let catalog = model::build(
        vec![model::tests::track(
            "/m/Band/Record/01.flac",
            &[
                ("title", "Song"),
                ("artist", "Band"),
                ("album", "Record"),
                ("musicbrainz_recordingid", "recording-id"),
                ("musicbrainz_workid", "work-id"),
                ("musicbrainz_releasegroupid", "group-id"),
            ],
            1,
        )],
        vec!["/m".into()],
        1,
        &[],
    );
    for (kind, id, key) in [
        (EntityKind::Recording, 0, "recording-id"),
        (EntityKind::Work, 0, "work-id"),
        (EntityKind::ReleaseGroup, 0, "group-id"),
    ] {
        let reference = EntityRef::of(&catalog, kind, id).expect("stable external identity");
        assert_eq!(reference.key, key);
        assert_eq!(reference.resolve(&catalog), Some(id));
        assert_eq!(
            EntityRef::parse_token(&reference.to_token()),
            Some(reference)
        );
    }
}

#[test]
fn a_local_recording_without_an_external_id_still_has_a_stable_reference() {
    let catalog = library(&["/m/album/01.flac"]);
    let reference = EntityRef::of(&catalog, EntityKind::Recording, 0)
        .expect("the track path is a stable local fallback");
    assert_eq!(reference.key, "local:/m/album/01.flac");
    assert_eq!(reference.resolve(&catalog), Some(0));
}

#[test]
fn a_relation_annotation_survives_export_import_and_merge() {
    let relation = crate::graph::RelationRef {
        source: EntityRef::new(EntityKind::Artist, "miles davis"),
        kind: "credit:trumpet".into(),
        target: EntityRef::new(EntityKind::Recording, "recording-id"),
        provenance: "musicbrainz".into(),
        source_id: Some("relationship-id".into()),
    };
    let mut data = UserData::default();
    let annotation = data.relation_entry(LOCAL_USER, &relation, 10);
    annotation.note = Some("The liner notes disagree".into());
    annotation.tags.insert("check booklet".into());
    annotation.updated_at = 20;

    let document = to_json(&data).to_string_pretty();
    let back = from_json(&crate::json::parse(&document).expect("valid JSON"))
        .expect("relation annotation");
    assert_eq!(back.relation_annotations, data.relation_annotations);

    let mut older = UserData::default();
    older.relation_entry(LOCAL_USER, &relation, 1).note = Some("old".into());
    let report = merge(&mut older, back);
    assert_eq!(report.updated, 1);
    assert_eq!(
        older.relation_annotations[0].note.as_deref(),
        Some("The liner notes disagree")
    );
}

#[test]
fn version_one_user_data_migrates_with_no_invented_relation_annotations() {
    let old = crate::json::parse(
        r#"{"format_version":1,"annotations":[],"plays":[],"counts":[],
            "collections":[],"set_aside":[],"same_artist":[]}"#,
    )
    .expect("old user document");
    let migrated = from_json(&old).expect("version one remains readable");
    assert!(migrated.relation_annotations.is_empty());
    assert_eq!(
        to_json(&migrated).field_u32("format_version"),
        Some(USER_FORMAT_VERSION)
    );
}

#[test]
fn credit_annotations_keep_exact_owner_precedence_and_only_unique_identity_aliases() {
    let files = ["/music/edition-a/01.flac", "/music/edition-b/01.flac"]
        .map(|path| {
            let mut tags = crate::tags::RawTags::default();
            for (key, value) in [
                ("artist", "Known Writer"),
                ("musicbrainz_artistid", "writer-id"),
                ("title", "One Recording"),
                ("musicbrainz_recordingid", "recording-id"),
            ] {
                tags.insert(key, value);
            }
            model::ScannedFile {
                path: path.into(),
                size: 1,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .to_vec();
    let catalog = model::build(files, vec!["/music".into()], 1, &[]);
    let named = crate::graph::RelationRef {
        source: EntityRef::new(EntityKind::Artist, "known writer"),
        kind: "credit:composer".into(),
        target: EntityRef::new(EntityKind::Recording, "recording-id"),
        provenance: "musicbrainz".into(),
        source_id: Some("same-credit".into()),
    };
    let mut exact = named.clone();
    exact.source = EntityRef::new(EntityKind::Artist, "mbid:writer-id");
    let mut data = UserData::default();
    data.relation_entry("other", &named, 1).note = Some("another owner's context".into());
    data.relation_entry(LOCAL_USER, &exact, 2).note = Some("original context".into());
    assert_eq!(
        data.find_relation_in(&catalog, LOCAL_USER, &named)
            .unwrap()
            .note
            .as_deref(),
        Some("original context")
    );
    assert_eq!(
        data.find_relation_in(&catalog, "other", &exact)
            .unwrap()
            .note
            .as_deref(),
        Some("another owner's context")
    );
    assert!(data.find_relation_in(&catalog, "absent", &named).is_none());
    let edited = data
        .relation_entry_in(&catalog, LOCAL_USER, &named, 3)
        .unwrap();
    edited.note = Some("edited context".into());
    assert_eq!(edited.created_at, 2);
    assert_eq!(edited.relation, exact);
    assert_eq!(data.relation_annotations.len(), 2);
    assert!(
        data.remove_relation_in(&catalog, LOCAL_USER, &named)
            .unwrap()
    );
    assert_eq!(data.relation_annotations.len(), 1);
    assert_eq!(data.relation_annotations[0].owner, "other");

    // New local credit notes retain the known external artist identity.
    data.relation_entry_in(&catalog, LOCAL_USER, &named, 4)
        .unwrap()
        .note = Some("portable credit context".into());
    assert_eq!(
        data.find_relation(LOCAL_USER, &exact).unwrap().created_at,
        4
    );
    let source_only = model::Catalog::default();
    assert_eq!(
        data.find_relation_in(&source_only, LOCAL_USER, &exact)
            .unwrap()
            .note
            .as_deref(),
        Some("portable credit context")
    );
    let mut namesake = catalog.clone();
    namesake.artists[0].mbid = Some("different-writer-id".into());
    assert!(
        data.find_relation_in(&namesake, LOCAL_USER, &named)
            .is_none()
    );

    // Legacy named notes work when the current catalog proves the equivalence.
    let mut legacy = UserData::default();
    legacy.relation_entry(LOCAL_USER, &named, 5).note = Some("legacy context".into());
    assert_eq!(
        legacy
            .find_relation_in(&catalog, LOCAL_USER, &exact)
            .unwrap()
            .note
            .as_deref(),
        Some("legacy context")
    );
    legacy
        .relation_entry_in(&catalog, LOCAL_USER, &exact, 6)
        .unwrap()
        .tags
        .insert("booklet".into());
    assert_eq!(legacy.relation_annotations.len(), 1);
    assert_eq!(legacy.relation_annotations[0].relation, named);
    assert!(
        legacy
            .find_relation_in(&source_only, LOCAL_USER, &exact)
            .is_none(),
        "a missing historical ID is not invented"
    );

    legacy.relation_entry(LOCAL_USER, &exact, 6).note = Some("separate exact context".into());
    assert_eq!(
        legacy
            .find_relation_in(&catalog, LOCAL_USER, &named)
            .unwrap()
            .note
            .as_deref(),
        Some("legacy context")
    );
    assert_eq!(
        legacy
            .find_relation_in(&catalog, LOCAL_USER, &exact)
            .unwrap()
            .note
            .as_deref(),
        Some("separate exact context")
    );
    legacy
        .relation_entry_in(&catalog, LOCAL_USER, &named, 7)
        .unwrap()
        .tags
        .insert("exact only".into());
    assert_eq!(legacy.relation_annotations.len(), 2);
    assert!(
        !legacy
            .find_relation(LOCAL_USER, &exact)
            .unwrap()
            .tags
            .contains("exact only")
    );
    let mut unidentified = catalog.clone();
    unidentified.artists[0].mbid = None;
    let mut local_only = UserData::default();
    assert_eq!(
        local_only
            .relation_entry_in(&unidentified, LOCAL_USER, &named, 7)
            .unwrap()
            .relation,
        named
    );

    let held = crate::sources::Sources {
        records: vec![crate::sources::SourceRecord {
            key: "/music/edition-a/01.flac".into(),
            source: "musicbrainz".into(),
            source_id: Some("recording-id".into()),
            fetched_at: 1,
            confidence: crate::sources::Confidence::Identified,
            facts: crate::sources::Facts::Track(crate::sources::TrackFacts {
                credits: vec![crate::sources::CreditLink {
                    relation_id: Some("same-credit".into()),
                    role_id: None,
                    role: "composer".into(),
                    direction: None,
                    artist_mbid: "writer-id".into(),
                    artist_name: "Known Writer".into(),
                    credited_as: None,
                    attributes: Vec::new(),
                    began: None,
                    ended: None,
                    over: None,
                    order: None,
                }],
                ..Default::default()
            }),
        }],
        ..Default::default()
    };
    let mut diagnostic = UserData::default();
    diagnostic.relation_entry(LOCAL_USER, &exact, 8).note = Some("still attached".into());
    assert!(crate::doctor::orphaned_relation_annotations(&catalog, &held, &diagnostic).is_empty());
    let mut absent = exact.clone();
    absent.source_id = Some("absent-credit".into());
    diagnostic.relation_entry(LOCAL_USER, &absent, 8).note = Some("genuinely absent".into());
    let mut non_credit = exact.clone();
    non_credit.kind = "membership".into();
    diagnostic.relation_entry(LOCAL_USER, &non_credit, 8).note = Some("unrelated kind".into());
    assert_eq!(
        crate::doctor::orphaned_relation_annotations(&catalog, &held, &diagnostic).len(),
        2
    );
    let mut legacy_diagnostic = UserData::default();
    legacy_diagnostic.relation_entry(LOCAL_USER, &named, 8).note =
        Some("historical named artist".into());
    assert!(
        crate::doctor::orphaned_relation_annotations(&catalog, &held, &legacy_diagnostic)
            .is_empty()
    );
    assert_eq!(
        crate::doctor::orphaned_relation_annotations(&unidentified, &held, &legacy_diagnostic)
            .len(),
        1,
        "an unknown old ID is not invented for diagnostics"
    );

    // Two historical contexts never merge, and an exact selection wins.
    for path in ["/music/edition-a/01.flac", "/music/edition-b/01.flac"] {
        let mut alias = exact.clone();
        alias.target = EntityRef::new(EntityKind::Recording, format!("local:{path}"));
        data.relation_entry("ambiguous", &alias, 7).note = Some(path.into());
    }
    let before = to_json(&data);
    assert!(
        data.find_relation_in(&catalog, "ambiguous", &exact)
            .is_none()
    );
    assert!(
        data.relation_entry_in(&catalog, "ambiguous", &exact, 8)
            .is_err()
    );
    assert!(
        data.remove_relation_in(&catalog, "ambiguous", &exact)
            .is_err()
    );
    assert_eq!(to_json(&data), before);
    let alias = data
        .relation_annotations
        .iter()
        .find(|row| row.owner == "ambiguous")
        .unwrap()
        .relation
        .clone();
    assert_eq!(
        data.find_relation_in(&catalog, "ambiguous", &alias)
            .unwrap()
            .relation,
        alias
    );
    assert!(
        data.remove_relation_in(&catalog, "ambiguous", &alias)
            .unwrap()
    );
    assert!(
        data.find_relation_in(&catalog, "ambiguous", &exact)
            .is_some()
    );

    for (field, value) in [
        ("provenance", "other-source"),
        ("kind", "credit:producer"),
        ("source_id", "different-credit"),
        ("artist", "different-writer-id"),
        ("target", "different-recording"),
    ] {
        let mut different = named.clone();
        match field {
            "provenance" => different.provenance = value.into(),
            "kind" => different.kind = value.into(),
            "source_id" => different.source_id = Some(value.into()),
            "artist" => {
                different.source = EntityRef::new(EntityKind::Artist, format!("mbid:{value}"))
            }
            "target" => different.target = EntityRef::new(EntityKind::Recording, value),
            _ => unreachable!(),
        }
        assert!(
            data.find_relation_in(&catalog, LOCAL_USER, &different)
                .is_none(),
            "{field} is part of the exact claim"
        );
    }
    let mut unrelated = named.clone();
    unrelated.kind = "membership".into();
    let mut unrelated_id = unrelated.clone();
    unrelated_id.source = exact.source.clone();
    data.relation_entry(LOCAL_USER, &unrelated_id, 9).note =
        Some("exact unrelated relationship".into());
    assert!(
        data.find_relation_in(&catalog, LOCAL_USER, &unrelated)
            .is_none()
    );
    assert!(
        !data
            .remove_relation_in(&catalog, LOCAL_USER, &unrelated)
            .unwrap()
    );
}

#[test]
fn malformed_annotation_references_refuse_the_document_without_dropping_rows() {
    use super::test_support::{TemporaryUser, owner_scoped_rows};
    use crate::json::Json;

    let fixture = TemporaryUser::new();
    for (table, row) in owner_scoped_rows().into_iter().take(2) {
        let fields: &[(&str, &str)] = if table == "annotations" {
            &[("target", r#""unknown:example""#)]
        } else {
            &[
                ("source", r#""unknown:example""#),
                ("target", r#""unknown:ensemble""#),
                ("relation", "false"),
                ("provenance", "false"),
            ]
        };
        for (field, invalid) in fields {
            for value in [None, Some("null"), Some(*invalid)] {
                let mut candidate = row.clone();
                if let Some(value) = value {
                    candidate.set(field, crate::json::parse(value).unwrap());
                } else if let Json::Obj(ref mut values) = candidate {
                    values.remove(*field);
                }
                let mut document = Json::obj();
                document.set("format_version", USER_FORMAT_VERSION.into());
                document.set(table, Json::Arr(vec![row.clone(), candidate]));
                let before = document.to_string_pretty();
                std::fs::write(fixture.path(), &before).unwrap();
                assert!(from_json(&document).is_err(), "{table}.{field}: {before}");
                assert!(load(&fixture.path()).is_err(), "{table}.{field}: {before}");
                assert_eq!(std::fs::read(fixture.path()).unwrap(), before.as_bytes());
            }
        }

        let mut document = Json::obj();
        document.set("format_version", USER_FORMAT_VERSION.into());
        document.set(table, Json::Arr(vec![row]));
        let loaded = from_json(&document).unwrap();
        assert_eq!(
            to_json(&loaded).get(table).unwrap().as_arr().unwrap().len(),
            1
        );
    }
}

#[test]
fn m0_audit_malformed_annotation_fields_refuse_lossy_load_and_save() {
    use super::test_support::{TemporaryUser, owner_scoped_rows};
    use crate::json::Json;

    let mut failures = Vec::new();
    for version in 1..=USER_FORMAT_VERSION {
        for (table, row) in owner_scoped_rows().into_iter().take(2) {
            let fields: &[(&str, &[&str])] = if table == "annotations" {
                &[
                    ("note", &["42", "false", "[]", "{}"]),
                    ("loved", &["42", "\"true\"", "[]", "{}"]),
                    (
                        "rating",
                        &["-1", "1.5", "4294967296", "\"4\"", "false", "[]", "{}"],
                    ),
                    (
                        "tags",
                        &["\"kept\"", "false", "{}", "[\"kept\",42]", "[null]"],
                    ),
                    (
                        "created_at",
                        &[
                            "-1",
                            "1.5",
                            "18446744073709551616",
                            "\"10\"",
                            "false",
                            "[]",
                            "{}",
                        ],
                    ),
                    (
                        "updated_at",
                        &[
                            "-1",
                            "1.5",
                            "18446744073709551616",
                            "\"20\"",
                            "false",
                            "[]",
                            "{}",
                        ],
                    ),
                ]
            } else {
                &[
                    ("note", &["42", "false", "[]", "{}"]),
                    ("source_id", &["42", "false", "[]", "{}"]),
                    (
                        "tags",
                        &["\"kept\"", "false", "{}", "[\"kept\",42]", "[null]"],
                    ),
                    (
                        "created_at",
                        &[
                            "-1",
                            "1.5",
                            "18446744073709551616",
                            "\"10\"",
                            "false",
                            "[]",
                            "{}",
                        ],
                    ),
                    (
                        "updated_at",
                        &[
                            "-1",
                            "1.5",
                            "18446744073709551616",
                            "\"20\"",
                            "false",
                            "[]",
                            "{}",
                        ],
                    ),
                ]
            };
            for (field, invalid_values) in fields {
                for invalid in *invalid_values {
                    let fixture = TemporaryUser::new();
                    let mut candidate = row.clone();
                    candidate.set(field, crate::json::parse(invalid).unwrap());
                    let mut document = Json::obj();
                    document.set("format_version", version.into());
                    document.set(table, Json::Arr(vec![candidate]));
                    let bytes = document.to_string_pretty();
                    std::fs::write(fixture.path(), &bytes).unwrap();
                    let outcome = load(&fixture.path())
                        .and_then(|loaded| save(&loaded.unwrap(), &fixture.path()));
                    if outcome.is_ok() || std::fs::read(fixture.path()).unwrap() != bytes.as_bytes()
                    {
                        failures.push(format!(
                            "v{version} {table}.{field}={invalid}: lossy rewrite accepted"
                        ));
                    }
                }
            }
            // Legacy absent/null defaults, ordinary text, and old rating
            // clamping remain compatible; unknown additions are not ours to interpret.
            for nulls in [false, true] {
                let mut candidate = row.clone();
                if nulls {
                    for (field, _) in fields {
                        candidate.set(field, Json::Null);
                    }
                }
                candidate.set("future_annotation_field", Json::obj());
                let mut document = Json::obj();
                document.set("format_version", version.into());
                document.set(table, Json::Arr(vec![candidate]));
                let loaded = from_json(&document).unwrap();
                assert_eq!(
                    to_json(&from_json(&to_json(&loaded)).unwrap()),
                    to_json(&loaded)
                );
            }
            if table == "annotations" {
                for (rating, expected) in [(0u32, 1), (1, 1), (5, 5), (9, 5)] {
                    let mut candidate = row.clone();
                    candidate.set("rating", rating.into());
                    candidate.set("loved", Json::Bool(false));
                    candidate.set("created_at", 0u64.into());
                    candidate.set("updated_at", 0u64.into());
                    candidate.set("tags", Json::Arr(vec!["été 音楽".into(), "".into()]));
                    let mut document = Json::obj();
                    document.set("format_version", version.into());
                    document.set(table, Json::Arr(vec![candidate]));
                    let loaded = from_json(&document).unwrap();
                    assert_eq!(loaded.annotations[0].rating, Some(expected));
                    assert_eq!(loaded.annotations[0].note.as_deref(), Some("Private note"));
                    assert!(loaded.annotations[0].tags.contains("été 音楽"));
                    assert_eq!(
                        to_json(&from_json(&to_json(&loaded)).unwrap()),
                        to_json(&loaded)
                    );
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{}\n{}",
        failures.len(),
        failures.join("\n")
    );
}
