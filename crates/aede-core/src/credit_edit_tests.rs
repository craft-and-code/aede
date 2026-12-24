use super::*;
use crate::model::{AudioFile, Catalog, Recording, Track};

fn correction_fixture() -> (Catalog, String) {
    let catalog = Catalog {
        files: vec![AudioFile {
            path: "/music/track.flac".into(),
            ..Default::default()
        }],
        tracks: vec![Track {
            id: 0,
            recording_id: 0,
            file_id: 0,
            ..Default::default()
        }],
        recordings: vec![Recording {
            id: 0,
            track_ids: vec![0],
            ..Default::default()
        }],
        ..Default::default()
    };
    let scope = EntityRef::of(&catalog, EntityKind::Recording, 0)
        .unwrap()
        .to_token();
    (catalog, scope)
}

#[test]
fn adding_a_manual_credit_returns_the_selected_edge_when_an_import_reuses_its_id() {
    let (mut catalog, _) = correction_fixture();
    catalog.files.push(AudioFile {
        id: 1,
        path: "/music/z-remaster.flac".into(),
        ..Default::default()
    });
    catalog.tracks.push(Track {
        id: 1,
        file_id: 1,
        recording_id: 1,
        ..Default::default()
    });
    catalog.recordings.push(Recording {
        id: 1,
        track_ids: vec![1],
        ..Default::default()
    });
    let wanted = EntityRef::of(&catalog, EntityKind::Recording, 1).unwrap();
    let mut prior = sources::Sources::default();
    let _ = add(
        &catalog,
        &mut prior,
        &wanted.to_token(),
        "Producer",
        "",
        "producer",
        None,
    )
    .unwrap();
    let mut imported = prior.records.pop().unwrap();
    imported.key = catalog.files[0].path.clone();
    let mut held = sources::Sources {
        records: vec![imported],
        ..Default::default()
    };

    let added = add(
        &catalog,
        &mut held,
        &wanted.to_token(),
        "Producer",
        "",
        "producer",
        None,
    )
    .unwrap();
    let edges = graph::edges(&catalog, &held);
    assert_eq!(
        graph::select(&edges, &added).unwrap().reference.target,
        wanted
    );
    exclude(&catalog, &mut held, &added, true).unwrap();
    assert_eq!(
        graph::edges(&catalog, &held)
            .into_iter()
            .find(|edge| edge.excluded)
            .unwrap()
            .reference
            .target,
        wanted
    );
}

#[test]
fn adding_to_a_regrouped_edition_preserves_its_existing_manual_credits() {
    let (mut catalog, _) = correction_fixture();
    catalog.releases.push(crate::model::Release {
        id: 0,
        title: "Album".into(),
        folder: "/music/album/CD 1".into(),
        ..Default::default()
    });
    let old = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    let mut held = sources::Sources::default();
    add(
        &catalog,
        &mut held,
        &old.to_token(),
        "First Player",
        "",
        "producer",
        None,
    )
    .unwrap();

    catalog.releases[0].folder = "/music/album".into();
    let current = EntityRef::of(&catalog, EntityKind::Release, 0).unwrap();
    assert_eq!(old.resolve(&catalog), Some(0));
    let duplicate = add(
        &catalog,
        &mut held,
        &current.to_token(),
        "First Player",
        "",
        "producer",
        None,
    );
    assert!(duplicate.unwrap_err().contains("already present"));
    add(
        &catalog,
        &mut held,
        &current.to_token(),
        "Second Player",
        "",
        "producer",
        None,
    )
    .unwrap();
    let links = held.edition_credit_links_for(&catalog, &current);
    assert_eq!(links.len(), 2);
    for wanted in ["First Player", "Second Player"] {
        assert!(links.iter().any(|link| link.credit.artist_name == wanted));
    }
    let duplicate = add(
        &catalog,
        &mut held,
        &current.to_token(),
        "First Player",
        "",
        "producer",
        None,
    );
    assert!(duplicate.unwrap_err().contains("already present"));
    assert!(held.get(&old, MANUAL).is_some());
}

