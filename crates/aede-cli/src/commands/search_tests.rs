use super::*;

mod fixtures {
    use super::*;
    use aede_core::model;
    use aede_core::sources::{
        Confidence, CreditLink, Facts, SourceRecord, TrackFacts, WorkLink, WorkParentLink,
    };
    use aede_core::user::EntityRef;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    pub(super) const CHILD: &str = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    pub(super) const PARENT: &str = "12345678-1234-4234-8234-123456789abc";
    pub(super) const PERSON: &str = "fedcba98-7654-4abc-8def-fedcba987654";
    pub(super) const TITLE: &str = "Containing Cycle";

    pub(super) fn credit(mbid: &str, name: &str) -> CreditLink {
        CreditLink {
            relation_id: None,
            role_id: None,
            role: "composer".into(),
            direction: None,
            artist_mbid: mbid.into(),
            artist_name: name.into(),
            credited_as: None,
            attributes: vec![],
            began: None,
            ended: None,
            over: None,
            order: None,
        }
    }

    pub(super) fn library(
        children: [&str; 2],
        parents: [&str; 2],
        people: [&str; 2],
    ) -> (Catalog, sources::Sources) {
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
                    title: format!("Track {id}"),
                    ..Default::default()
                })
                .collect(),
            recordings: (0..2)
                .map(|id| model::Recording {
                    id,
                    title: format!("Recording {id}"),
                    key: format!("recording {id}"),
                    mbid: Some(format!("00000000-0000-4000-8000-{id:012}")),
                    track_ids: vec![id],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let held = sources::Sources {
            records: catalog
                .tracks
                .iter()
                .enumerate()
                .map(|(index, track)| {
                    let id = catalog
                        .recording(track.recording_id)
                        .unwrap()
                        .mbid
                        .clone()
                        .unwrap();
                    SourceRecord {
                        key: EntityRef::of(&catalog, EntityKind::Track, track.id)
                            .unwrap()
                            .key,
                        source: sources::MUSICBRAINZ.into(),
                        source_id: Some(id.clone()),
                        fetched_at: index as u64 + 1,
                        confidence: Confidence::Identified,
                        facts: Facts::Track(TrackFacts {
                            recording: Some(id.clone()),
                            relationships_for: Some(id),
                            relationships_complete: true,
                            credits: vec![credit(people[index], "Example Writer")],
                            works: vec![WorkLink {
                                mbid: children[index].into(),
                                title: "Child Movement".into(),
                                parents: vec![WorkParentLink {
                                    mbid: parents[index].into(),
                                    title: TITLE.into(),
                                    ..Default::default()
                                }],
                                ..Default::default()
                            }],
                            ..Default::default()
                        }),
                    }
                })
                .collect(),
            ..Default::default()
        };
        (catalog, held)
    }

    pub(super) fn local_parent(catalog: &mut Catalog, id: &str) {
        catalog.works.push(model::Work {
            id: catalog.works.len() as Id,
            mbid: id.into(),
            title: TITLE.into(),
            key: "containing cycle".into(),
            ..Default::default()
        });
    }

    static NEXT: AtomicU64 = AtomicU64::new(0);
    pub(super) struct Scratch(pub PathBuf);
    impl Scratch {
        pub(super) fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "aede-search-m1-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[test]
fn source_continuations_keep_option_like_and_long_identifiers_literal() {
    use fixtures::CHILD;

    let person = format!("-writer-{}", "x".repeat(75));
    let parent = format!("-cycle-{}", "y".repeat(75));
    let (catalog, held) = fixtures::library([CHILD; 2], [&parent; 2], [&person; 2]);
    let scratch = fixtures::Scratch::new();
    aede_core::store::save_catalog_only(&catalog, &aede_core::store::catalog_path(&scratch.0))
        .unwrap();
    sources::save(&held, &sources::sources_path(&scratch.0)).unwrap();
    let output = scratch.0.join("result.json");
    for (query, command, id) in [
        ("Example Writer", "artist", person),
        (fixtures::TITLE, "work", parent),
    ] {
        let args = Args::parse([
            "search".into(),
            query.into(),
            "--json".into(),
            format!("--data={}", scratch.0.display()),
            format!("--output={}", output.display()),
        ]);
        search(&args).unwrap();
        let result = aede_core::json::parse(&std::fs::read_to_string(&output).unwrap()).unwrap();
        let row = result
            .as_arr()
            .unwrap()
            .iter()
            .find(|row| row.field_str("musicbrainz_id").as_deref() == Some(id.as_str()))
            .unwrap();
        assert_eq!(
            row.field_str("open").unwrap(),
            format!("aede {command} -- '{id}'")
        );
    }
}

#[test]
fn local_track_search_exports_do_not_depend_on_the_external_source_store() {
    use fixtures::{CHILD, PARENT, PERSON};

    let scratch = fixtures::Scratch::new();
    let (catalog, _) = fixtures::library([CHILD; 2], [PARENT; 2], [PERSON; 2]);
    aede_core::store::save_catalog_only(&catalog, &aede_core::store::catalog_path(&scratch.0))
        .unwrap();
    let stored_sources = sources::sources_path(&scratch.0);
    let unreadable = b"{broken";
    std::fs::write(&stored_sources, unreadable).unwrap();
    for (format, expected) in [("--csv", "Track 0"), ("--m3u", "/music/0.flac")] {
        let output = scratch.0.join("selection.txt");
        let args = Args::parse([
            "search".into(),
            "Track 0".into(),
            format.into(),
            format!("--data={}", scratch.0.display()),
            format!("--output={}", output.display()),
        ]);
        search(&args).unwrap();
        let result = std::fs::read_to_string(output).unwrap();
        assert!(result.contains(expected), "{result}");
        assert!(!result.contains("/music/1.flac"), "{result}");
        assert_eq!(std::fs::read(&stored_sources).unwrap(), unreadable);
    }
}

#[test]
fn prose_search_matches_punctuation_literally_in_comments_notes_and_lyrics() {
    use aede_core::user::{self, EntityRef, UserData};
    use fixtures::{CHILD, PARENT, PERSON};

    let scratch = fixtures::Scratch::new();
    let (mut catalog, _) = fixtures::library([CHILD; 2], [PARENT; 2], [PERSON; 2]);
    catalog.files[0].tags.insert(
        "comment".into(),
        vec![
            "First pressing".into(),
            "Éclat !!! en studio".into(),
            "Autre éclat !!!".into(),
        ],
    );
    catalog.files[0]
        .tags
        .insert("lyrics".into(), vec!["[00:01]Un éclat !!!".into()]);
    catalog.files[1]
        .tags
        .insert("lyrics".into(), vec!["A line without punctuation".into()]);
    let mut data = UserData::default();
    let first = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let second = EntityRef::of(&catalog, EntityKind::Track, 1).unwrap();
    data.entry(user::LOCAL_USER, &first, 1).note = Some("Un autre éclat !!!".into());
    data.entry(user::LOCAL_USER, &second, 1).note = Some("Ordinary note".into());
    data.entry("another-owner", &second, 1).note = Some("Private !!! and ???".into());
    aede_core::store::save(&catalog, &aede_core::store::catalog_path(&scratch.0)).unwrap();
    let user_path = user::user_path(&scratch.0);
    user::save(&data, &user_path).unwrap();
    let original = std::fs::read(&user_path).unwrap();

    let expected = [
        ("comment", "Éclat !!! en studio"),
        ("lyrics", "Un éclat !!!"),
        ("note", "Un autre éclat !!!"),
    ];
    for (case, (query, hits)) in [
        ("!!!", expected.as_slice()),
        ("???", &[]),
        ("ECLAT", &expected),
    ]
    .into_iter()
    .enumerate()
    {
        let output = scratch.0.join(format!("search-{case}.json"));
        let args = Args::parse([
            "search".into(),
            query.into(),
            format!("--data={}", scratch.0.display()),
            "--comments".into(),
            "--lyrics".into(),
            "--notes".into(),
            "--json".into(),
            format!("--output={}", output.display()),
        ]);
        search(&args).unwrap();
        let value = aede_core::json::parse(&std::fs::read_to_string(output).unwrap()).unwrap();
        let rows = value.as_arr().unwrap();
        assert_eq!(rows.len(), hits.len(), "query: {query}");
        for (row, &(origin, context)) in rows.iter().zip(hits) {
            assert_eq!(row.field_str("found_in").as_deref(), Some(origin));
            assert_eq!(row.field_str("context").as_deref(), Some(context));
            assert_eq!(row.field_str("name").as_deref(), Some("Track 0"));
        }
    }
    assert_eq!(std::fs::read(user_path).unwrap(), original);
}

#[test]
fn punctuation_search_finds_only_parent_works_with_literal_title_matches() {
    use aede_core::sources::Facts;
    use fixtures::{CHILD, PARENT, PERSON};

    let second = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
    let (catalog, mut held) = fixtures::library([CHILD; 2], [PARENT, second], [PERSON; 2]);
    for (record, title) in held.records.iter_mut().zip(["!!!", "Suite ???"]) {
        let Facts::Track(facts) = &mut record.facts else {
            unreachable!()
        };
        facts.works[0].parents[0].title = title.into();
    }
    for (query, expected) in [(" !!! ", PARENT), ("???", second), ("suite", second)] {
        let hits = sourced_parent_works(&catalog, &held, query);
        assert_eq!(hits.len(), 1, "query {query:?}");
        assert_eq!(hits[0].mbid, expected);
    }
    for query in ["???!!!", "   "] {
        assert!(sourced_parent_works(&catalog, &held, query).is_empty());
    }
}

#[test]
fn parent_work_title_search_counts_all_trusted_parts_of_the_matched_identity() {
    use aede_core::sources::Facts;
    use fixtures::{CHILD, PARENT, PERSON, TITLE};

    let other_child = "bbbbbbbb-1111-4111-8111-111111111111";
    let upper_parent = PARENT.to_ascii_uppercase();
    let (catalog, mut held) =
        fixtures::library([CHILD, other_child], [PARENT, &upper_parent], [PERSON; 2]);
    let alternate_title = "Cycle intégral";
    let Facts::Track(facts) = &mut held.records[1].facts else {
        unreachable!()
    };
    facts.works[0].parents[0].title = alternate_title.into();

    for query in [TITLE, alternate_title, PARENT] {
        let hits = sourced_parent_works(&catalog, &held, query);
        assert_eq!(hits.len(), 1, "query {query:?}");
        assert_eq!(
            hits[0].part_ids,
            BTreeSet::from([CHILD.to_owned(), other_child.to_owned()]),
            "query {query:?}"
        );
        if query != PARENT {
            assert_eq!(hits[0].title, query);
        }
    }
}

#[test]
fn m1_audit_sourced_parent_search_compares_lookup_group_and_part_uuid_keys() {
    use fixtures::{CHILD, PARENT, PERSON, TITLE};
    let child_upper = CHILD.to_ascii_uppercase();
    let parent_upper = PARENT.to_ascii_uppercase();
    for (parents, children, groups, parts) in [
        (
            [PARENT, parent_upper.as_str()],
            [CHILD, child_upper.as_str()],
            1,
            1,
        ),
        (
            [parent_upper.as_str(); 2],
            [CHILD, child_upper.as_str()],
            1,
            1,
        ),
        (
            ["opaque-parent", "OPAQUE-PARENT"],
            ["opaque-child", "OPAQUE-CHILD"],
            2,
            1,
        ),
        (["opaque-parent"; 2], ["opaque-child", "OPAQUE-CHILD"], 1, 2),
        ([PARENT; 2], ["opaque-child", "OPAQUE-CHILD"], 1, 2),
        (["opaque-parent"; 2], [CHILD, child_upper.as_str()], 1, 1),
    ] {
        let (catalog, held) = fixtures::library(children, parents, [PERSON; 2]);
        let hits = sourced_parent_works(&catalog, &held, TITLE);
        assert_eq!(hits.len(), groups);
        assert!(hits.iter().all(|hit| hit.part_ids.len() == parts));
        assert!(
            hits.iter().all(|hit| parents.contains(&hit.mbid.as_str())),
            "rendered IDs keep a supplied spelling"
        );
    }
    let (catalog, held) = fixtures::library([CHILD, &child_upper], [&parent_upper; 2], [PERSON; 2]);
    for query in [PARENT, parent_upper.as_str()] {
        let hits = sourced_parent_works(&catalog, &held, query);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].mbid, parent_upper);
        assert_eq!(hits[0].part_ids.len(), 1);
    }
    let (catalog, held) = fixtures::library([CHILD; 2], ["OPAQUE-PARENT"; 2], [PERSON; 2]);
    assert!(sourced_parent_works(&catalog, &held, "opaque-parent").is_empty());
    assert_eq!(
        sourced_parent_works(&catalog, &held, "OPAQUE-PARENT").len(),
        1
    );
}

