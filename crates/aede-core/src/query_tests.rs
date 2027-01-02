//! Tests for [`super`], split out of `query.rs`.
//!
//! Declared there with `#[path]`, so this is still that module's own
//! child and still reaches its private items through `use super::*`.
//! Only the length of a file changed.

use super::*;
use crate::model;
use crate::sources::{
    Confidence, CreditLink, Facts, LabelFacts, MUSICBRAINZ, SourceRecord, Sources, TrackFacts,
    WorkLink, WorkParentLink,
};
use crate::user::{EntityRef, LOCAL_USER, Play, UserData};

#[test]
fn closed_query_values_distinguish_known_and_unknown_symbol_names() {
    let catalog = model::build(
        vec![model::tests::track(
            "/music/01.flac",
            &[
                ("title", "One Song"),
                ("album", "Album"),
                ("genre", "??"),
                ("label", "??"),
            ],
            1_000,
        )],
        vec!["/music".into()],
        0,
        &[],
    );
    let data = UserData::default();
    let context = Context::new(&catalog, &data, LOCAL_USER);
    for field in ["genre", "label"] {
        for expression in [format!("{field}:?"), format!("{field}:=??")] {
            let query = parse(&expression).unwrap();
            assert!(unknown_values(&query, &context).is_empty(), "{expression}");
            assert_eq!(run(&query, &context), [0], "{expression}");
        }
        for (expression, value) in [(format!("-{field}:!"), "!"), (format!("{field}:=?"), "?")] {
            let query = parse(&expression).unwrap();
            assert_eq!(
                unknown_values(&query, &context),
                [(field.to_owned(), value.to_owned())],
                "{expression}"
            );
        }
    }
}

#[test]
fn symbol_only_text_filters_keep_their_literal_criterion() {
    let mut catalog = catalog();
    catalog.tracks[0].title = "??".into();
    catalog.tracks[1].title = "!".into();
    catalog.tracks[2].title = "Question?".into();
    let data = UserData::default();
    let context = Context::new(&catalog, &data, LOCAL_USER);
    for (expression, expected) in [
        ("title:?", &[0, 2][..]),
        ("*:\"?\"", &[0, 2][..]),
        ("title:=??", &[0][..]),
        ("title:=!", &[1][..]),
        ("title:★", &[][..]),
        ("title:\" \"", &[][..]),
        ("NOT title:?", &[1][..]),
        ("title:question", &[2][..]),
        ("\"\"", &[0, 1, 2][..]),
    ] {
        assert_eq!(
            run(&parse(expression).unwrap(), &context).as_slice(),
            expected,
            "{expression}"
        );
    }
}