#[test]
fn symbolic_instruments_keep_distinct_credits_and_recognize_legacy_duplicates() {
    let (catalog, scope) = correction_fixture();
    let mut held = sources::Sources::default();
    add(
        &catalog,
        &mut held,
        &scope,
        "A Player",
        "",
        "performer",
        Some("+"),
    )
    .unwrap();
    let legacy_seed = RelationRef {
        source: EntityRef::new(EntityKind::Artist, "manual:a player"),
        target: EntityRef::parse_token(&scope).unwrap(),
        kind: "credit:performer".into(),
        provenance: MANUAL.into(),
        source_id: Some(String::new()),
    };
    let Facts::Track(facts) = &mut held.records[0].facts else {
        unreachable!();
    };
    facts.credits[0].relation_id = Some(format!("manual:{}", legacy_seed.id()));

    add(
        &catalog,
        &mut held,
        &scope,
        "A Player",
        "",
        "performer",
        Some("−"),
    )
    .unwrap();
    for instrument in ["+", "−"] {
        assert!(
            add(
                &catalog,
                &mut held,
                &scope,
                "a player",
                "",
                "performer",
                Some(instrument)
            )
            .unwrap_err()
            .contains("already present")
        );
    }
    let credits = held.credit_links(&catalog);
    assert_eq!(credits.len(), 2);
    assert_ne!(credits[0].credit.relation_id, credits[1].credit.relation_id);
}

#[test]
fn symbolic_artist_names_keep_distinct_credits_and_recognize_a_legacy_id() {
    let (mut catalog, scope) = correction_fixture();
    catalog.artists.push(crate::model::Artist {
        id: 0,
        key: "!!!".into(),
        name: "!!!".into(),
        ..Default::default()
    });
    for (instrument, repeated_instrument) in [(None, None), (Some("Guitar"), Some("guitar"))] {
        let mut held = sources::Sources::default();
        let first = add(
            &catalog,
            &mut held,
            &scope,
            "!!!",
            "",
            "performer",
            instrument,
        )
        .unwrap();
        let edges = graph::edges(&catalog, &held);
        let credited_artist = graph::select(&edges, &first).unwrap().reference.source;
        assert_eq!(credited_artist.resolve(&catalog), Some(0));
        let legacy_seed = RelationRef {
            source: EntityRef::new(EntityKind::Artist, "manual:"),
            target: EntityRef::parse_token(&scope).unwrap(),
            kind: "credit:performer".into(),
            provenance: MANUAL.into(),
            source_id: repeated_instrument.map(str::to_owned),
        };
        let Facts::Track(facts) = &mut held.records[0].facts else {
            unreachable!();
        };
        facts.credits[0].relation_id = Some(format!("manual:{}", legacy_seed.id()));

        let duplicate = add(
            &catalog,
            &mut held,
            &scope,
            " !!! ",
            "",
            "performer",
            repeated_instrument,
        );
        assert!(duplicate.unwrap_err().contains("already present"));
        let second = add(
            &catalog,
            &mut held,
            &scope,
            "???",
            "",
            "performer",
            instrument,
        )
        .unwrap();
        assert_ne!(first, second);
        let edges = graph::edges(&catalog, &held);
        assert_eq!(edges.len(), 2);
        let external = graph::select(&edges, &second).unwrap();
        assert_eq!(external.source_name, "???");
        assert_eq!(external.reference.source.resolve(&catalog), None);
        assert_eq!(external.reference.source.key, "manual:???");
        assert!(
            add(
                &catalog,
                &mut held,
                &scope,
                "???",
                "",
                "performer",
                instrument
            )
            .unwrap_err()
            .contains("already present")
        );
    }
}