#[test]
fn m1_audit_sourced_parent_search_omits_local_uuid_variants_and_ranks_exact_identity_first() {
    use aede_core::sources::{Facts, WorkParentLink};
    use fixtures::{CHILD, PARENT, PERSON, TITLE};
    let upper = PARENT.to_ascii_uppercase();
    let (mut catalog, held) = fixtures::library([CHILD; 2], [&upper; 2], [PERSON; 2]);
    fixtures::local_parent(&mut catalog, PARENT);
    assert!(sourced_parent_works(&catalog, &held, TITLE).is_empty());
    let (mut opaque, held_opaque) =
        fixtures::library([CHILD; 2], ["OPAQUE-PARENT"; 2], [PERSON; 2]);
    fixtures::local_parent(&mut opaque, "opaque-parent");
    assert_eq!(sourced_parent_works(&opaque, &held_opaque, TITLE).len(), 1);
    fixtures::local_parent(&mut opaque, "OPAQUE-PARENT");
    assert!(sourced_parent_works(&opaque, &held_opaque, TITLE).is_empty());
    let (catalog, mut held) = fixtures::library([CHILD; 2], [&upper; 2], [PERSON; 2]);
    let Facts::Track(facts) = &mut held.records[0].facts else {
        unreachable!()
    };
    facts.works[0].parents.push(WorkParentLink {
        mbid: "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee".into(),
        title: format!("A {PARENT}"),
        ..Default::default()
    });
    let hits = sourced_parent_works(&catalog, &held, PARENT);
    assert_eq!(hits.len(), 2);
    assert_eq!(
        hits[0].mbid, upper,
        "exact UUID identity ranks before a matching title"
    );
    let first = "aaaaaaaa-1111-4111-8111-111111111111";
    let second = "BBBBBBBB-2222-4222-8222-222222222222";
    let (catalog, held) = fixtures::library([CHILD; 2], [first, second], [PERSON; 2]);
    let hits = sourced_parent_works(&catalog, &held, TITLE);
    assert_eq!(
        hits[0].mbid, first,
        "equal titles retain UUID identity order independently of its spelling"
    );
}