#[test]
fn quoted_free_text_keeps_keywords_and_punctuation_literal() {
    let mut catalog = catalog();
    for (track, title) in catalog
        .tracks
        .iter_mut()
        .zip(["OR (live)", "Love AND", "title:Solo"])
    {
        track.title = title.into();
    }
    let data = UserData::default();
    let context = Context::new(&catalog, &data, LOCAL_USER);
    for (expression, expected) in [
        (r#""OR""#, &[0][..]),
        (r#""AND" OR 'title:Solo'"#, &[1, 2][..]),
        (r#"title:live AND ("(" OR ")")"#, &[0][..]),
        (r#"NOT ("AND" OR "title:Solo")"#, &[0][..]),
        (r#"-"OR""#, &[1, 2][..]),
        (r#"title:"OR""#, &[0][..]),
    ] {
        let query = parse(expression).unwrap();
        assert_eq!(run(&query, &context).as_slice(), expected, "{expression}");
    }
}

#[test]
fn apostrophes_inside_unquoted_names_are_literal() {
    let mut catalog = catalog();
    for (track, title) in catalog
        .tracks
        .iter_mut()
        .zip(["O'Connor", "Rock'n'Roll", "RocknRoll"])
    {
        track.title = title.into();
    }
    let data = UserData::default();
    for (expression, expected) in [
        ("O'Connor", "O'Connor"),
        ("title:=O'Connor", "O'Connor"),
        ("title:=Rock'n'Roll", "Rock'n'Roll"),
        (r#"title:='Rock'"'"'n'"'"'Roll'"#, "Rock'n'Roll"),
    ] {
        assert_eq!(
            titles(expression, &catalog, &data),
            [expected],
            "{expression}"
        );
    }
    assert!(parse("title:'unclosed").is_err());
}

#[test]
fn note_queries_treat_blank_legacy_notes_as_absent_at_each_scope() {
    use crate::json::Json;

    let catalog = catalog();
    let release = catalog
        .release(catalog.tracks[0].release_id.unwrap())
        .unwrap();
    for (field, kind, id) in [
        ("note", EntityKind::Track, 0),
        ("album.note", EntityKind::Release, release.id),
        (
            "artist.note",
            EntityKind::Artist,
            release.album_artist_id.unwrap(),
        ),
    ] {
        for (text, present) in [("", false), (" \t\n ", false), ("A useful note\n", true)] {
            let mut annotation = Json::obj();
            annotation.set(
                "target",
                EntityRef::of(&catalog, kind, id).unwrap().to_token().into(),
            );
            annotation.set("rating", 4u32.into());
            annotation.set("note", text.into());
            let mut saved = crate::user::to_json(&UserData::default());
            saved.set("annotations", Json::Arr(vec![annotation]));
            let loaded = crate::user::from_json(&saved).unwrap();
            let context = Context::new(&catalog, &loaded, LOCAL_USER);
            let found = run(&parse(field).unwrap(), &context);
            assert_eq!(
                found,
                if present { vec![0] } else { vec![] },
                "{field}: {text:?}"
            );
            assert_eq!(
                run(&parse(&format!("NOT {field}")).unwrap(), &context).contains(&0),
                !present,
                "{field}: {text:?}"
            );
        }
    }
}

#[test]
fn exact_membership_needs_a_key_as_well_as_a_kind() {
    for kind in [EntityKind::Track, EntityKind::Release, EntityKind::Artist] {
        for key in ["", "  "] {
            let token = EntityRef::new(kind, key).to_token();
            let expression = format!("member:=\"{token}\"");
            assert!(parse(&expression).is_err(), "accepted {expression}");
        }
    }
}

#[test]
fn exact_membership_selects_an_entity_without_confusing_equal_display_names() {
    let catalog = catalog();
    let data = UserData::default();
    let context = Context::new(&catalog, &data, LOCAL_USER);
    for kind in [EntityKind::Track, EntityKind::Release, EntityKind::Artist] {
        let reference = EntityRef::of(&catalog, kind, 0).unwrap().to_token();
        let expression = format!("member:=\"{reference}\"");
        assert_eq!(run(&parse(&expression).unwrap(), &context), vec![0]);
        let (kind, key) = reference.split_once(':').unwrap();
        assert!(
            run(
                &parse(&format!("member:=\"{kind}:{}\"", key.to_uppercase())).unwrap(),
                &context
            )
            .is_empty()
        );

        assert!(!run(&parse(&format!("NOT ({expression})")).unwrap(), &context).contains(&0));
    }
}

#[test]
fn m1_audit_named_manual_contributors_participate_in_exact_artist_membership() {
    let mut catalog = catalog();
    let artist_id = catalog.artists.len() as Id;
    catalog.artists.push(model::Artist {
        id: artist_id,
        name: "Example Producer".into(),
        key: "example producer".into(),
        ..Default::default()
    });
    let mut sources = Sources::default();
    let scope = EntityRef::of(&catalog, EntityKind::Recording, 0)
        .unwrap()
        .to_token();
    let credit = crate::credit_edit::add(
        &catalog,
        &mut sources,
        &scope,
        "Example Producer",
        "",
        "producer",
        None,
    )
    .unwrap();
    let projected =
        crate::graph::select(&crate::graph::edges(&catalog, &sources), &credit).unwrap();
    assert_eq!(
        projected.reference.source.resolve(&catalog),
        Some(artist_id)
    );
    let token = EntityRef::of(&catalog, EntityKind::Artist, artist_id)
        .unwrap()
        .to_token();
    let data = UserData::default();
    let context = Context::new(&catalog, &data, LOCAL_USER).with_sources(&sources);
    assert_eq!(
        run(&parse("producer:=\"Example Producer\"").unwrap(), &context),
        [0]
    );
    assert_eq!(
        run(&parse(&format!("member:=\"{token}\"")).unwrap(), &context),
        [0]
    );
}

#[test]
fn m1_audit_performer_uuid_casing_cannot_invent_a_collaborator_or_guest() {
    let lower = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let upper = lower.to_ascii_uppercase();
    let original = model::build(
        vec![model::tests::track(
            "/music/example.flac",
            &[
                ("artist", "Example Player"),
                ("albumartist", "Example Player"),
                ("musicbrainz_artistid", &upper),
                ("musicbrainz_albumartistid", &upper),
                ("album", "Example Album"),
                ("title", "Example Song"),
            ],
            1_000,
        )],
        vec!["/music".into()],
        1,
        &[],
    );
    let mut original_sources = Sources::default();
    let scope = EntityRef::of(&original, EntityKind::Recording, 0)
        .unwrap()
        .to_token();
    crate::credit_edit::add(
        &original,
        &mut original_sources,
        &scope,
        "Example Player",
        lower,
        "performer",
        None,
    )
    .unwrap();
    let data = UserData::default();
    for (local, sourced, separate) in [(&*upper, lower, false), ("LEGACY-ID", "legacy-id", true)] {
        let mut catalog = original.clone();
        catalog.artists[0].mbid = Some(local.into());
        let mut sources = original_sources.clone();
        let Facts::Track(facts) = &mut sources.records[0].facts else {
            panic!("track facts")
        };
        facts.credits[0].artist_mbid = sourced.into();
        let context = Context::new(&catalog, &data, LOCAL_USER).with_sources(&sources);
        for field in ["with", "guest"] {
            let expression = format!("{field}.mbid:={sourced}");
            assert_eq!(
                run(&parse(&expression).unwrap(), &context),
                if separate { vec![0] } else { vec![] },
                "{expression}: local={local}"
            );
        }
    }
}

#[test]
fn m1_audit_mbid_predicates_fold_only_real_uuids_and_keep_opaque_identities_distinct() {
    let uuid = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let original = model::build(
        vec![model::tests::track(
            "/music/example.flac",
            &[
                ("artist", "Example Player"),
                ("composer", "Example Writer"),
                ("album", "Example Album"),
                ("title", "Example Song"),
                ("label", "Example Label"),
            ],
            1_000,
        )],
        vec!["/music".into()],
        1,
        &[],
    );
    let writer = original
        .artists
        .iter()
        .position(|artist| artist.name == "Example Writer")
        .unwrap();
    let data = UserData::default();
    for identifier in [uuid, "legacy-id"] {
        for sourced in [false, true] {
            let mut catalog = original.clone();
            let mut sources = Sources::default();
            if sourced {
                let scope = EntityRef::of(&catalog, EntityKind::Recording, 0)
                    .unwrap()
                    .to_token();
                crate::credit_edit::add(
                    &catalog,
                    &mut sources,
                    &scope,
                    "Example Writer",
                    uuid,
                    "composer",
                    None,
                )
                .unwrap();
                let Facts::Track(facts) = &mut sources.records[0].facts else {
                    panic!("track facts")
                };
                // Retained legacy evidence predates the UUID-only edit input.
                facts.credits[0].artist_mbid = identifier.into();
                sources.set(SourceRecord {
                    key: EntityRef::of(&catalog, EntityKind::Label, 0).unwrap().key,
                    source: MUSICBRAINZ.into(),
                    source_id: Some(identifier.into()),
                    fetched_at: 1,
                    confidence: Confidence::Identified,
                    facts: Facts::Label(LabelFacts::default()),
                });
            } else {
                catalog.artists[writer].mbid = Some(identifier.into());
                catalog.labels[0].mbid = Some(identifier.into());
            }
            let before = crate::sources::to_json(&sources);
            let context = Context::new(&catalog, &data, LOCAL_USER).with_sources(&sources);
            for wanted in [identifier.to_owned(), identifier.to_ascii_uppercase()] {
                let matching = identifier == uuid || identifier == wanted;
                for (field, vocabulary) in [("composer", "artist"), ("label", "label")] {
                    let expression = format!("{field}.mbid:={wanted}");
                    let query = parse(&expression).unwrap();
                    assert_eq!(
                        run(&query, &context),
                        if matching { vec![0] } else { vec![] },
                        "{expression}: sourced={sourced}"
                    );
                    assert_eq!(
                        unknown_values(&query, &context),
                        if matching {
                            vec![]
                        } else {
                            vec![(vocabulary.into(), wanted.clone())]
                        },
                        "vocabulary for {expression}: sourced={sourced}"
                    );
                }
            }
            assert_eq!(crate::sources::to_json(&sources), before);
        }
    }
}

#[test]
fn m1_audit_work_credit_and_parent_uuid_case_apply_to_every_exact_realization() {
    let child = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let parent = "12345678-1234-4234-8234-123456789abc";
    let writer = "fedcba98-7654-4abc-8def-fedcba987654";
    let upper = child.to_ascii_uppercase();
    let catalog = model::build(
        (0..2)
            .map(|id| {
                model::tests::track(
                    &format!("/music/{id}.flac"),
                    &[
                        ("artist", "Example Player"),
                        ("album", "Example Album"),
                        ("title", &format!("Performance {id}")),
                        (
                            "musicbrainz_recordingid",
                            &format!("00000000-0000-4000-8000-{id:012}"),
                        ),
                        ("musicbrainz_workid", &upper),
                        ("work", "Example Work"),
                    ],
                    1_000,
                )
            })
            .collect(),
        vec!["/music".into()],
        1,
        &[],
    );
    let held = Sources {
        records: vec![SourceRecord {
            key: "/music/0.flac".into(),
            source: "manual".into(),
            source_id: None,
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Track(TrackFacts {
                works: vec![WorkLink {
                    mbid: child.into(),
                    title: "Example Work".into(),
                    credits: vec![CreditLink {
                        relation_id: Some("explicit-work-composer".into()),
                        role_id: None,
                        role: "composer".into(),
                        direction: None,
                        artist_mbid: writer.into(),
                        artist_name: "Example Writer".into(),
                        credited_as: None,
                        attributes: vec![],
                        began: None,
                        ended: None,
                        over: None,
                        order: None,
                    }],
                    parents: vec![WorkParentLink {
                        mbid: parent.into(),
                        title: "Parent Programme".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }),
        }],
        ..Default::default()
    };
    let before = crate::sources::to_json(&held);
    let data = UserData::default();
    for split_cache in [false, true] {
        let mut selected = catalog.clone();
        if split_cache {
            let mut work = selected.works[0].clone();
            work.id = 1;
            work.mbid = child.into();
            work.recording_ids = vec![1];
            selected.works[0].recording_ids = vec![0];
            selected.recordings[1].work_ids = vec![1];
            selected.works.push(work);
        }
        let context = Context::new(&selected, &data, LOCAL_USER).with_sources(&held);
        for expression in [
            format!("composer.mbid:={writer}"),
            format!("work.mbid:={parent}"),
        ] {
            assert_eq!(
                run(&parse(&expression).unwrap(), &context),
                [0, 1],
                "split cache={split_cache}, {expression}"
            );
        }
        assert_eq!(
            held.credit_links(&selected)[0]
                .applicable_recording_ids
                .as_ref(),
            [0, 1]
        );
        assert_eq!(
            held.work_parent_links(&selected)[0]
                .applicable_recording_ids
                .as_ref(),
            [0, 1]
        );
        assert_eq!(crate::sources::to_json(&held), before);
        assert_eq!(selected.works[0].mbid, upper);
    }
}

#[test]
fn excluded_album_tracks_are_an_exact_owner_private_boolean_selection() {
    let catalog = catalog();
    let first = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let second = EntityRef::of(&catalog, EntityKind::Track, 1).unwrap();
    let mut data = UserData::default();
    data.entry(LOCAL_USER, &first, 0).album_hidden = true;
    data.entry("other", &second, 0).album_hidden = true;
    for (owner, hidden) in [(LOCAL_USER, vec![0]), ("other", vec![1]), ("new", vec![])] {
        let context = Context::new(&catalog, &data, owner);
        for expression in ["track.album_hidden", "track.album_hidden:true"] {
            assert_eq!(run(&parse(expression).unwrap(), &context), hidden);
        }
        let included: Vec<_> = catalog
            .tracks
            .iter()
            .map(|row| row.id)
            .filter(|id| !hidden.contains(id))
            .collect();
        assert_eq!(
            run(&parse("track.album_hidden:false").unwrap(), &context),
            included
        );
        assert_eq!(
            run(&parse("-track.album_hidden").unwrap(), &context),
            included
        );
    }
    assert!(parse("track.album_hidden:maybe").is_err());
    assert!(parse("album.album_hidden:true").is_err());
    assert!(parse("artist.album_hidden:true").is_err());
    let query = parse("track.album_hidden:true").unwrap();
    assert_eq!(rescoped(&query, Scope::Album), query);
    assert_eq!(rescoped(&query, Scope::Artist), query);
}

#[test]
fn attached_negations_keep_the_same_cursor_and_depth_as_separate_ones() {
    for (attached, expanded) in [
        ("-title:x title:y", "NOT title:x title:y"),
        ("---title:x OR title:y", "NOT NOT NOT title:x OR title:y"),
        ("-NOT title:x title:y", "NOT NOT title:x title:y"),
        ("-- title:x title:y", "NOT NOT title:x title:y"),
        (
            "-NOT (title:x OR title:y) title:z",
            "NOT NOT (title:x OR title:y) title:z",
        ),
    ] {
        assert_eq!(
            parse(attached).unwrap(),
            parse(expanded).unwrap(),
            "{attached}"
        );
    }
    assert!(parse(&format!("{}title:x", "-".repeat(128))).is_ok());
    assert!(parse(&format!("{}title:x", "-".repeat(129))).is_err());
}

#[test]
fn personal_queries_preserve_owner_scope_and_the_first_legacy_row() {
    let catalog = catalog();
    let target = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let mut data = UserData::default();
    data.entry("other", &target, 0).rating = Some(5);
    data.entry(LOCAL_USER, &target, 0).rating = Some(2);
    let mut duplicate = data.find(LOCAL_USER, &target).unwrap().clone();
    duplicate.rating = Some(5);
    data.annotations.push(duplicate);
    for (owner, count) in [("other", 9), (LOCAL_USER, 3), (LOCAL_USER, 9)] {
        data.counts.push(crate::user::PlayCount {
            owner: owner.into(),
            track: target.clone(),
            count,
            completed_count: 0,
            native_ms: None,
            native_count: None,
            last_played: 0,
        });
    }
    let local = Context::new(&catalog, &data, LOCAL_USER);
    let other = Context::new(&catalog, &data, "other");
    assert_eq!(run(&parse("rating:2 played:3").unwrap(), &local), [0]);
    assert!(run(&parse("rating:5 OR played:9").unwrap(), &local).is_empty());
    assert_eq!(run(&parse("rating:5 played:9").unwrap(), &other), [0]);
}

#[test]
fn reassigning_public_context_fields_keeps_queries_consistent() {
    let catalog = catalog();
    let mut uncredited = catalog.clone();
    uncredited.credits.clear();
    uncredited.genre_links.clear();
    let target = EntityRef::of(&catalog, EntityKind::Track, 0).unwrap();
    let mut data = UserData::default();
    data.entry(LOCAL_USER, &target, 0).rating = Some(2);
    data.entry("other", &target, 0).rating = Some(5);
    let mut replacement = UserData::default();
    replacement.entry(LOCAL_USER, &target, 0).rating = Some(4);
    let mut context = Context::new(&catalog, &data, LOCAL_USER);
    context.owner = "other";
    assert_eq!(run(&parse("rating:5").unwrap(), &context), [0]);
    context.owner = LOCAL_USER;
    context.data = &replacement;
    assert_eq!(run(&parse("rating:4").unwrap(), &context), [0]);
    context.catalog = &uncredited;
    assert!(run(&parse("artist:Deicide OR genre:Metal").unwrap(), &context).is_empty());
}

#[test]
fn boolean_operators_require_an_expression_on_both_sides() {
    for expression in [
        "AND title:Track",
        "title:Track AND",
        "title:Track AND AND title:Other",
        "title:Track AND OR title:Other",
        "NOT AND title:Track",
        "NOT OR title:Track",
        "(title:Track AND)",
        "(AND title:Track)",
        "NOT )",
        "-AND title:Track",
    ] {
        assert!(parse(expression).is_err(), "accepted {expression}");
    }
    assert!(parse("title:Track AND (artist:One OR artist:Two)").is_ok());
    assert!(parse("title:Track artist:One").is_ok());
}

#[test]
fn numeric_queries_refuse_nonfinite_negative_and_inverted_bounds() {
    for expression in [
        "rating:NaN",
        "duration:inf",
        "size:-1",
        "year:1999..1990",
        "duration:1:90",
        "duration:-1:20",
        "duration:1:NaN",
        "duration:1e308",
        "rating:..",
        "played:1e999",
    ] {
        assert!(parse(expression).is_err(), "accepted {expression}");
    }
    assert!(parse("duration:1:59.5").is_ok());
    assert!(parse("year:1990..").is_ok());
}

#[test]
fn deeply_nested_queries_are_refused_without_recursing_indefinitely() {
    let grouped = format!("{}title:Track{}", "(".repeat(256), ")".repeat(256));
    assert!(parse(&grouped).is_err());
    assert!(parse(&format!("{}title:Track", "NOT ".repeat(256))).is_err());
    assert!(parse("NOT (title:Track OR title:Other)").is_ok());
    let grouped = format!("{}title:Track{}", "(".repeat(128), ")".repeat(128));
    assert!(
        parse(&grouped).is_ok(),
        "the documented boundary is allowed"
    );
    assert!(parse(&format!("{}title:Track", "NOT ".repeat(128))).is_ok());
    assert!(parse(&format!("{}title:Track", "NOT ".repeat(129))).is_err());
}

fn catalog() -> Catalog {
    model::build(
        vec![
            model::tests::track(
                "/m/Deicide/Legion/01 Satan Spawn.flac",
                &[
                    ("title", "Satan Spawn"),
                    ("artist", "Deicide"),
                    ("albumartist", "Deicide"),
                    ("album", "Legion"),
                    ("date", "1992"),
                    ("genre", "Death Metal"),
                    ("label", "Roadrunner"),
                    ("comment", "vinyl rip"),
                ],
                200_000,
            ),
            model::tests::track(
                "/m/Ozzy/Blizzard/01 Crazy Train.flac",
                &[
                    ("title", "Crazy Train"),
                    ("artist", "Ozzy Osbourne"),
                    ("albumartist", "Ozzy Osbourne"),
                    ("album", "Blizzard of Ozz"),
                    ("date", "1980"),
                    ("genre", "Heavy Metal"),
                ],
                295_000,
            ),
            model::tests::track(
                "/m/Miles/Kind of Blue/01 So What.flac",
                &[
                    ("title", "So What"),
                    ("artist", "Miles Davis"),
                    ("albumartist", "Miles Davis"),
                    ("album", "Kind of Blue"),
                    ("date", "1959"),
                    ("genre", "Jazz"),
                ],
                545_000,
            ),
        ],
        vec!["/m".into()],
        0,
        &[],
    )
}

fn titles(expression: &str, catalog: &Catalog, data: &UserData) -> Vec<String> {
    let query = parse(expression).unwrap_or_else(|e| panic!("{expression}: {e}"));
    let context = Context::new(catalog, data, LOCAL_USER);
    run(&query, &context)
        .into_iter()
        .filter_map(|id| catalog.track(id))
        .map(|t| t.title.clone())
        .collect()
}

fn titles_with_sources(
    expression: &str,
    catalog: &Catalog,
    data: &UserData,
    sources: &Sources,
) -> Vec<String> {
    let query = parse(expression).unwrap_or_else(|e| panic!("{expression}: {e}"));
    let context = Context::new(catalog, data, LOCAL_USER).with_sources(sources);
    run(&query, &context)
        .into_iter()
        .filter_map(|id| catalog.track(id))
        .map(|track| track.title.clone())
        .collect()
}

#[test]
fn a_field_narrows_and_juxtaposition_means_and() {
    let c = catalog();
    let d = UserData::default();
    assert_eq!(titles("genre:metal", &c, &d).len(), 2);
    assert_eq!(titles("genre:metal artist:ozzy", &c, &d), ["Crazy Train"]);
    assert!(titles("genre:metal artist:miles", &c, &d).is_empty());
}

#[test]
fn or_and_not_are_the_two_things_options_can_never_express() {
    // The whole reason for a grammar: `--genre a --genre b` can only ever
    // mean "and", and there is no spelling at all for "except".
    let c = catalog();
    let d = UserData::default();
    assert_eq!(titles("artist:ozzy OR artist:miles", &c, &d).len(), 2);
    assert_eq!(titles("genre:metal -artist:ozzy", &c, &d), ["Satan Spawn"]);
    assert_eq!(titles("-genre:metal", &c, &d), ["So What"]);
    assert_eq!(
        titles("(artist:ozzy OR artist:deicide) year:..1985", &c, &d),
        ["Crazy Train"]
    );
}

#[test]
fn a_range_is_inclusive_and_either_end_may_be_left_open() {
    let c = catalog();
    let d = UserData::default();
    assert_eq!(titles("year:1980..1992", &c, &d).len(), 2);
    assert_eq!(titles("year:..1959", &c, &d), ["So What"]);
    assert_eq!(titles("year:1992..", &c, &d), ["Satan Spawn"]);
    assert_eq!(titles("year:1980", &c, &d), ["Crazy Train"]);
    assert_eq!(titles("year:>=1980", &c, &d).len(), 2);
}

#[test]
fn a_track_with_nothing_to_compare_is_absent_rather_than_zero() {
    // Counting a missing year as zero would file every untagged file under
    // "before 1970" — an answer, and a wrong one.
    let c = model::build(
        vec![model::tests::track(
            "/m/x/a.flac",
            &[("title", "No Year"), ("artist", "A"), ("album", "B")],
            1000,
        )],
        vec!["/m".into()],
        0,
        &[],
    );
    let d = UserData::default();
    assert!(titles("year:<2000", &c, &d).is_empty());
    assert!(titles("year:0..3000", &c, &d).is_empty());
    assert_eq!(titles("-year:<2000", &c, &d), ["No Year"]);
}

#[test]
fn a_legacy_zero_year_is_unknown_in_track_filters_and_ordering() {
    let mut catalog = model::build(
        ["Legacy", "Undated", "Dated"]
            .into_iter()
            .enumerate()
            .map(|(index, title)| {
                model::tests::track(
                    &format!("/music/{index}/01.flac"),
                    &[("album", title), ("title", title)],
                    1000,
                )
            })
            .collect(),
        vec!["/music".into()],
        0,
        &[],
    );
    for release in &mut catalog.releases {
        release.year = match release.title.as_str() {
            "Legacy" => Some(0),
            "Dated" => Some(1999),
            _ => None,
        };
    }
    let json = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
    let directory = crate::store_lock::test_support::Directory::new("query-zero-year");
    let path = directory.path().join(crate::store::sqlite::FILE);
    crate::store::save_catalog_only(&catalog, &path).unwrap();
    let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
    let data = UserData::default();
    for catalog in [&catalog, &json, &sqlite] {
        assert!(titles("year:0", catalog, &data).is_empty());
        assert_eq!(titles("year:0..2000", catalog, &data), ["Dated"]);
        let context = Context::new(catalog, &data, LOCAL_USER);
        for order in ["year", "year-"] {
            let mut ids = run(&Query::All, &context);
            sort(&mut ids, Sort::parse(order).unwrap(), &context);
            assert_eq!(catalog.track(ids[0]).unwrap().title, "Dated", "{order}");
        }
    }
}

#[test]
fn what_the_user_wrote_is_queryable_and_says_where_it_was_written() {
    // "Rated five stars" is a different claim depending on whether the
    // stars were put on the track, the album or the artist, so the field
    // says which rather than folding the three together.
    let c = catalog();
    let mut d = UserData::default();
    let artist = EntityRef::new(EntityKind::Artist, "ozzy osbourne");
    d.entry(LOCAL_USER, &artist, 1).rating = Some(5);
    let track = EntityRef::new(EntityKind::Track, "/m/Miles/Kind of Blue/01 So What.flac");
    {
        let a = d.entry(LOCAL_USER, &track, 1);
        a.loved = true;
        a.tags.insert("vinyl".into());
        a.note = Some("the 1997 remaster".into());
    }

    assert_eq!(titles("artist.rating:5", &c, &d), ["Crazy Train"]);
    assert!(titles("rating:5", &c, &d).is_empty(), "not on the track");
    assert_eq!(titles("loved", &c, &d), ["So What"]);
    assert_eq!(titles("tag:vinyl", &c, &d), ["So What"]);
    assert_eq!(titles("note:remaster", &c, &d), ["So What"]);
    assert_eq!(titles("-loved", &c, &d).len(), 2);
}

#[test]
fn a_field_asked_by_its_name_alone_asks_whether_there_is_one() {
    // "Which things have I written a note on" had no way of being asked at
    // all: a bare `note` fell through to a text search for the word,
    // `note:true` searched for the word "true", and the fallback in
    // `flag_of` meant to answer exactly this was unreachable. The question
    // is the natural one to ask of anything the user writes.
    let c = catalog();
    let mut d = UserData::default();
    let track = EntityRef::new(EntityKind::Track, "/m/Miles/Kind of Blue/01 So What.flac");
    {
        let a = d.entry(LOCAL_USER, &track, 1);
        a.tags.insert("vinyl".into());
        a.note = Some("the 1997 remaster".into());
        a.rating = Some(4);
    }

    assert_eq!(titles("note", &c, &d), ["So What"]);
    assert_eq!(titles("tag", &c, &d), ["So What"]);
    assert_eq!(titles("rating", &c, &d), ["So What"]);
    // And its negation, which is how a library is combed for what has not
    // been annotated yet.
    assert_eq!(titles("-note", &c, &d).len(), 2);

    // The searches this could have broken still work: the two questions
    // were one predicate until it turned out they were two, and asking
    // "does it hold anything" must not cost the ability to ask "does it
    // hold *this*".
    assert_eq!(titles("note:remaster", &c, &d), ["So What"]);
    assert_eq!(titles("tag:vinyl", &c, &d), ["So What"]);
    assert_eq!(titles("rating:>=4", &c, &d), ["So What"]);
    assert!(titles("note:nineteen", &c, &d).is_empty());
}

#[test]
fn a_flag_may_be_asked_either_way_round() {
    // `lossless:false` reads better than `-lossless` and means the same;
    // accepting only one of the two makes the other a silent trap, since
    // a value on a flag field would otherwise match nothing at all.
    let c = catalog();
    let mut d = UserData::default();
    d.entry(
        LOCAL_USER,
        &EntityRef::new(EntityKind::Track, "/m/Miles/Kind of Blue/01 So What.flac"),
        1,
    )
    .loved = true;

    assert_eq!(titles("loved:true", &c, &d), ["So What"]);
    assert_eq!(titles("loved:false", &c, &d).len(), 2);
    assert_eq!(titles("lossless:yes", &c, &d).len(), 3);
    assert!(titles("lossless:no", &c, &d).is_empty());

    let error = parse("loved:banana").expect_err("neither yes nor no");
    assert!(error.message.contains("yes or a no"), "{error}");
}

#[test]
fn a_bare_loved_reaches_the_album_and_the_artist_too() {
    // Unlike `rating`, `tag` and `note`, a bare `loved` is not only the
    // track's own question: a favourite is a blunter signal than a score —
    // closer to "this matters to me" than to a precise judgement — so loving
    // a whole album should not have to be repeated one track at a time.
    let c = catalog();
    let mut d = UserData::default();

    let so_what = c
        .tracks
        .iter()
        .find(|t| t.title == "So What")
        .expect("the fixture has this track");
    let kind_of_blue = EntityRef::of(&c, EntityKind::Release, so_what.release_id.unwrap())
        .expect("the fixture gave this track an album");
    d.entry(LOCAL_USER, &kind_of_blue, 1).loved = true;

    let artist = EntityRef::new(EntityKind::Artist, "ozzy osbourne");
    d.entry(LOCAL_USER, &artist, 1).loved = true;

    // Loved through the album, and loved through the artist, both count —
    // neither track was ever marked loved itself. (Catalog order is by
    // path, so Miles sorts before Ozzy.)
    assert_eq!(titles("loved", &c, &d), ["So What", "Crazy Train"]);
    // The precise, track-only question still exists, and still says no.
    assert!(titles("track.loved", &c, &d).is_empty());
    // The exact scope is still reachable directly, exactly as before.
    assert_eq!(titles("album.loved", &c, &d), ["So What"]);
    assert_eq!(titles("artist.loved", &c, &d), ["Crazy Train"]);
    // Negation excludes anything loved at any level, not only at the track's.
    assert_eq!(titles("-loved", &c, &d), ["Satan Spawn"]);
    assert_eq!(titles("loved:false", &c, &d), ["Satan Spawn"]);
}

#[test]
fn the_credit_table_can_be_asked_who_did_what() {
    // `artist:` matches any credit in any role, which is why two of them
    // already mean "both are on it". A role field asks the finer question
    // the graph was built for, and the one no pile of options expresses.
    let c = model::build(
        vec![
            model::tests::track(
                "/m/a/01.flac",
                &[
                    ("title", "Crazy Train"),
                    ("artist", "Ozzy Osbourne"),
                    ("album", "Blizzard"),
                    ("composer", "Randy Rhoads"),
                    ("producer", "Max Norman"),
                ],
                1000,
            ),
            model::tests::track(
                "/m/b/01.flac",
                &[
                    ("title", "Other"),
                    ("artist", "Randy Rhoads"),
                    ("album", "Elsewhere"),
                    ("composer", "Ozzy Osbourne"),
                ],
                1000,
            ),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let d = UserData::default();

    // The same two names, in swapped roles, are two different questions.
    assert_eq!(titles("composer:rhoads", &c, &d), ["Crazy Train"]);
    assert_eq!(titles("composer:ozzy", &c, &d), ["Other"]);
    assert_eq!(titles("producer:norman", &c, &d), ["Crazy Train"]);

    // And a role composes with everything else.
    assert_eq!(
        titles("composer:rhoads mainartist:ozzy", &c, &d),
        ["Crazy Train"]
    );
    assert!(titles("composer:rhoads mainartist:rhoads", &c, &d).is_empty());

    // `artist:` still means "credited at all, however".
    assert_eq!(titles("artist:ozzy", &c, &d).len(), 2);
}

#[test]
fn who_is_audible_is_its_own_question() {
    // Singing one guest verse counts; having written the words does not.
    // `artist --with` asks exactly this, and it is not the same as
    // "credited at all".
    let c = model::build(
        vec![model::tests::track(
            "/m/a/01.flac",
            &[
                ("title", "Crazy Train"),
                ("artist", "Ozzy Osbourne"),
                ("album", "Blizzard"),
                ("performer", "Randy Rhoads"),
                ("lyricist", "Bob Daisley"),
            ],
            1000,
        )],
        vec!["/m".into()],
        0,
        &[],
    );
    let d = UserData::default();
    assert_eq!(titles("performing:rhoads", &c, &d), ["Crazy Train"]);
    assert_eq!(titles("performing:ozzy", &c, &d), ["Crazy Train"]);
    assert!(
        titles("performing:daisley", &c, &d).is_empty(),
        "writing the words is not being heard"
    );
    assert_eq!(
        titles("artist:daisley", &c, &d),
        ["Crazy Train"],
        "but he is credited all the same"
    );
}

#[test]
fn merged_artist_aliases_remain_valid_role_and_participation_queries() {
    let catalog = model::build(
        vec![
            model::tests::track(
                "/music/A/01.flac",
                &[
                    ("title", "Guest song"),
                    ("artist", "Band"),
                    ("albumartist", "Band"),
                    ("album", "Record"),
                    ("performer", "O. Osbourne"),
                    ("composer", "O. Osbourne"),
                ],
                60_000,
            ),
            model::tests::track(
                "/music/B/01.flac",
                &[("title", "Solo song"), ("artist", "Ozzy Osbourne")],
                60_000,
            ),
        ],
        vec!["/music".into()],
        0,
        &[model::identity::Chosen {
            spelling: "o osbourne".into(),
            filed_as: "ozzy osbourne".into(),
        }],
    );
    let data = UserData::default();
    let context = Context::new(&catalog, &data, LOCAL_USER);
    for (field, expected) in [
        ("performing", vec![0, 1]),
        ("mainartist", vec![1]),
        ("performer", vec![0]),
        ("composer", vec![0]),
        ("guest", vec![0]),
        ("contributor", vec![0]),
        ("with", vec![0]),
        ("compilationartist", vec![]),
    ] {
        let query = parse(&format!("{field}:\"O. Osbourne\"")).unwrap();
        assert_eq!(run(&query, &context), expected, "{field}");
        assert!(
            unknown_values(&query, &context).is_empty(),
            "{field}: a merged spelling is still a known artist"
        );
    }
    assert_eq!(
        unknown_values(&parse("performer:\"Absent Artist\"").unwrap(), &context),
        [("artist".into(), "absent artist".into())]
    );
}

#[test]
fn classical_roles_remain_separately_queryable() {
    let catalog = model::build(
        vec![model::tests::track(
            "/music/Symphony/I.flac",
            &[
                ("title", "Allegro"),
                ("artist", "The Players"),
                ("album", "A Symphony"),
                ("orchestra", "The Orchestra"),
                ("choir", "The Choir"),
                ("soloist", "The Soloist"),
                ("conductor", "The Conductor"),
                ("composer", "The Composer"),
            ],
            1000,
        )],
        vec!["/music".into()],
        0,
        &[],
    );
    let user = UserData::default();
    for expression in [
        "orchestra:\"The Orchestra\"",
        "choir:\"The Choir\"",
        "soloist:\"The Soloist\"",
        "conductor:\"The Conductor\"",
        "composer:\"The Composer\"",
    ] {
        assert_eq!(
            titles(expression, &catalog, &user),
            ["Allegro"],
            "{expression}"
        );
    }
    assert!(titles("soloist:\"The Composer\"", &catalog, &user).is_empty());
}

#[test]
fn local_work_tag_is_searchable_without_inventing_a_work_identity() {
    let catalog = model::build(
        vec![model::tests::track(
            "/music/Symphony/I.flac",
            &[
                ("title", "I. Allegro"),
                ("artist", "The Orchestra"),
                ("album", "A Symphony"),
                ("work", "Symphony No. 5"),
                ("movement", "Allegro"),
            ],
            1000,
        )],
        vec!["/music".into()],
        0,
        &[],
    );
    assert!(catalog.works.is_empty());
    assert_eq!(
        titles("work:\"Symphony No. 5\"", &catalog, &UserData::default()),
        ["I. Allegro"]
    );
    assert_eq!(
        titles("movement:Allegro", &catalog, &UserData::default()),
        ["I. Allegro"]
    );
}

#[test]
fn album_artist_queries_include_every_local_album_credit() {
    const CO_ARTIST: &str = "00000000-0000-0000-0000-000000000075";
    let mut c = model::build(
        vec![
            model::tests::track(
                "/music/Collaboration/01.flac",
                &[
                    ("title", "Collaboration"),
                    ("album", "Shared Edition"),
                    ("albumartists", "Principal"),
                    ("albumartists", "Co Artist"),
                    ("artist", "Guest"),
                ],
                1000,
            ),
            model::tests::track(
                "/music/Loose/artist.flac",
                &[("artist", "Co Artist"), ("musicbrainz_artistid", CO_ARTIST)],
                1000,
            ),
            model::tests::track(
                "/music/Solo/01.flac",
                &[
                    ("title", "Fallback"),
                    ("album", "Solo Edition"),
                    ("artist", "Solo"),
                ],
                1000,
            ),
        ],
        vec!["/music".into()],
        0,
        &[],
    );
    let data = UserData::default();
    let cases: [(&str, &[&str]); 5] = [
        ("albumartist:=Principal", &["Collaboration"]),
        ("albumartist:=\"Co Artist\"", &["Collaboration"]),
        (
            "albumartist.mbid:=00000000-0000-0000-0000-000000000075",
            &["Collaboration"],
        ),
        ("albumartist:=Solo", &["Fallback"]),
        ("albumartist:=Guest", &[]),
    ];
    for (expression, expected) in cases {
        assert_eq!(
            titles(expression, &c, &data).as_slice(),
            expected,
            "{expression}"
        );
    }

    let edition = c
        .releases
        .iter()
        .position(|release| release.title == "Shared Edition")
        .unwrap();
    c.releases[edition].album_artist_id = None;
    assert!(titles("albumartist:=Principal", &c, &data).is_empty());
    assert!(titles(&format!("albumartist.mbid:={CO_ARTIST}"), &c, &data).is_empty());

    c.releases[edition].is_compilation = true;
    assert!(titles("albumartist:=\"Co Artist\"", &c, &data).is_empty());
    assert_eq!(
        titles("albumartist:=\"Various Artists\"", &c, &data),
        ["Collaboration"]
    );
}

#[test]
fn work_and_movement_queries_read_all_values_of_the_selected_member() {
    let mut member = model::tests::track(
        "/virtual/member.flac",
        &[
            ("title", "Two movements"),
            ("work", "First work"),
            ("work", "Second work"),
            ("movement", "Allegro"),
            ("movement", "Andante"),
            ("movementnumber", "1"),
            ("movementnumber", "2"),
        ],
        1000,
    );
    member.tags.properties.container = "flac".into();
    member.tags.properties.sample_rate = Some(96_000);
    member.tags.properties.bit_depth = Some(24);
    member.tags.properties.channels = Some(2);
    member.tags.properties.bitrate_kbps = Some(900);
    let mut image = model::tests::track("/music/disc.iso", &[("work", "Container work")], 1000);
    image.tags.properties.container = "iso".into();
    image.tags.properties.codec = "data-image".into();
    image.tags.properties.lossless = false;
    image.tags.properties.sample_rate = Some(44_100);
    image.tags.data_image = Some(crate::data_image::Metadata {
        filesystem: "iso9660".into(),
        entries: vec![crate::data_image::Entry {
            chapter: None,
            path: "member.flac".into(),
            size: 20,
            tags: member.tags,
            cue: None,
        }],
    });
    let catalog = model::build(vec![image], vec!["/music".into()], 0, &[]);
    assert!(catalog.works.is_empty());
    let data = UserData::default();
    assert!(titles("work:=\"Container work\"", &catalog, &data).is_empty());
    assert!(titles("samplerate:44100", &catalog, &data).is_empty());
    for query in [
        "work:=\"First work\"",
        "work:=\"Second work\"",
        "movement:=Andante",
        "movement:=2",
        "lossless codec:=flac container:=flac samplerate:96000 bitrate:900 bitdepth:24 channels:2 size:20 duration:1",
    ] {
        assert_eq!(titles(query, &catalog, &data), ["Two movements"], "{query}");
    }
}

#[test]
fn relational_fields_project_the_graph_back_onto_tracks() {
    let c = model::build(
        vec![
            model::tests::track(
                "/m/A Band/Album/01.flac",
                &[
                    ("title", "Song One"),
                    ("artist", "A Band"),
                    ("albumartist", "A Band"),
                    (
                        "musicbrainz_artistid",
                        "00000000-0000-0000-0000-000000000013",
                    ),
                    (
                        "musicbrainz_albumartistid",
                        "00000000-0000-0000-0000-000000000013",
                    ),
                    ("album", "Album"),
                    ("musicbrainz_recordingid", "rec-1"),
                    ("musicbrainz_workid", "work-1"),
                    ("grouping", "Shared Work"),
                    ("musicbrainz_releasegroupid", "group-1"),
                    ("label", "Epic"),
                    ("musicbrainz_labelid", "label-1"),
                    ("composer", "Writer"),
                    ("performer:electric guitar", "Guest Player"),
                ],
                1000,
            ),
            model::tests::track(
                "/m/Various/Compilation/01.flac",
                &[
                    ("title", "Song Two"),
                    ("artist", "Guest Player"),
                    ("albumartist", "Various Artists"),
                    ("album", "Compilation"),
                    ("compilation", "1"),
                    ("musicbrainz_recordingid", "rec-2"),
                    ("musicbrainz_workid", "work-1"),
                    ("grouping", "Shared Work"),
                    ("performer", "Guest Player"),
                ],
                1000,
            ),
            model::tests::track(
                "/m/B Band/Other/01.flac",
                &[
                    ("title", "Song Three"),
                    ("artist", "B Band"),
                    ("albumartist", "B Band"),
                    ("album", "Other"),
                    ("musicbrainz_recordingid", "rec-3"),
                    ("musicbrainz_workid", "work-1"),
                    ("grouping", "Shared Work"),
                    ("musicbrainz_releasegroupid", "group-2"),
                    ("composer", "Writer"),
                ],
                1000,
            ),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let d = UserData::default();

    for (field, identifier, name, matching) in [
        (
            "artist",
            "00000000-0000-0000-0000-000000000013",
            "A Band",
            "Song One",
        ),
        (
            "albumartist",
            "00000000-0000-0000-0000-000000000013",
            "A Band",
            "Song One",
        ),
        ("recording", "rec-1", "Song One", "Song One"),
        ("releasegroup", "group-1", "Album", "Song One"),
        ("label", "label-1", "Epic", "Song One"),
    ] {
        assert!(
            titles(
                &format!("{field}:{}", &identifier[identifier.len() - 2..]),
                &c,
                &d
            )
            .is_empty(),
            "{field}"
        );
        assert!(
            titles(&format!("{field}:={identifier}"), &c, &d).is_empty(),
            "{field}"
        );
        assert_eq!(
            titles(&format!("{field}:\"{name}\""), &c, &d),
            [matching],
            "{field}"
        );
        assert_eq!(
            titles(&format!("{field}.mbid:={identifier}"), &c, &d),
            [matching],
            "{field}"
        );
    }
    assert!(titles("work:work-1", &c, &d).is_empty());
    assert_eq!(titles("work.mbid:=work-1", &c, &d).len(), 3);
    assert_eq!(titles("work:\"Shared Work\"", &c, &d).len(), 3);
    assert_eq!(
        titles("instrument:\"electric guitar\"", &c, &d),
        ["Song One"]
    );
    assert_eq!(titles("guest:\"Guest Player\"", &c, &d), ["Song One"]);
    assert_eq!(
        titles("compilationartist:\"Guest Player\"", &c, &d),
        ["Song Two"]
    );
    assert_eq!(
        titles("contributor:writer", &c, &d),
        ["Song One", "Song Three"]
    );
    assert_eq!(titles("with:\"Guest Player\"", &c, &d), ["Song One"]);
    assert_eq!(titles("with:\"A Band\"", &c, &d), ["Song One"]);
}

#[test]
fn relational_fields_include_certain_source_evidence_without_promoting_it() {
    let c = model::build(
        vec![model::tests::track(
            "/m/A Band/Album/01.flac",
            &[
                ("title", "A Recording"),
                ("artist", "A Band"),
                ("albumartist", "A Band"),
                ("album", "Album"),
                ("label", "A Label"),
                ("musicbrainz_recordingid", "recording-1"),
            ],
            1000,
        )],
        vec!["/m".into()],
        0,
        &[],
    );
    let entity = EntityRef::of(&c, EntityKind::Track, 0).expect("the local track");
    let record = SourceRecord {
        key: entity.key,
        source: MUSICBRAINZ.to_string(),
        source_id: Some("recording-1".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Track(TrackFacts {
            recording: Some("recording-1".to_string()),
            relationships_complete: true,
            credits: vec![
                CreditLink {
                    relation_id: Some("instrument-rel".to_string()),
                    role_id: Some("instrument-type".to_string()),
                    role: "instrument".to_string(),
                    direction: Some("backward".to_string()),
                    artist_mbid: "guitarist-id".to_string(),
                    artist_name: "Source Guitarist".to_string(),
                    credited_as: None,
                    attributes: vec![
                        model::CreditAttribute {
                            id: Some("guitar-type".to_string()),
                            name: "electric guitar".to_string(),
                            value: None,
                            credited_as: None,
                        },
                        model::CreditAttribute {
                            id: Some("solo-type".to_string()),
                            name: "solo".to_string(),
                            value: None,
                            credited_as: None,
                        },
                    ],
                    began: None,
                    ended: None,
                    over: None,
                    order: Some(1),
                },
                CreditLink {
                    relation_id: Some("orchestra-rel".into()),
                    role_id: Some("orchestra-type".into()),
                    role: "performing orchestra".into(),
                    direction: Some("backward".into()),
                    artist_mbid: "orchestra-id".into(),
                    artist_name: "Source Orchestra".into(),
                    credited_as: None,
                    attributes: Vec::new(),
                    began: None,
                    ended: None,
                    over: None,
                    order: Some(2),
                },
            ],
            works: vec![WorkLink {
                mbid: "sourced-work-13".to_string(),
                title: "A Sourced Work".to_string(),
                parents: vec![WorkParentLink {
                    mbid: "parent-work".into(),
                    title: "A Complete Symphony".into(),
                    ..Default::default()
                }],
                credits: vec![CreditLink {
                    relation_id: Some("composer-rel".to_string()),
                    role_id: Some("composer-type".to_string()),
                    role: "composer".to_string(),
                    direction: Some("backward".to_string()),
                    artist_mbid: "writer-id".to_string(),
                    artist_name: "Source Writer".to_string(),
                    credited_as: None,
                    attributes: Vec::new(),
                    began: None,
                    ended: None,
                    over: None,
                    order: Some(1),
                }],
                ..Default::default()
            }],
            ..Default::default()
        }),
    };
    let mut sources = Sources::default();
    sources.set(record.clone());
    let label = c
        .labels
        .iter()
        .find(|label| label.name == "A Label")
        .expect("the local label");
    let label_entity =
        EntityRef::of(&c, EntityKind::Label, label.id).expect("the local label entity");
    sources.set(SourceRecord {
        key: label_entity.key,
        source: MUSICBRAINZ.to_string(),
        source_id: Some("label-id".to_string()),
        fetched_at: 1,
        confidence: Confidence::Identified,
        facts: Facts::Label(LabelFacts::default()),
    });
    let d = UserData::default();

    for expression in [
        "work:\"A Sourced Work\"",
        "work.mbid:=sourced-work-13",
        "work.mbid:=parent-work",
        "work:\"A Complete Symphony\"",
        "instrument:guitar",
        "soloist:\"Source Guitarist\"",
        "orchestra:\"Source Orchestra\"",
        "performing:\"Source Guitarist\"",
        "guest:\"Source Guitarist\"",
        "with:\"Source Guitarist\"",
        "composer:\"Source Writer\"",
        "contributor:\"Source Writer\"",
        "label.mbid:=label-id",
    ] {
        assert_eq!(
            titles_with_sources(expression, &c, &d, &sources),
            ["A Recording"],
            "{expression}"
        );
    }
    for expression in ["work:13", "work:parent-work", "label:label-id"] {
        assert!(
            titles_with_sources(expression, &c, &d, &sources).is_empty(),
            "{expression}"
        );
    }

    let mut uncertain = Sources::default();
    uncertain.set(SourceRecord {
        confidence: Confidence::matched(99),
        ..record
    });
    assert!(
        titles_with_sources("work:\"A Sourced Work\"", &c, &d, &uncertain).is_empty(),
        "an approximate attachment remains evidence, not a query relationship"
    );
    let review = uncertain.review_items(&c)[0].id.clone();
    uncertain
        .decide(&c, &review, crate::sources::ReviewDecision::Accepted, 2)
        .expect("accepted source identity");
    assert_eq!(
        titles_with_sources("work:\"A Sourced Work\"", &c, &d, &uncertain),
        ["A Recording"],
        "an accepted proposal becomes a query relationship"
    );
    uncertain
        .decide(&c, &review, crate::sources::ReviewDecision::Rejected, 3)
        .expect("rejected source identity");
    assert!(
        titles_with_sources("work:\"A Sourced Work\"", &c, &d, &uncertain).is_empty(),
        "rejecting it removes the relationship without deleting the evidence"
    );
}

#[test]
fn play_counts_answer_what_has_never_been_heard() {
    let c = catalog();
    let mut d = UserData::default();
    let track = EntityRef::new(EntityKind::Track, "/m/Ozzy/Blizzard/01 Crazy Train.flac");
    d.record_play(Play {
        position_ms: None,
        owner: LOCAL_USER.into(),
        track,
        at: 1,
        ms_played: 1,
        completed: true,
    });
    assert_eq!(titles("played:>=1", &c, &d), ["Crazy Train"]);
    assert_eq!(titles("played:0", &c, &d).len(), 2);
}

#[test]
fn a_length_may_be_typed_the_way_it_is_read() {
    let c = catalog();
    let d = UserData::default();
    assert_eq!(titles("duration:>5:00", &c, &d), ["So What"]);
    assert_eq!(titles("duration:..240", &c, &d), ["Satan Spawn"]);
}

#[test]
fn a_quoted_value_keeps_its_spaces_and_a_bare_word_searches() {
    let c = catalog();
    let d = UserData::default();
    assert_eq!(titles("album:\"kind of blue\"", &c, &d), ["So What"]);
    assert_eq!(titles("crazy", &c, &d), ["Crazy Train"]);
    assert_eq!(titles("\"Miles Davis\"", &c, &d), ["So What"]);
}

#[test]
fn exact_and_contains_are_different_questions() {
    let c = catalog();
    let d = UserData::default();
    assert_eq!(titles("album:legion", &c, &d), ["Satan Spawn"]);
    assert_eq!(titles("album:=legion", &c, &d), ["Satan Spawn"]);
    assert!(
        titles("album:=legio", &c, &d).is_empty(),
        "exact means exact"
    );
    assert_eq!(titles("album:legio", &c, &d), ["Satan Spawn"]);
}

#[test]
fn album_matches_only_the_title_even_when_given_a_complete_edition_identifier() {
    let mut catalog = catalog();
    let actual = "1182917b-cbf8-4cee-869c-0bacb13bb1fb";
    catalog
        .releases
        .iter_mut()
        .find(|r| r.title == "Legion")
        .unwrap()
        .title = "13 Live".into();
    catalog
        .releases
        .iter_mut()
        .find(|r| r.title == "Kind of Blue")
        .unwrap()
        .mbid = Some(actual.into());
    let data = UserData::default();

    assert_eq!(titles("album:13", &catalog, &data), ["Satan Spawn"]);
    assert_eq!(titles("13", &catalog, &data), ["Satan Spawn"]);
    assert!(titles("album:=13", &catalog, &data).is_empty());
    assert!(titles(&format!("album:{actual}"), &catalog, &data).is_empty());
    assert!(titles(&format!("album:={actual}"), &catalog, &data).is_empty());
    assert!(titles(actual, &catalog, &data).is_empty());
    assert_eq!(
        titles(&format!("album.mbid:={actual}"), &catalog, &data),
        ["So What"]
    );
    assert!(titles("album.mbid:=13", &catalog, &data).is_empty());
}

#[test]
fn a_result_can_be_put_in_order_and_the_unknown_goes_last() {
    // "Unknown" is not "smallest": sorting by year must not open with
    // everything nobody ever tagged, whichever way round it is asked.
    let mut c = catalog();
    let d = UserData::default();
    let context = Context::new(&c, &d, LOCAL_USER);
    let mut tracks = run(&Query::All, &context);
    sort(&mut tracks, Sort::parse("year").unwrap(), &context);
    let years: Vec<u32> = tracks
        .iter()
        .filter_map(|&id| c.track(id))
        .filter_map(|t| t.release_id)
        .filter_map(|r| c.release(r))
        .filter_map(|r| r.year)
        .collect();
    assert_eq!(years, [1959, 1980, 1992]);

    let mut descending = run(&Query::All, &context);
    sort(&mut descending, Sort::parse("year-").unwrap(), &context);
    assert_eq!(
        c.track(descending[0]).map(|t| t.title.as_str()),
        Some("Satan Spawn")
    );

    // A track with no year lands last both ways.
    c = model::build(
        vec![
            model::tests::track(
                "/m/x/a.flac",
                &[("title", "No Year"), ("artist", "A"), ("album", "B")],
                1000,
            ),
            model::tests::track(
                "/m/y/b.flac",
                &[
                    ("title", "Dated"),
                    ("artist", "A"),
                    ("album", "C"),
                    ("date", "1999"),
                ],
                1000,
            ),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let context = Context::new(&c, &d, LOCAL_USER);
    for order in ["year", "year-"] {
        let mut tracks = run(&Query::All, &context);
        sort(&mut tracks, Sort::parse(order).unwrap(), &context);
        assert_eq!(
            c.track(*tracks.last().unwrap()).map(|t| t.title.as_str()),
            Some("No Year"),
            "sorted {order}"
        );
    }

    let error = Sort::parse("bananas").expect_err("not a key");
    assert!(
        error.message.contains("not something to sort on"),
        "{error}"
    );
    assert!(error.message.contains("year"), "and lists them: {error}");
}

#[test]
fn result_sorting_keeps_input_order_for_equal_text_and_numeric_keys() {
    let mut catalog = catalog();
    let mut data = UserData::default();
    for (index, track) in catalog.tracks.iter_mut().enumerate() {
        track.title = ["Same", "sáme", "SAME"][index].into();
        track.disc_no = Some(1);
        track.track_no = Some(1);
        track.duration_ms = Some(1_000);
    }
    for (index, release) in catalog.releases.iter_mut().enumerate() {
        release.title = ["Album", "álbum", "ALBUM"][index].into();
        release.year = Some(2_000);
    }
    for artist in &mut catalog.artists {
        artist.sort_name = "Equal artist".into();
    }
    for file in &mut catalog.files {
        file.size = 100;
    }
    for track in &catalog.tracks {
        let reference = EntityRef::of(&catalog, EntityKind::Track, track.id).unwrap();
        data.entry(LOCAL_USER, &reference, 0).rating = Some(3);
    }
    let context = Context::new(&catalog, &data, LOCAL_USER);
    for key in [
        "title", "artist", "album", "year", "duration", "size", "rating", "played",
    ] {
        for order in [key.to_string(), format!("{key}-")] {
            let mut tracks = vec![2, 0, 1];
            sort(&mut tracks, Sort::parse(&order).unwrap(), &context);
            assert_eq!(
                tracks,
                [2, 0, 1],
                "equal {order} keys keep the supplied order"
            );
        }
    }
}

#[test]
fn album_sorting_keeps_disc_and_track_position_in_each_direction() {
    let mut catalog = catalog();
    let data = UserData::default();
    let release_id = catalog.releases[0].id;
    for (track, (disc, position)) in catalog.tracks.iter_mut().zip([(1, 3), (2, 1), (1, 1)]) {
        track.release_id = Some(release_id);
        track.disc_no = Some(disc);
        track.track_no = Some(position);
    }
    let context = Context::new(&catalog, &data, LOCAL_USER);
    for (order, expected) in [("album", [2, 0, 1]), ("album-", [1, 0, 2])] {
        let mut tracks = vec![0, 1, 2];
        sort(&mut tracks, Sort::parse(order).unwrap(), &context);
        assert_eq!(tracks, expected, "{order}");
    }
}

#[test]
fn album_sorting_keeps_homonymous_editions_together() {
    let catalog = Catalog {
        releases: ["Same Album", "Sáme Album"]
            .into_iter()
            .enumerate()
            .map(|(id, title)| model::Release {
                id: id as Id,
                title: title.into(),
                ..Default::default()
            })
            .collect(),
        tracks: [(0, 1), (1, 1), (0, 2), (1, 2)]
            .into_iter()
            .enumerate()
            .map(|(id, (release, number))| model::Track {
                id: id as Id,
                release_id: Some(release),
                track_no: Some(number),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let data = UserData::default();
    let context = Context::new(&catalog, &data, LOCAL_USER);
    for (order, expected) in [("album", [1, 3, 0, 2]), ("album-", [3, 1, 2, 0])] {
        let mut tracks = [3, 0, 1, 2];
        sort(&mut tracks, Sort::parse(order).unwrap(), &context);
        assert_eq!(tracks, expected, "{order}");
    }
}

#[test]
fn album_sorting_places_zero_and_missing_disc_numbers_on_disc_one() {
    let catalog = Catalog {
        releases: vec![crate::model::Release {
            id: 0,
            title: "Album".into(),
            ..Default::default()
        }],
        tracks: [(Some(0), 3), (None, 2), (Some(1), 1), (Some(2), 1)]
            .into_iter()
            .enumerate()
            .map(|(id, (disc_no, track_no))| crate::model::Track {
                id: id as Id,
                release_id: Some(0),
                disc_no,
                track_no: Some(track_no),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let data = UserData::default();
    let context = Context::new(&catalog, &data, LOCAL_USER);
    for (order, expected) in [("album", [2, 1, 0, 3]), ("album-", [3, 0, 1, 2])] {
        let mut tracks = [0, 1, 2, 3];
        sort(&mut tracks, Sort::parse(order).unwrap(), &context);
        assert_eq!(tracks, expected, "{order}");
    }
    assert_eq!(catalog.tracks[0].disc_no, Some(0));
    assert_eq!(catalog.tracks[1].disc_no, None);
}

#[test]
fn an_empty_query_matches_everything_and_a_broken_one_says_why() {
    let c = catalog();
    let d = UserData::default();
    assert_eq!(titles("", &c, &d).len(), 3);
    assert_eq!(titles("   ", &c, &d).len(), 3);

    assert!(parse("genre:").is_err(), "a field with nothing after it");
    assert!(
        parse("title:=").is_err(),
        "an exact comparison needs a value"
    );
    assert!(
        parse(r#"title:="""#).is_err(),
        "an empty quoted exact value"
    );
    assert!(parse("(genre:metal").is_err(), "an open bracket");
    assert!(parse("genre:metal)").is_err(), "a stray closing bracket");
    assert!(parse("\"unclosed").is_err(), "an open quotation mark");
    assert!(parse("year:abc").is_err(), "a year that is not one");

    // An unknown field names the ones that exist rather than shrugging.
    let error = parse("bogus:1").expect_err("unknown field");
    assert!(error.message.contains("not a field"), "{error}");
    assert!(error.message.contains("genre"), "{error}");
}

#[test]
fn exact_reference_and_mbid_fields_require_the_operator_outside_quotes() {
    for (field, value) in [
        ("member", "track:/music/Album/01.flac"),
        ("album.mbid", "56839a61-ceb2-45d7-ae3e-01b11a0f5159"),
    ] {
        for quote in ['"', '\''] {
            let quoted_operator = format!("{field}:{quote}={value}{quote}");
            assert!(parse(&quoted_operator).is_err(), "{quoted_operator}");
            let exact = format!("{field}:={quote}{value}{quote}");
            assert!(parse(&exact).is_ok(), "{exact}");
        }
        assert!(parse(&format!("{field}:={value}")).is_ok());
    }
}

#[test]
fn zero_sample_rate_depth_or_channel_count_does_not_match_numeric_filters() {
    let mut catalog = catalog();
    for (file, values) in catalog.files.iter_mut().zip([
        (Some(0), Some(0), Some(0)),
        (Some(48_000), Some(24), Some(2)),
        (None, None, None),
    ]) {
        (
            file.properties.sample_rate,
            file.properties.bit_depth,
            file.properties.channels,
        ) = values;
    }
    let data = UserData::default();
    let context = Context::new(&catalog, &data, LOCAL_USER);
    for (field, known) in [("samplerate", 48_000), ("bitdepth", 24), ("channels", 2)] {
        assert!(run(&parse(&format!("{field}:0")).unwrap(), &context).is_empty());
        for expression in [format!("{field}:>=0"), format!("{field}:0..{known}")] {
            assert_eq!(
                run(&parse(&expression).unwrap(), &context),
                [1],
                "{expression}"
            );
        }
    }
}

#[test]
fn technical_queries_distinguish_unknown_depth_channels_and_exact_track_identity() {
    let mut c = catalog();
    c.files[0].properties.bit_depth = Some(24);
    c.files[0].properties.channels = Some(2);
    let data = UserData::default();
    let context = Context::new(&c, &data, LOCAL_USER);
    assert_eq!(
        run(&parse("bitdepth:24 channels:2").unwrap(), &context),
        [0]
    );
    assert!(run(&parse("bitdepth:16").unwrap(), &context).is_empty());
    let reference = EntityRef::of(&c, EntityKind::Track, 0).unwrap().to_token();
    assert_eq!(
        run(&parse(&format!("ref:=\"{reference}\"")).unwrap(), &context),
        [0]
    );
    assert!(parse("bitdepth:24..16").is_err());
}

#[test]
fn sourced_performer_ids_distinguish_namesakes_and_preserve_identity_fallbacks() {
    const LOCAL: &str = "11111111-1111-4111-8111-111111111111";
    const OTHER: &str = "22222222-2222-4222-8222-222222222222";
    let catalog = model::build(
        (0..3)
            .map(|index| {
                let mut tags = crate::tags::RawTags::default();
                for (key, value) in [
                    ("artist", "Alex Smith"),
                    ("albumartist", "Alex Smith"),
                    ("musicbrainz_artistid", LOCAL),
                    ("musicbrainz_albumartistid", LOCAL),
                ] {
                    tags.insert(key, value);
                }
                tags.insert("title", format!("Performance {index}"));
                tags.insert("musicbrainz_recordingid", format!("recording-{index}"));
                if index != 1 {
                    tags.insert("album", format!("Album {index}"));
                }
                if index == 2 {
                    tags.insert("compilation", "1");
                }
                model::ScannedFile {
                    path: format!("/music/album-{index}/01.flac"),
                    size: 1,
                    mtime: 1,
                    tags,
                    folder_cover: None,
                    sidecar: None,
                    integrity: None,
                    fingerprint: None,
                }
            })
            .collect(),
        vec!["/music".into()],
        1,
        &[],
    );
    let data = UserData::default();
    for (mbid, name, credited_as, separate) in [
        (OTHER, "Alex Smith", None, true),
        (OTHER, "Another Player", Some("Alex Smith"), true),
        (OTHER, "Another Player", None, true),
        (LOCAL, "Another Player", None, false),
        ("", "Alex Smith", None, false),
        ("", "Another Player", Some("Alex Smith"), false),
    ] {
        let mut sources = Sources::default();
        for index in 0..3 {
            sources.set(SourceRecord {
                key: format!("/music/album-{index}/01.flac"),
                source: "manual".into(),
                source_id: None,
                fetched_at: 1,
                confidence: Confidence::Identified,
                facts: Facts::Track(TrackFacts {
                    credits: vec![CreditLink {
                        artist_mbid: mbid.into(),
                        artist_name: name.into(),
                        credited_as: credited_as.map(str::to_owned),
                        role: "performer".into(),
                        relation_id: Some(format!("performer-{index}")),
                        role_id: None,
                        direction: None,
                        attributes: vec![],
                        began: None,
                        ended: None,
                        over: None,
                        order: None,
                    }],
                    ..Default::default()
                }),
            });
        }
        let encoded = crate::sources::to_json(&sources);
        let selector = if mbid.is_empty() { name } else { mbid };
        let selected = |sources: &Sources, field: &str| {
            let context = Context::new(&catalog, &data, LOCAL_USER).with_sources(sources);
            let comparison = if mbid.is_empty() { ":" } else { ".mbid:=" };
            run(
                &parse(&format!("{field}{comparison}\"{selector}\"")).unwrap(),
                &context,
            )
        };
        if !mbid.is_empty() {
            for field in [
                "artist",
                "albumartist",
                "performer",
                "performing",
                "with",
                "guest",
                "compilationartist",
            ] {
                assert!(
                    titles_with_sources(&format!("{field}:{mbid}"), &catalog, &data, &sources)
                        .is_empty(),
                    "{field}"
                );
            }
        }
        assert_eq!(selected(&sources, "performer"), [0, 1, 2]);
        assert_eq!(
            selected(&sources, "with"),
            if separate { vec![0, 1, 2] } else { vec![] },
            "source identity {mbid:?}, name {name:?}, credited-as {credited_as:?}"
        );
        assert_eq!(
            selected(&sources, "guest"),
            if separate { vec![0] } else { vec![] }
        );
        assert_eq!(selected(&sources, "compilationartist"), [2]);
        assert_eq!(crate::sources::to_json(&sources), encoded);
        let restored = crate::sources::from_json(&encoded).unwrap();
        assert_eq!(selected(&restored, "with"), selected(&sources, "with"));
        if mbid == OTHER && name == "Alex Smith" {
            let edge = crate::graph::edges(&catalog, &sources)
                .into_iter()
                .find(|edge| {
                    edge.reference.kind == "credit:performer"
                        && edge.reference.target.resolve(&catalog) == Some(0)
                })
                .unwrap();
            sources.exclude_credit_in(&catalog, edge.reference.clone(), 2);
            assert_eq!(selected(&sources, "with"), [1, 2]);
            assert!(selected(&sources, "guest").is_empty());
            assert!(sources.restore_credit_in(&catalog, &edge.reference));
            assert_eq!(selected(&sources, "with"), [0, 1, 2]);
            for record in &mut sources.records {
                record.confidence = Confidence::matched(42);
            }
            assert!(selected(&sources, "with").is_empty());
            for item in sources.review_items(&catalog) {
                sources
                    .decide(
                        &catalog,
                        &item.id,
                        crate::sources::ReviewDecision::Accepted,
                        3,
                    )
                    .unwrap();
            }
            assert_eq!(selected(&sources, "with"), [0, 1, 2]);
            for item in sources.review_items(&catalog) {
                sources
                    .decide(
                        &catalog,
                        &item.id,
                        crate::sources::ReviewDecision::Rejected,
                        4,
                    )
                    .unwrap();
            }
            assert!(selected(&sources, "with").is_empty());
            assert!(selected(&sources, "guest").is_empty());
        }
    }
}

#[test]
fn manual_collections_freeze_exact_tracks_and_keep_the_rule_for_restoration() {
    let c = catalog();
    let mut d = UserData::default();
    let track = EntityRef::of(&c, EntityKind::Track, 0).unwrap();
    d.entry(LOCAL_USER, &track, 1).loved = true;
    let frozen =
        crate::collections::ManualCollection::freeze("loved", &Context::new(&c, &d, LOCAL_USER))
            .unwrap();
    let document = frozen.encode().unwrap();
    d.entry(LOCAL_USER, &track, 2).loved = false;
    assert!(run(&parse("loved").unwrap(), &Context::new(&c, &d, LOCAL_USER)).is_empty());
    assert_eq!(
        run(
            &parse(&document).unwrap(),
            &Context::new(&c, &d, LOCAL_USER)
        ),
        [0]
    );
    assert_eq!(
        crate::collections::ManualCollection::decode(&document)
            .unwrap()
            .rule
            .as_deref(),
        Some("loved")
    );
    assert!(
        run(
            &parse(&document).unwrap(),
            &Context::new(&Catalog::default(), &d, LOCAL_USER)
        )
        .is_empty()
    );
    assert_eq!(
        crate::collections::ManualCollection::decode(&document)
            .unwrap()
            .tracks
            .len(),
        1
    );
}

#[test]
fn manual_collections_empty_add_remove_and_unavailable_members_never_expand_to_all_tracks() {
    use crate::collections::ManualCollection;
    let c = catalog();
    let d = UserData::default();
    let empty = ManualCollection::default();
    assert!(
        run(
            &parse(&empty.encode().unwrap()).unwrap(),
            &Context::new(&c, &d, LOCAL_USER)
        )
        .is_empty()
    );
    let release = EntityRef::of(&c, EntityKind::Release, c.tracks[0].release_id.unwrap())
        .unwrap()
        .to_token();
    let first = empty.edit(&c, true, &[release.clone(), release]).unwrap();
    assert_eq!(first.tracks.len(), 1);
    let token = first.tracks.first().unwrap().to_token();
    let unavailable = first.edit(&Catalog::default(), false, &[token]).unwrap();
    assert!(unavailable.tracks.is_empty());
    assert!(
        first
            .edit(&c, true, &["track:/not/in/catalog.flac".into()])
            .is_err()
    );
    assert_eq!(first.tracks.len(), 1);
}

#[test]
fn manual_collections_refuse_ambiguous_or_over_budget_documents() {
    use crate::collections::{ManualCollection, PREFIX};
    for text in [
        r#"{"version":2,"tracks":[]}"#,
        r#"{"version":1,"tracks":["artist:any"]}"#,
        r#"{"version":1,"tracks":["track:"]}"#,
        r#"{"version":1,"tracks":["track:/a","track:/a"]}"#,
        r#"{"version":1,"tracks":[],"unknown":true}"#,
    ] {
        assert!(
            ManualCollection::decode(&format!("{PREFIX}{text}")).is_err(),
            "{text}"
        );
    }
    let nested = serde_json::json!({"version":1,"tracks":[],"rule":ManualCollection::default().encode().unwrap()});
    assert!(ManualCollection::decode(&format!("{PREFIX}{nested}")).is_err());
    let big = serde_json::json!({"version":1,"tracks":(0..4097).map(|n|format!("track:/{n}")).collect::<Vec<_>>()});
    assert!(ManualCollection::decode(&format!("{PREFIX}{big}")).is_err());
}

#[test]
fn membership_references_preserve_case_sensitive_folder_identity() {
    let mut catalog = catalog();
    catalog.releases[0].folder = "/case/Album".into();
    catalog.releases[1].folder = "/case/album".into();
    let data = UserData::default();
    let context = Context::new(&catalog, &data, LOCAL_USER);
    let token = EntityRef::of(&catalog, EntityKind::Release, 0)
        .unwrap()
        .to_token();
    assert_eq!(
        run(&parse(&format!("member:=\"{token}\"")).unwrap(), &context),
        vec![0]
    );
}

#[test]
fn m0_audit_exact_track_reference_queries_preserve_punctuation_case_and_member_identity() {
    let scanned: Vec<_> = ["A B", "A-B", "a b"]
        .into_iter()
        .map(|name| {
            let mut tags = crate::tags::RawTags::default();
            tags.insert("title", name);
            tags.insert("artist", "Ensemble");
            tags.insert("album", "Album");
            tags.properties.codec = "flac".into();
            tags.properties.container = "flac".into();
            tags.properties.duration_ms = Some(1000);
            model::ScannedFile {
                path: format!("/music/{name}.flac"),
                size: 1000,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    let directory = crate::store_lock::test_support::Directory::new("exact_query_track_refs");
    let mut failures = Vec::new();
    for image_members in [false, true] {
        let files = if image_members {
            let tags = crate::tags::RawTags {
                data_image: Some(crate::data_image::Metadata {
                    filesystem: "iso9660".into(),
                    entries: scanned
                        .iter()
                        .map(|file| crate::data_image::Entry {
                            chapter: None,
                            path: format!(
                                "Album/{}",
                                std::path::Path::new(&file.path)
                                    .file_name()
                                    .unwrap()
                                    .to_str()
                                    .unwrap()
                            ),
                            size: file.size,
                            tags: file.tags.clone(),
                            cue: None,
                        })
                        .collect(),
                }),
                properties: crate::tags::AudioProperties {
                    codec: "data-image".into(),
                    container: "iso".into(),
                    ..Default::default()
                },
                ..Default::default()
            };
            vec![model::ScannedFile {
                path: "/music/disc.iso".into(),
                size: 100_000,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }]
        } else {
            scanned.clone()
        };
        let built = model::build(files, vec!["/music".into()], 100, &[]);
        let json = crate::store::from_json(&crate::store::to_json(&built))
            .expect("the distinct track source identities form a valid graph");
        let folder = directory
            .path()
            .join(if image_members { "members" } else { "ordinary" });
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join(crate::store::sqlite::FILE);
        crate::store::save_catalog_only(&built, &path).unwrap();
        let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
        for (phase, catalog) in [("built", &built), ("JSON", &json), ("SQLite", &sqlite)] {
            let data = UserData::default();
            let context = Context::new(catalog, &data, LOCAL_USER);
            let references: Vec<_> = (0..3)
                .map(|id| EntityRef::of(catalog, EntityKind::Track, id).unwrap())
                .collect();
            for (id, reference) in references.iter().enumerate() {
                assert_eq!(reference.resolve(catalog), Some(id as Id));
                let expression = format!("ref:=\"{}\"", reference.to_token());
                let selected = run(&parse(&expression).unwrap(), &context);
                if selected != [id as Id] {
                    failures.push(format!("{phase}, members={image_members}, {expression}: {selected:?}, expected [{id}]"));
                }
                assert_eq!(
                    run(
                        &parse(&format!("member:=\"{}\"", reference.to_token())).unwrap(),
                        &context
                    ),
                    [id as Id]
                );
            }
            let a = references[0].to_token();
            let b = references[1].to_token();
            let absent = a.replace("A B", "A_B");
            assert!(
                EntityRef::parse_token(&absent)
                    .unwrap()
                    .resolve(catalog)
                    .is_none()
            );
            for (expression, expected) in [
                (format!("ref:=\"{absent}\""), vec![]),
                (format!("-ref:=\"{a}\""), vec![1, 2]),
                (format!("ref:=\"{a}\" OR ref:=\"{b}\""), vec![0, 1]),
                (format!("ref:=\"{a}\" ref:=\"{b}\""), vec![]),
            ] {
                let actual = run(&parse(&expression).unwrap(), &context);
                if actual != expected {
                    failures.push(format!("{phase}, members={image_members}, {expression}: {actual:?}, expected {expected:?}"));
                }
            }
            // Ref contains remains a text search, and title exact retains text normalization.
            assert_eq!(run(&parse("ref:\"A B\"").unwrap(), &context), [0, 1, 2]);
            assert_eq!(run(&parse("title:=\"A B\"").unwrap(), &context), [0, 1, 2]);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_fractional_second_boundaries_select_the_exact_stored_millisecond() {
    let files = [Some(0), Some(1000), Some(1001), Some(1002), None]
        .into_iter()
        .enumerate()
        .map(|(index, duration)| {
            let mut tags = crate::tags::RawTags::default();
            tags.insert("title", format!("Duration {index}"));
            tags.insert("artist", "Example Player");
            tags.insert("album", "Boundary");
            tags.properties.duration_ms = duration;
            model::ScannedFile {
                path: format!("/music/{index:02}.flac"),
                size: 1000,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    let built = model::build(files, vec!["/music".into()], 42, &[]);
    let json = crate::store::from_json(&crate::store::to_json(&built)).unwrap();
    let directory = crate::store_lock::test_support::Directory::new("fractional_query_duration");
    let path = directory.path().join(crate::store::sqlite::FILE);
    crate::store::save_catalog_only(&built, &path).unwrap();
    let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
    let cases: &[(&str, &[Id])] = &[
        ("duration:1.001", &[2]),
        ("duration:=1.001", &[2]),
        ("length:0:01.001", &[2]),
        ("duration:1.001e0", &[2]),
        ("duration:1001e-3", &[2]),
        ("length:0:1.001e0", &[2]),
        ("duration:>=1.001", &[2, 3]),
        ("duration:>1.001", &[3]),
        ("duration:<=1.001", &[0, 1, 2]),
        ("duration:<1.001", &[0, 1]),
        ("duration:1.001..", &[2, 3]),
        ("duration:..0:01.001", &[0, 1, 2]),
        ("duration:1.001..1.001", &[2]),
        ("duration:0:01.001..0:01.001", &[2]),
        ("-duration:1.001", &[0, 1, 3, 4]),
        ("duration:1.001 OR duration:1.002", &[2, 3]),
        // Genuine sub-millisecond bounds stay between their neighboring integer values.
        ("duration:1.0005..1.0015", &[2]),
        ("duration:<1.0015", &[0, 1, 2]),
        ("duration:>1.0005", &[2, 3]),
        ("duration:0", &[0]),
        ("duration:1e-9999", &[0]),
        ("duration:0e9999", &[0]),
        ("duration:1", &[1]),
        ("duration:>=0", &[0, 1, 2, 3]),
    ];
    let mut failures = Vec::new();
    for (phase, catalog) in [("built", &built), ("JSON", &json), ("SQLite", &sqlite)] {
        let data = UserData::default();
        let context = Context::new(catalog, &data, LOCAL_USER);
        assert_eq!(
            catalog
                .tracks
                .iter()
                .map(|track| track.duration_ms)
                .collect::<Vec<_>>(),
            [Some(0), Some(1000), Some(1001), Some(1002), None]
        );
        for (expression, expected) in cases {
            let actual = run(
                &parse(expression).expect("fractional seconds are valid syntax"),
                &context,
            );
            if actual != *expected {
                failures.push(format!(
                    "{phase}: {expression}: {actual:?}, expected {expected:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_numeric_equality_near_zero_agrees_with_point_ranges_and_boolean_composition() {
    let files = [Some(0), Some(128), None]
        .into_iter()
        .enumerate()
        .map(|(index, bitrate)| {
            let mut tags = crate::tags::RawTags::default();
            tags.insert("title", format!("Song {index}"));
            tags.insert("artist", "Example Player");
            tags.insert("album", "Numeric boundaries");
            tags.properties.bitrate_kbps = bitrate;
            model::ScannedFile {
                path: format!("/music/{index:02}.flac"),
                size: 1000,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    let built = model::build(files, vec!["/music".into()], 42, &[]);
    let json = crate::store::from_json(&crate::store::to_json(&built)).unwrap();
    let directory = crate::store_lock::test_support::Directory::new("numeric_equality_zero");
    let path = directory.path().join(crate::store::sqlite::FILE);
    crate::store::save_catalog_only(&built, &path).unwrap();
    let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
    let mut data = UserData::default();
    data.counts.push(crate::user::PlayCount {
        owner: LOCAL_USER.into(),
        track: EntityRef::of(&built, EntityKind::Track, 1).unwrap(),
        count: 1,
        ..Default::default()
    });
    let cases: &[(&str, &[Id])] = &[
        ("played:1e-16", &[]),
        ("played:=1e-16", &[]),
        ("played:1e-16..1e-16", &[]),
        ("played:>=1e-16 played:<=1e-16", &[]),
        ("played:1e-16 -played:1e-16..1e-16", &[]),
        ("played:1e-16 OR played:1", &[1]),
        ("-played:1e-16", &[0, 1, 2]),
        ("played:0", &[0, 2]),
        ("played:0..0", &[0, 2]),
        ("played:1", &[1]),
        ("played:1..1", &[1]),
        ("played:>=0", &[0, 1, 2]),
        ("played:<1e-16", &[0, 2]),
        ("played:<=1e-16", &[0, 2]),
        ("played:>1e-16", &[1]),
        ("played:>=1e-16", &[1]),
        // Missing properties never satisfy a numeric comparison, even to zero.
        ("bitrate:1e-16", &[]),
        ("bitrate:1e-16..1e-16", &[]),
        ("bitrate:0", &[0]),
        ("bitrate:128", &[1]),
        ("bitrate:>=0", &[0, 1]),
        ("bitrate:>=1e-16 bitrate:<=1e-16", &[]),
        ("-bitrate:1e-16", &[0, 1, 2]),
    ];
    let mut failures = Vec::new();
    for (phase, catalog) in [("built", &built), ("JSON", &json), ("SQLite", &sqlite)] {
        assert_eq!(
            catalog
                .files
                .iter()
                .map(|file| file.properties.bitrate_kbps)
                .collect::<Vec<_>>(),
            [Some(0), Some(128), None]
        );
        let context = Context::new(catalog, &data, LOCAL_USER);
        for (expression, expected) in cases {
            let actual = run(
                &parse(expression).expect("finite nonnegative bounds are valid"),
                &context,
            );
            if actual != *expected {
                failures.push(format!(
                    "{phase}: {expression}: {actual:?}, expected {expected:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_size_queries_distinguish_adjacent_u64_values_in_every_store() {
    let values = [
        9_007_199_254_740_993,
        9_007_199_254_740_992,
        i64::MAX as u64,
        0,
    ];
    let files = values
        .into_iter()
        .enumerate()
        .map(|(index, size)| {
            let mut tags = crate::tags::RawTags::default();
            tags.insert("title", format!("Size {index}"));
            tags.insert("artist", "Example Player");
            tags.insert("album", "Numeric boundaries");
            tags.properties.duration_ms = Some(size);
            model::ScannedFile {
                path: format!("/music/{index:02}.flac"),
                size,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        })
        .collect();
    let built = model::build(files, vec!["/music".into()], 42, &[]);
    let directory = crate::store_lock::test_support::Directory::new("exact_query_size");
    let path = directory.path().join("catalog.json");
    crate::store::save_catalog_only(&built, &path).unwrap();
    let json = crate::store::load_catalog_only(&path);
    let path = directory.path().join(crate::store::sqlite::FILE);
    crate::store::save_catalog_only(&built, &path).unwrap();
    let sqlite = crate::store::load_catalog_only(&path);
    let cases: &[(&str, &[Id])] = &[
        ("size:=9007199254740993", &[0]),
        ("size:9007199254740992..9007199254740993", &[0, 1]),
        ("size:>9007199254740992.5", &[0, 2]),
        ("size:..9.0071992547409925e15", &[1, 3]),
        ("size:9.007199254740993e15", &[0]),
        ("size:9223372036854775807", &[2]),
        ("size:>=9223372036854775808", &[]),
        ("size:<18446744073709551616", &[0, 1, 2, 3]),
        ("size:18446744073709551616", &[]),
        ("size:0e99", &[3]),
        ("size:1e-500", &[]),
    ];
    let mut failures = Vec::new();
    for (phase, catalog) in [
        ("built", Ok(Some(built))),
        ("JSON", json),
        ("SQLite", sqlite),
    ] {
        let Ok(Some(catalog)) = catalog else {
            failures.push(format!(
                "{phase}: reloading the saved catalogue failed: {catalog:?}"
            ));
            continue;
        };
        assert_eq!(
            catalog
                .files
                .iter()
                .map(|file| file.size)
                .collect::<Vec<_>>(),
            values
        );
        let data = UserData::default();
        let context = Context::new(&catalog, &data, LOCAL_USER);
        for (expression, expected) in cases {
            let actual = run(&parse(expression).unwrap(), &context);
            if actual != *expected {
                failures.push(format!(
                    "{phase}: {expression}: {actual:?}, expected {expected:?}"
                ));
            }
        }
        for (key, expected) in [
            ("size", [3, 1, 0, 2]),
            ("size-", [2, 0, 1, 3]),
            ("duration", [3, 1, 0, 2]),
            ("duration-", [2, 0, 1, 3]),
        ] {
            let mut ids = run(&Query::All, &context);
            sort(&mut ids, Sort::parse(key).unwrap(), &context);
            if ids != expected {
                failures.push(format!("{phase}: {key}: {ids:?}, expected {expected:?}"));
            }
        }
    }
    if parse("size:9007199254740993..9007199254740992").is_ok() {
        failures.push("an inverted range was accepted".into());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_lossless_queries_require_an_identified_codec() {
    let mut catalog = catalog();
    catalog.files[0].properties.codec = "  ".into();
    assert!(catalog.files[0].properties.lossless);
    let data = UserData::default();
    assert_eq!(titles("lossless:true", &catalog, &data).len(), 2);
    assert_eq!(
        titles("lossless:false", &catalog, &data),
        titles("-lossless", &catalog, &data)
    );
    assert_eq!(titles("-lossless", &catalog, &data).len(), 1);
}

#[test]
fn m0_audit_local_credited_names_are_known_without_becoming_global_artist_aliases() {
    let mut built = model::build(
        vec![
            model::tests::track(
                "/music/0.flac",
                &[
                    ("title", "Written song"),
                    ("artist", "Lead Player"),
                    ("composer", "Canonical Writer"),
                ],
                1000,
            ),
            model::tests::track(
                "/music/1.flac",
                &[("title", "Other song"), ("artist", "Lead Player")],
                1000,
            ),
        ],
        vec!["/music".into()],
        42,
        &[],
    );
    // The printed name belongs to this relationship, not to the Artist row.
    let composer = built
        .credits
        .iter_mut()
        .find(|credit| credit.role == "composer")
        .unwrap();
    composer.credited_as = Some("Pen Writer".into());
    let writer = composer.artist_id;
    let raw = crate::store::to_json(&built);
    let json = crate::store::from_json(&raw).expect("relationship names are valid retained data");
    assert_eq!(crate::store::to_json(&json), raw);
    let directory = crate::store_lock::test_support::Directory::new("query_local_credit_name");
    let path = directory.path().join(crate::store::sqlite::FILE);
    crate::store::save_catalog_only(&built, &path).unwrap();
    let before_sqlite = std::fs::read(&path).unwrap();
    let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
    let cases: &[(&str, &[Id])] = &[
        ("composer:\"Canonical Writer\"", &[0]),
        ("composer:\"Pen Writer\"", &[0]),
        ("composer:=\"Pen Writer\"", &[0]),
        ("artist:\"Pen Writer\"", &[0]),
        ("performer:\"Pen Writer\"", &[]),
        ("composer:\"Pen Writer\" title:Other", &[]),
        ("composer:\"Pen Writer\" OR title:Other", &[0, 1]),
        ("NOT composer:\"Pen Writer\"", &[1]),
    ];
    let mut failures = Vec::new();
    for (phase, catalog) in [("built", &built), ("JSON", &json), ("SQLite", &sqlite)] {
        let artist = catalog.artist(writer).unwrap();
        assert_eq!(artist.name, "Canonical Writer");
        assert!(artist.aliases.is_empty());
        assert!(catalog.find_artists("Pen Writer").0.is_empty());
        assert_eq!(crate::store::to_json(catalog), raw);
        let data = UserData::default();
        let sources = Sources::default();
        let context = Context::new(catalog, &data, LOCAL_USER).with_sources(&sources);
        for (expression, expected) in cases {
            let query = parse(expression).unwrap();
            assert_eq!(run(&query, &context), *expected, "{phase}: {expression}");
            let unknown = unknown_values(&query, &context);
            if !unknown.is_empty() {
                failures.push(format!(
                    "{phase}: {expression} was rejected as unknown: {unknown:?}"
                ));
            }
        }
        assert_eq!(
            unknown_values(&parse("composer:\"Unknown Writer\"").unwrap(), &context),
            [("artist".into(), "unknown writer".into())]
        );
        assert_eq!(crate::store::to_json(catalog), raw);
    }
    assert_eq!(std::fs::read(path).unwrap(), before_sqlite);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn exact_vocabulary_checks_require_the_full_genre_label_or_credited_name() {
    let catalog = model::build(
        vec![model::tests::track(
            "/music/01.flac",
            &[
                ("title", "One Song"),
                ("album", "One Album"),
                ("artist", "Ensemble"),
                ("genre", "Acid Jazz"),
                ("label", "Blue Note"),
                ("composer", "Nina Simone"),
            ],
            1000,
        )],
        vec!["/music".into()],
        0,
        &[],
    );
    let data = UserData::default();
    let context = Context::new(&catalog, &data, LOCAL_USER);
    for (field, vocabulary, full, partial) in [
        ("genre", "genre", "Acid Jazz", "jazz"),
        ("label", "label", "Blue Note", "note"),
        ("composer", "artist", "Nina Simone", "simone"),
    ] {
        let missing = parse(&format!("{field}:={partial}")).unwrap();
        assert_eq!(
            unknown_values(&missing, &context),
            [(vocabulary.to_owned(), partial.to_owned())]
        );
        for expression in [format!("{field}:{partial}"), format!("{field}:=\"{full}\"")] {
            let query = parse(&expression).unwrap();
            assert!(unknown_values(&query, &context).is_empty(), "{expression}");
            assert_eq!(run(&query, &context), [0], "{expression}");
        }
    }
    let other_role = parse("mainartist:=\"Nina Simone\"").unwrap();
    assert!(unknown_values(&other_role, &context).is_empty());
    assert!(run(&other_role, &context).is_empty());
}

#[test]
fn artist_queries_match_a_printed_edition_credit_only_on_that_edition() {
    let mut built = model::build(
        [
            ("First", "Side One"),
            ("Second", "Side One"),
            ("Elsewhere", "Different Edition"),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (title, album))| {
            model::tests::track(
                &format!("/music/{album}/{index}.flac"),
                &[
                    ("title", title),
                    ("album", album),
                    ("artist", "Canonical Name"),
                    ("albumartist", "Canonical Name"),
                ],
                1000,
            )
        })
        .collect(),
        vec!["/music".into()],
        42,
        &[],
    );
    let edition = built
        .releases
        .iter()
        .find(|row| row.title == "Side One")
        .unwrap();
    let selected: Vec<_> = built
        .tracks
        .iter()
        .filter(|track| track.release_id == Some(edition.id))
        .map(|track| track.id)
        .collect();
    let printed = built
        .credits
        .iter_mut()
        .find(|credit| credit.entity_kind == EntityKind::Release && credit.entity_id == edition.id);
    printed.expect("an edition credit").credited_as = Some("Printed Name".into());

    let raw = crate::store::to_json(&built);
    let json = crate::store::from_json(&raw).unwrap();
    let directory = crate::store_lock::test_support::Directory::new("printed_edition_credit");
    let path = directory.path().join(crate::store::sqlite::FILE);
    crate::store::save_catalog_only(&built, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
    let data = UserData::default();
    for (phase, catalog) in [("built", &built), ("JSON", &json), ("SQLite", &sqlite)] {
        let context = Context::new(catalog, &data, LOCAL_USER);
        for expression in [
            "artist:\"Printed Name\"",
            "artist:=\"Printed Name\"",
            "\"Printed Name\"",
        ] {
            assert_eq!(
                run(&parse(expression).unwrap(), &context),
                selected,
                "{phase}: {expression}"
            );
        }
        let rule = crate::search::collection_expression(
            "Printed Name",
            crate::search::CollectionScope::Tracks,
        )
        .unwrap();
        assert_eq!(run(&parse(&rule).unwrap(), &context), selected);
        assert_eq!(
            run(&parse("artist:=\"Canonical Name\"").unwrap(), &context).len(),
            3
        );
        assert!(catalog.find_artists("Printed Name").0.is_empty());
        assert_eq!(crate::store::to_json(catalog), raw);
    }
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn m0_audit_explicit_catalog_sort_uses_ordinals_after_a_reversed_selection() {
    let built = model::build(
        (0..3)
            .map(|index| {
                model::tests::track(
                    &format!("/music/{index}.flac"),
                    &[("title", "Equal"), ("artist", "Example Player")],
                    1000,
                )
            })
            .collect(),
        vec!["/music".into()],
        42,
        &[],
    );
    let raw = crate::store::to_json(&built);
    let json = crate::store::from_json(&raw).unwrap();
    let directory = crate::store_lock::test_support::Directory::new("explicit_catalog_sort");
    let path = directory.path().join(crate::store::sqlite::FILE);
    crate::store::save_catalog_only(&built, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
    let rule = r#"browse-v1:{"view":"tracks","reverse":true,"mode":"none","years":[0,9999],"alphabet":[0,26],"includeUnknownYear":true,"query":""}"#;
    let parsed = parse(rule).unwrap();
    let cases: &[(&[Id], &[Id], &[Id])] = &[
        (&[2, 1, 0], &[0, 1, 2], &[2, 1, 0]),
        (&[1, 2, 0], &[0, 1, 2], &[2, 1, 0]),
        (&[2, 0], &[0, 2], &[2, 0]),
        (&[2, 0, 2, 1], &[0, 1, 2, 2], &[2, 2, 1, 0]),
        (&[], &[], &[]),
    ];
    let mut failures = Vec::new();
    for (phase, catalog) in [("built", &built), ("JSON", &json), ("SQLite", &sqlite)] {
        let data = UserData::default();
        let context = Context::new(catalog, &data, LOCAL_USER);
        assert_eq!(
            run(&parsed, &context),
            [2, 1, 0],
            "without an explicit sort the rule retains its order"
        );
        for (input, ascending, descending) in cases {
            for (order, expected) in [("catalog", ascending), ("catalog-", descending)] {
                let mut actual = input.to_vec();
                sort(&mut actual, Sort::parse(order).unwrap(), &context);
                if actual.as_slice() != *expected {
                    failures.push(format!(
                        "{phase}: {order} on {input:?}: {actual:?}, expected {expected:?}"
                    ));
                }
            }
        }
        for order in [
            "title",
            "title-",
            "artist",
            "artist-",
            "duration",
            "duration-",
        ] {
            let mut rows = vec![2, 0, 2, 1];
            sort(&mut rows, Sort::parse(order).unwrap(), &context);
            assert_eq!(
                rows,
                [2, 0, 2, 1],
                "ties of {order} retain input order and repetitions"
            );
        }
        assert_eq!(crate::store::to_json(catalog), raw);
    }
    assert_eq!(std::fs::read(path).unwrap(), before);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