#[test]
fn m1_strict_audit_manual_work_credits_do_not_create_new_realizations_after_rescan() {
    use crate::{model, query, user};

    let original_recording = "11111111-1111-4111-8111-111111111111";
    let replacement_recording = "22222222-2222-4222-8222-222222222222";
    let other_recording = "33333333-3333-4333-8333-333333333333";
    let work = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let replacement_work = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let parent_work = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
    let catalog = |first_recording: &str, first_work: &str, second_work: &str| {
        model::build(
            [
                ("/music/a.flac", first_recording, first_work),
                ("/music/b.flac", other_recording, second_work),
            ]
            .into_iter()
            .map(|(path, recording, work)| {
                model::tests::track(
                    path,
                    &[
                        ("artist", "Player"),
                        ("album", "Performances"),
                        ("title", path),
                        ("musicbrainz_recordingid", recording),
                        ("musicbrainz_workid", work),
                        (
                            "work",
                            if work == replacement_work {
                                "Another composition"
                            } else {
                                "Original composition"
                            },
                        ),
                    ],
                    1_000,
                )
            })
            .collect(),
            vec!["/music".into()],
            1,
            &[],
        )
    };
    for preceding_recording_credit in [false, true] {
        for changed_work in [false, true] {
            let original = catalog(original_recording, work, work);
            let mut held = sources::Sources::default();
            if preceding_recording_credit {
                add(
                    &original,
                    &mut held,
                    &format!("recording:{original_recording}"),
                    "Recording Engineer",
                    "",
                    "producer",
                    None,
                )
                .unwrap();
            }
            let id = add(
                &original,
                &mut held,
                &format!("work:{work}"),
                "Composition Author",
                "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
                "composer",
                None,
            )
            .unwrap();
            if let Facts::Track(facts) = &mut held.records[0].facts {
                facts.works[0].parents.push(sources::WorkParentLink {
                    mbid: parent_work.into(),
                    title: "Containing composition".into(),
                    ..Default::default()
                });
            }
            let held = sources::from_json(&sources::to_json(&held)).unwrap();
            let before = sources::to_json(&held).to_string_pretty();
            let rescanned = catalog(
                replacement_recording,
                if changed_work { replacement_work } else { work },
                work,
            );
            let host = EntityRef::new(EntityKind::Track, "/music/a.flac")
                .resolve(&rescanned)
                .unwrap();
            let other = EntityRef::new(EntityKind::Track, "/music/b.flac")
                .resolve(&rescanned)
                .unwrap();
            let data = user::UserData::default();
            let context =
                query::Context::new(&rescanned, &data, user::LOCAL_USER).with_sources(&held);
            let mut expected = if changed_work {
                vec![other]
            } else {
                vec![host, other]
            };
            expected.sort_unstable();
            assert_eq!(
                query::run(
                    &query::parse("composer:=\"Composition Author\"").unwrap(),
                    &context
                ),
                expected,
                "changed_work={changed_work}, preceding_recording_credit={preceding_recording_credit}"
            );
            assert_eq!(
                query::run(
                    &query::parse(&format!("work.mbid:={parent_work}")).unwrap(),
                    &context
                ),
                expected,
                "the independent work-to-parent claim keeps the child's true realizations"
            );
            if changed_work {
                assert!(
                    !held
                        .work_links(&rescanned)
                        .iter()
                        .any(|link| link.recording_id
                            == rescanned.track(host).unwrap().recording_id
                            && link.work.mbid == work),
                    "the credit's observation host cannot assert that the replacement performs its work"
                );
            }
            if preceding_recording_credit {
                assert!(
                    query::run(
                        &query::parse("producer:=\"Recording Engineer\"").unwrap(),
                        &context
                    )
                    .is_empty()
                );
            }
            let retained = graph::select(&graph::edges(&rescanned, &held), &id).unwrap();
            assert_eq!(
                retained.reference.target,
                EntityRef::new(EntityKind::Work, work)
            );
            assert!(
                graph::edges(&rescanned, &held)
                    .iter()
                    .any(|edge| edge.reference.kind == "part_of_work" && edge.trusted)
            );
            let mut excluded = held.clone();
            exclude(&rescanned, &mut excluded, &id, true).unwrap();
            let excluded_context =
                query::Context::new(&rescanned, &data, user::LOCAL_USER).with_sources(&excluded);
            assert!(
                query::run(
                    &query::parse("composer:=\"Composition Author\"").unwrap(),
                    &excluded_context
                )
                .is_empty()
            );
            assert!(
                excluded
                    .credit_links(&rescanned)
                    .iter()
                    .filter(|link| link.work.is_some())
                    .all(|link| link.excluded && link.applicable_recording_ids.is_empty())
            );
            exclude(&rescanned, &mut excluded, &id, false).unwrap();
            assert_eq!(sources::to_json(&excluded).to_string_pretty(), before);

            let without_performances =
                catalog(replacement_recording, replacement_work, replacement_work);
            let empty_context = query::Context::new(&without_performances, &data, user::LOCAL_USER)
                .with_sources(&held);
            for predicate in [
                "composer:=\"Composition Author\"".to_string(),
                format!("work.mbid:={parent_work}"),
            ] {
                assert!(query::run(&query::parse(&predicate).unwrap(), &empty_context).is_empty());
            }
            assert!(
                held.work_parent_links(&without_performances)[0]
                    .applicable_recording_ids
                    .is_empty()
            );
            let known_work = held.find_sourced_works(&without_performances, work);
            assert_eq!(known_work.len(), 1);
            assert!(known_work[0].links.is_empty());
            assert!(graph::select(&graph::edges(&without_performances, &held), &id).is_ok());

            // Unmarked legacy/imported manual snapshots still assert the
            // recording-to-work relationship they have always represented.
            let mut explicit = held.clone();
            if let Facts::Track(facts) = &mut explicit.records[0].facts {
                facts.works[0].credit_only = false;
            }
            let explicit = sources::from_json(&sources::to_json(&explicit)).unwrap();
            assert_eq!(explicit.work_links(&without_performances).len(), 1);
            assert_eq!(
                explicit.work_parent_links(&without_performances)[0]
                    .applicable_recording_ids
                    .as_ref(),
                [without_performances.track(host).unwrap().recording_id]
            );
            // The marker never removes a provider's conflicting evidence.
            let mut provider = held.clone();
            provider.records[0].source = sources::MUSICBRAINZ.into();
            provider.records[0].source_id = Some(original_recording.into());
            let observed = provider.work_links(&without_performances);
            assert_eq!(observed.len(), 1);
            assert!(!observed[0].trusted);
            assert_eq!(sources::to_json(&held).to_string_pretty(), before);
        }
    }
}