#[test]
fn m1_audit_sourced_contributor_search_uses_uuid_identity_for_lookup_and_ranking() {
    use aede_core::sources::Facts;
    use fixtures::{CHILD, PARENT, PERSON};
    let upper = PERSON.to_ascii_uppercase();
    let first = "aaaaaaaa-1111-4111-8111-111111111111";
    let second = "BBBBBBBB-2222-4222-8222-222222222222";
    for (people, selectors, matched, extra_name, first_id) in [
        (
            [PERSON, upper.as_str()],
            vec![PERSON, upper.as_str()],
            true,
            true,
            None,
        ),
        (
            ["OPAQUE-PERSON"; 2],
            vec!["opaque-person"],
            false,
            true,
            None,
        ),
        (
            ["OPAQUE-PERSON"; 2],
            vec!["OPAQUE-PERSON"],
            true,
            true,
            None,
        ),
        (
            [first, second],
            vec!["Example Writer"],
            true,
            false,
            Some(first),
        ),
        (
            ["opaque-person", "OPAQUE-PERSON"],
            vec!["Example Writer"],
            true,
            false,
            Some("OPAQUE-PERSON"),
        ),
    ] {
        for query in selectors {
            let scratch = fixtures::Scratch::new();
            let (catalog, mut held) = fixtures::library([CHILD; 2], [PARENT; 2], people);
            let Facts::Track(facts) = &mut held.records[0].facts else {
                unreachable!()
            };
            if extra_name {
                facts.credits.push(fixtures::credit(
                    "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee",
                    &format!("A {query}"),
                ));
            }
            let catalog_path = aede_core::store::catalog_path(&scratch.0);
            let sources_path = sources::sources_path(&scratch.0);
            aede_core::store::save(&catalog, &catalog_path).unwrap();
            sources::save(&held, &sources_path).unwrap();
            let before = std::fs::read(&sources_path).unwrap();
            let output = scratch.0.join("result.json");
            let args = Args::parse([
                "search".into(),
                query.into(),
                format!("--data={}", scratch.0.display()),
                "--json".into(),
                format!("--output={}", output.display()),
            ]);
            search(&args).unwrap();
            let value = aede_core::json::parse(&std::fs::read_to_string(output).unwrap()).unwrap();
            let people_rows = value
                .as_arr()
                .unwrap()
                .iter()
                .filter(|row| row.field_str("found_in").as_deref() == Some("source_credit"))
                .collect::<Vec<_>>();
            assert_eq!(people_rows.len(), if matched { 2 } else { 1 });
            if matched {
                let rendered = people_rows[0].field_str("musicbrainz_id").unwrap();
                assert!(people.contains(&rendered.as_str()));
                if let Some(expected) = first_id {
                    assert_eq!(rendered, expected);
                }
                assert_eq!(
                    people_rows[0].field_str("name").as_deref(),
                    Some("Example Writer")
                );
            }
            assert_eq!(
                std::fs::read(sources_path).unwrap(),
                before,
                "search does not rewrite claims or reviews"
            );
        }
    }
}