#[test]
fn m1_strict_audit_manual_work_credit_scope_refuses_unreadable_markers() {
    for marker in ["null", "0", "\"true\"", "[]", "{}"] {
        let document = crate::json::parse(&format!(
            r#"{{"format_version":2,"records":[{{"entity":"track:/music/a.flac","source":"manual","confidence":"identified","facts":{{"works":[{{"mbid":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa","credit_only":{marker}}}]}}}}]}}"#
        ))
        .unwrap();
        assert!(sources::from_json(&document).is_err(), "marker={marker}");
    }
}

#[test]
fn artist_identifiers_accept_artist_urls_without_accepting_other_entity_urls() {
    let (catalog, scope) = correction_fixture();
    let mut held = sources::Sources::default();
    let id = "92bb085a-2924-4479-b627-181a1835d2f5";
    add(
        &catalog,
        &mut held,
        &scope,
        "Musician",
        &format!(" https://musicbrainz.org/artist/{}/ ", id.to_uppercase()),
        "producer",
        None,
    )
    .unwrap();
    assert_eq!(held.credit_links(&catalog)[0].credit.artist_mbid, id);
    let before = held.clone();
    for invalid in [
        "R. Rhoads",
        "92bb085a",
        "https://musicbrainz.org/recording/92bb085a-2924-4479-b627-181a1835d2f5",
        "https://musicbrainz.org.evil/artist/92bb085a-2924-4479-b627-181a1835d2f5",
    ] {
        assert!(
            add(
                &catalog,
                &mut held,
                &scope,
                "Another musician",
                invalid,
                "producer",
                None
            )
            .is_err(),
            "{invalid}"
        );
        assert_eq!(held, before);
    }
}

#[test]
fn m1_audit_manual_work_uuid_selectors_keep_one_scope_and_refuse_case_only_duplicates() {
    let lower = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let upper = lower.to_ascii_uppercase();
    for legacy in [false, true] {
        let (mut catalog, _) = correction_fixture();
        catalog.works.push(crate::model::Work {
            title: "Example Work".into(),
            mbid: upper.clone(),
            recording_ids: vec![0],
            ..Default::default()
        });
        let mut held = sources::Sources::default();
        add(
            &catalog,
            &mut held,
            &format!("work:{upper}"),
            "Example Writer",
            "",
            "composer",
            None,
        )
        .unwrap();
        if legacy {
            let seed = RelationRef {
                source: EntityRef::new(EntityKind::Artist, "manual:example writer"),
                kind: "credit:composer".into(),
                target: EntityRef::new(EntityKind::Work, &upper),
                provenance: "manual".into(),
                source_id: None,
            };
            let Facts::Track(facts) = &mut held.records[0].facts else {
                panic!("track facts")
            };
            facts.works[0].credits[0].relation_id = Some(format!("manual:{}", seed.id()));
        }
        add(
            &catalog,
            &mut held,
            &format!("work:{lower}"),
            "Example Writer",
            "",
            "lyricist",
            None,
        )
        .expect("an equivalent declared work UUID must still resolve");
        let Facts::Track(facts) = &held.records[0].facts else {
            panic!("track facts")
        };
        assert_eq!(facts.works.len(), 1);
        catalog.works[0].mbid = lower.into();
        let before = sources::to_json(&held);
        let duplicate = add(
            &catalog,
            &mut held,
            &format!("work:{lower}"),
            "Example Writer",
            "",
            "composer",
            None,
        )
        .expect_err("a case-only work identity cannot duplicate a retained assertion");
        assert!(
            duplicate.contains("already present"),
            "legacy={legacy}: {duplicate}"
        );
        assert_eq!(sources::to_json(&held), before);
    }
}

#[test]
fn permanent_removal_erases_only_the_exact_manual_assertion_and_its_exclusion() {
    let (catalog, scope) = correction_fixture();
    let mut held = sources::Sources::default();
    let id = add(
        &catalog, &mut held, &scope, "Musician", "", "producer", None,
    )
    .unwrap();
    let kept = add(
        &catalog,
        &mut held,
        &scope,
        "Other musician",
        "",
        "instrument",
        Some("Guitar"),
    )
    .unwrap();
    // An imported claim can reuse a relation ID on a different musical scope.
    if let Facts::Track(facts) = &mut held.records[0].facts {
        facts.works.push(WorkLink {
            mbid: "22222222-2222-4222-8222-222222222222".into(),
            title: "Composition".into(),
            credits: vec![facts.credits[0].clone()],
            ..Default::default()
        });
    }
    let mut provider = held.records[0].clone();
    provider.source = "musicbrainz".into();
    held.records.push(provider.clone());
    let external = graph::edges(&catalog, &held)
        .into_iter()
        .find(|e| {
            e.reference.provenance == "musicbrainz" && e.reference.kind.starts_with("credit:")
        })
        .unwrap();
    assert!(remove(&catalog, &mut held, &external.reference.id()).is_err());
    exclude(&catalog, &mut held, &id, true).unwrap();
    remove(&catalog, &mut held, &id).unwrap();
    assert!(held.credit_exclusions.is_empty());
    assert!(exclude(&catalog, &mut held, &id, false).is_err());
    let edges = graph::edges(&catalog, &held);
    assert!(edges.iter().any(|e| e.reference.id() == kept));
    assert!(
        edges
            .iter()
            .any(|e| e.reference.provenance == "manual"
                && e.reference.target.kind == EntityKind::Work)
    );
    assert_eq!(held.records[1], provider);
    add(
        &catalog, &mut held, &scope, "Musician", "", "producer", None,
    )
    .unwrap();
}

#[test]
fn removing_the_last_manual_credit_releases_only_its_obsolete_scope() {
    let old = "11111111-1111-4111-8111-111111111111";
    let new = "22222222-2222-4222-8222-222222222222";
    for edition in [false, true] {
        let (mut catalog, _) = correction_fixture();
        catalog.recordings[0].mbid = Some(old.into());
        catalog.releases.push(crate::model::Release {
            id: 0,
            mbid: Some(old.into()),
            ..Default::default()
        });
        let kind = if edition {
            EntityKind::Release
        } else {
            EntityKind::Recording
        };
        let scope = EntityRef::of(&catalog, kind, 0).unwrap().to_token();
        let mut held = sources::Sources::default();
        let removed = add(
            &catalog,
            &mut held,
            &scope,
            "Old Musician",
            "",
            "producer",
            None,
        )
        .unwrap();
        if !edition && let Facts::Track(facts) = &mut held.records[0].facts {
            facts.works.push(WorkLink {
                mbid: "33333333-3333-4333-8333-333333333333".into(),
                title: "Retained composition".into(),
                credits: vec![facts.credits[0].clone()],
                ..Default::default()
            });
        }
        exclude(&catalog, &mut held, &removed, true).unwrap();
        remove(&catalog, &mut held, &removed).unwrap();
        let composition = held
            .work_links(&catalog)
            .into_iter()
            .map(|link| link.work)
            .collect::<Vec<_>>();
        catalog.recordings[0].mbid = Some(new.into());
        catalog.releases[0].mbid = Some(new.into());
        let scope = EntityRef::of(&catalog, kind, 0).unwrap().to_token();
        let added = add(
            &catalog,
            &mut held,
            &scope,
            "New Musician",
            "",
            "producer",
            None,
        )
        .expect("an empty old scope must not prevent a new correction");
        assert_ne!(added, removed);
        assert!(held.credit_exclusions.is_empty());
        assert_eq!(
            held.work_links(&catalog)
                .into_iter()
                .map(|link| link.work)
                .collect::<Vec<_>>(),
            composition
        );
        let edges = graph::edges(&catalog, &held);
        assert!(
            edges
                .iter()
                .any(|edge| edge.reference.id() == added && edge.trusted)
        );
        assert!(!edges.iter().any(|edge| edge.reference.id() == removed));
        let before = held.clone();
        catalog.recordings[0].mbid = Some(old.into());
        catalog.releases[0].mbid = Some(old.into());
        let scope = EntityRef::of(&catalog, kind, 0).unwrap().to_token();
        assert!(
            add(
                &catalog,
                &mut held,
                &scope,
                "Another Musician",
                "",
                "producer",
                None
            )
            .is_err()
        );
        assert_eq!(
            held, before,
            "a nonempty scope must still refuse retargeting"
        );
        assert_eq!(sources::from_json(&sources::to_json(&held)).unwrap(), held);
    }
}

#[test]
fn recording_uuid_casing_preserves_manual_credits_and_prevents_duplicate_additions() {
    let lower = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let upper = lower.to_ascii_uppercase();
    for legacy in [false, true] {
        let (mut catalog, _) = correction_fixture();
        catalog.recordings[0].mbid = Some(upper.clone());
        let scope = format!("recording:{lower}");
        let mut held = sources::Sources::default();
        add(
            &catalog, &mut held, &scope, "Producer", "", "producer", None,
        )
        .unwrap();
        if legacy {
            let seed = RelationRef {
                source: EntityRef::new(EntityKind::Artist, "manual:producer"),
                kind: "credit:producer".into(),
                target: EntityRef::new(EntityKind::Recording, upper.clone()),
                provenance: MANUAL.into(),
                source_id: None,
            };
            let Facts::Track(facts) = &mut held.records[0].facts else {
                panic!("manual track record");
            };
            facts.credits[0].relation_id = Some(format!("manual:{}", seed.id()));
        }
        let edge = graph::edges(&catalog, &held)
            .into_iter()
            .find(|edge| edge.reference.provenance == MANUAL)
            .unwrap();
        exclude(&catalog, &mut held, &edge.reference.id(), true).unwrap();

        catalog.recordings[0].mbid = Some(lower.into());
        assert!(held.credit_links(&catalog)[0].excluded);
        add(&catalog, &mut held, &scope, "Mixer", "", "mixer", None).unwrap();
        let duplicate = add(
            &catalog, &mut held, &scope, "Producer", "", "producer", None,
        );
        assert!(duplicate.unwrap_err().contains("already present"));
        let links = held.credit_links(&catalog);
        assert_eq!(links.len(), 2);
        assert!(
            links
                .iter()
                .any(|link| link.credit.role == "mixer" && link.trusted)
        );
        let producer = graph::edges(&catalog, &held)
            .into_iter()
            .find(|edge| edge.reference.kind == "credit:producer")
            .unwrap();
        exclude(&catalog, &mut held, &producer.reference.id(), false).unwrap();
        assert!(held.credit_links(&catalog).iter().all(|link| link.trusted));
    }
}

#[test]
fn removing_the_only_manual_work_credit_does_not_leave_an_empty_work_page() {
    let (mut catalog, _) = correction_fixture();
    let work = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    catalog.works.push(crate::model::Work {
        id: 0,
        mbid: work.into(),
        title: "Composition".into(),
        recording_ids: vec![0],
        ..Default::default()
    });
    let mut held = sources::Sources::default();
    let id = add(
        &catalog,
        &mut held,
        &format!("work:{work}"),
        "Composer",
        "",
        "composer",
        None,
    )
    .unwrap();
    catalog.works.clear();
    assert_eq!(held.find_sourced_works(&catalog, work).len(), 1);
    let mut with_parent = held.clone();
    let Facts::Track(facts) = &mut with_parent.records[0].facts else {
        panic!("manual track record");
    };
    facts.works[0].parents.push(sources::WorkParentLink {
        mbid: "22222222-2222-4222-8222-222222222222".into(),
        title: "Parent work".into(),
        ..Default::default()
    });
    remove(&catalog, &mut held, &id).unwrap();
    assert!(held.find_sourced_works(&catalog, work).is_empty());
    remove(&catalog, &mut with_parent, &id).unwrap();
    assert_eq!(with_parent.find_sourced_works(&catalog, work).len(), 1);
    assert_eq!(with_parent.work_parent_links(&catalog).len(), 1);
}

#[test]
fn edition_uuid_variants_require_a_single_local_edition() {
    let mbid = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let upper = mbid.to_ascii_uppercase();
    let mut catalog = Catalog {
        releases: vec![crate::model::Release {
            id: 0,
            title: "First edition".into(),
            folder: "/music/first".into(),
            mbid: Some(mbid.into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut held = sources::Sources::default();
    add(
        &catalog,
        &mut held,
        &format!("release:{upper}"),
        "Producer",
        "",
        "producer",
        None,
    )
    .unwrap();
    assert_eq!(held.edition_credit_links(&catalog)[0].release_id, 0);

    catalog.releases.push(crate::model::Release {
        id: 1,
        title: "Second edition".into(),
        folder: "/music/second".into(),
        mbid: Some(upper.clone()),
        ..Default::default()
    });
    let before = held.clone();
    for selector in [mbid, upper.as_str()] {
        let error = add(
            &catalog,
            &mut held,
            &format!("release:{selector}"),
            "Photographer",
            "",
            "photography",
            None,
        )
        .unwrap_err();
        assert!(error.contains("several local editions"), "{error}");
        assert_eq!(held, before);
    }
    let exact = EntityRef::of(&catalog, EntityKind::Release, 1).unwrap();
    add(
        &catalog,
        &mut held,
        &exact.to_token(),
        "Photographer",
        "",
        "photography",
        None,
    )
    .unwrap();
    let ids: std::collections::BTreeSet<_> = held
        .edition_credit_links(&catalog)
        .into_iter()
        .map(|link| link.release_id)
        .collect();
    assert_eq!(ids, std::collections::BTreeSet::from([0, 1]));
}

#[test]
fn edition_removal_preserves_its_other_credit_and_recording_credits() {
    let (mut catalog, recording) = correction_fixture();
    catalog.releases.push(crate::model::Release {
        id: 0,
        ..Default::default()
    });
    let edition = EntityRef::of(&catalog, EntityKind::Release, 0)
        .unwrap()
        .to_token();
    let mut held = sources::Sources::default();
    let track_credit = add(&catalog, &mut held, &recording, "Singer", "", "vocal", None).unwrap();
    let removed = add(
        &catalog, &mut held, &edition, "Producer", "", "producer", None,
    )
    .unwrap();
    let retained = add(
        &catalog,
        &mut held,
        &edition,
        "Photographer",
        "",
        "photography",
        None,
    )
    .unwrap();
    remove(&catalog, &mut held, &removed).unwrap();
    let edges = graph::edges(&catalog, &held);
    assert!(edges.iter().any(|edge| edge.reference.id() == track_credit));
    assert!(edges.iter().any(|edge| edge.reference.id() == retained));
    assert!(!edges.iter().any(|edge| edge.reference.id() == removed));
    assert_eq!(held.edition_credit_links(&catalog).len(), 1);
    assert_eq!(held.credit_links(&catalog).len(), 1);
}

#[test]
fn virtual_track_credits_keep_exact_members_and_refuse_duplicates_after_identification() {
    for sacd in [false, true] {
        let mut catalog = Catalog {
            files: vec![AudioFile {
                path: "/music/disc.iso".into(),
                ..Default::default()
            }],
            tracks: (0..2)
                .map(|id| Track {
                    id,
                    recording_id: id,
                    file_id: 0,
                    image_member: (!sacd).then(|| format!("audio/{id}.flac")),
                    sacd: sacd.then_some(crate::sacd::Selection {
                        area: 0,
                        track: id as u8,
                        first_frame: id * 750,
                        frames: 750,
                    }),
                    ..Default::default()
                })
                .collect(),
            recordings: (0..2)
                .map(|id| Recording {
                    id,
                    track_ids: vec![id],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let local = EntityRef::of(&catalog, EntityKind::Recording, 0)
            .unwrap()
            .to_token();
        let mut held = sources::Sources::default();
        add(
            &catalog,
            &mut held,
            &local,
            "Example Musician",
            "",
            "producer",
            None,
        )
        .unwrap();
        let links = held.credit_links(&catalog);
        assert_eq!(links.len(), 1, "virtual credit disappeared for SACD={sacd}");
        assert_eq!(links[0].recording_id, 0);
        if let Facts::Track(facts) = &mut held.records[0].facts {
            facts.works.push(WorkLink {
                mbid: "22222222-2222-4222-8222-222222222222".into(),
                title: "Composition".into(),
                ..Default::default()
            });
        }
        assert_eq!(held.work_links(&catalog)[0].recording_id, 0);
        catalog.recordings[0].mbid = Some("11111111-1111-4111-8111-111111111111".into());
        let identified = EntityRef::of(&catalog, EntityKind::Recording, 0)
            .unwrap()
            .to_token();
        let before = sources::to_json(&held).to_string_compact();
        assert!(
            add(
                &catalog,
                &mut held,
                &identified,
                "Example Musician",
                "",
                "producer",
                None
            )
            .unwrap_err()
            .contains("already present")
        );
        assert_eq!(sources::to_json(&held).to_string_compact(), before);
    }
}
