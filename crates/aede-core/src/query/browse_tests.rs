use super::*;
use crate::model::{Artist, Release, Track};
use crate::user::UserData;
use serde_json::json;
fn filters() -> Value {
    json!({"view":"albums","mode":"years","years":[1990,2000],"alphabet":[0,26],"includeUnknownYear":false,"query":""})
}

#[test]
fn country_collections_reuse_the_normalized_sqlite_facet_keys() {
    use crate::{
        model,
        sources::{self, ArtistFacts, Confidence, SourceRecord},
        store,
        store_lock::test_support::Directory,
    };

    let origins = [
        ("Area", Some(" Bretagne "), Some(" ")),
        ("Lowercase", None, Some(" ca ")),
        ("Uppercase", Some("Canada"), Some("CA")),
        ("Unknown", Some(" "), Some(" ")),
        ("Unusable", Some("Invalid\nArea"), None),
    ];
    let mut catalog = model::build(
        origins
            .iter()
            .copied()
            .map(|(artist, _, _)| {
                model::tests::track(
                    &format!("/library/{artist}/opening.flac"),
                    &[
                        ("title", "Opening"),
                        ("album", artist),
                        ("artist", artist),
                        ("albumartist", artist),
                    ],
                    1000,
                )
            })
            .collect(),
        vec!["/library".into()],
        42,
        &[],
    );
    let legacy_mbid = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let mut held = Sources::default();
    for (name, area, code) in origins {
        let artist = catalog
            .artists
            .iter_mut()
            .find(|artist| artist.name == name)
            .unwrap();
        let is_legacy = name == "Lowercase";
        if is_legacy {
            artist.mbid = Some(legacy_mbid.into());
        }
        held.set(SourceRecord {
            key: if is_legacy {
                format!("mbid:{}", legacy_mbid.to_ascii_uppercase())
            } else {
                artist.key.clone()
            },
            source: sources::MUSICBRAINZ.into(),
            source_id: is_legacy.then(|| legacy_mbid.into()),
            confidence: Confidence::Identified,
            fetched_at: 1,
            facts: Facts::Artist(ArtistFacts {
                area: area.map(str::to_owned),
                country_code: code.map(str::to_owned),
                ..Default::default()
            }),
        });
    }

    let directory = Directory::new("country-collection-facets");
    let path = directory.path().join(store::sqlite::FILE);
    store::save_catalog_only(&catalog, &path).unwrap();
    let reader = store::sqlite::browse::Reader::open(&path).unwrap().unwrap();
    let groups = reader.origin_groups(&held).unwrap();
    assert_eq!(groups.len(), 3);
    let data = UserData::default();
    let context = Context::new(&catalog, &data, "owner").with_sources(&held);
    let mut rule = filters();
    rule["view"] = json!("countries");
    rule["mode"] = json!("none");
    rule["includeUnknownYear"] = json!(true);
    for (retained, current, count) in [
        (Some(" Bretagne "), Some("Bretagne"), 1),
        (Some(" ca "), Some("CA"), 2),
        (None, None, 2),
    ] {
        let artists = &groups[&current.map(str::to_owned)];
        assert_eq!(artists.len(), count);
        let expected: BTreeSet<_> = catalog
            .releases
            .iter()
            .filter(|release| {
                release
                    .album_artist_id
                    .is_some_and(|id| artists.contains(&id))
            })
            .flat_map(|release| release.track_ids.iter().copied())
            .collect();
        rule["countries"] = json!([retained]);
        let actual: BTreeSet<_> = tracks(&parse(&rule.to_string()).unwrap(), &context)
            .into_iter()
            .collect();
        assert_eq!(actual, expected, "{retained:?}");
    }
    for invalid in ["Invalid\nArea", "", " \u{00a0} "] {
        rule["countries"] = json!([invalid]);
        assert!(parse(&rule.to_string()).is_err(), "{invalid:?}");
    }

    // The competing identity is outside the principal-artist facet graph.
    // Indexed resolution still has to see it and refuse the legacy key.
    let legacy_artist = catalog
        .artists
        .iter()
        .find(|artist| artist.name == "Lowercase")
        .unwrap()
        .id;
    let mut ambiguous = catalog;
    ambiguous.artists.push(Artist {
        id: ambiguous.artists.len() as _,
        key: "guest".into(),
        name: "Guest".into(),
        mbid: Some(legacy_mbid.to_ascii_uppercase()),
        ..Default::default()
    });
    let ambiguous_directory = Directory::new("ambiguous-country-facet");
    let path = ambiguous_directory.path().join(store::sqlite::FILE);
    store::save_catalog_only(&ambiguous, &path).unwrap();
    let reader = store::sqlite::browse::Reader::open(&path).unwrap().unwrap();
    let groups = reader.origin_groups(&held).unwrap();
    assert_eq!(groups[&Some("CA".into())].len(), 1);
    assert!(groups[&None].contains(&legacy_artist));
}

#[test]
fn m2_sqlite_audit_artist_collections_keep_the_sort_name_initial_selected_in_browse() {
    use crate::{
        model,
        sources::{self, ArtistFacts, Confidence, Facts, SourceRecord, Sources},
        store,
        store_lock::test_support::Directory,
    };

    let catalog = model::build(
        [
            ("Blue Album", "The Blue Players", "Folk"),
            ("Other Album", "Elsewhere", "Jazz"),
        ]
        .into_iter()
        .map(|(album, artist, genre)| {
            model::tests::track(
                &format!("/library/{album}/opening.flac"),
                &[
                    ("title", "Opening"),
                    ("album", album),
                    ("artist", "Solo Guest"),
                    ("albumartist", artist),
                    ("genre", genre),
                    ("date", "1995"),
                ],
                1000,
            )
        })
        .collect(),
        vec!["/library".into()],
        42,
        &[],
    );
    let artist = catalog
        .artists
        .iter()
        .find(|row| row.name == "The Blue Players")
        .unwrap();
    assert_eq!(artist.sort_name, "Blue Players, The");
    let album = catalog
        .releases
        .iter()
        .find(|row| row.title == "Blue Album")
        .unwrap();
    let expected_tracks = album.track_ids.clone();
    let directory = Directory::new("artist-collection-initials");
    let path = directory.path().join(store::sqlite::FILE);
    store::save_catalog_only(&catalog, &path).unwrap();
    let reader = store::sqlite::browse::Reader::open(&path).unwrap().unwrap();
    let data = UserData::default();

    for (manual_sort, selected_initial) in [
        (None, 2),
        (Some("Zed Players"), 26),
        (Some(".Zed Players"), 26),
        (Some("The Zed Players"), 26),
        (Some("?"), 0),
    ] {
        let mut sources = Sources::default();
        if let Some(sort_name) = manual_sort {
            sources.set(SourceRecord {
                key: artist.key.clone(),
                source: sources::ARTIST_DISPLAY.into(),
                source_id: None,
                confidence: Confidence::Identified,
                fetched_at: 1,
                facts: Facts::Artist(ArtistFacts {
                    sort_name: Some(sort_name.into()),
                    ..Default::default()
                }),
            });
        }
        let context = Context::new(&catalog, &data, "alice").with_sources(&sources);
        let displayed = reader
            .select_artists(
                0,
                10,
                &store::sqlite::browse::Selection {
                    by_name: true,
                    principal: true,
                    artist_display: Some(&sources),
                    alphabet: Some((selected_initial, selected_initial)),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(displayed.ids, [artist.id]);

        for view in ["artists", "countries", "genres"] {
            let mut rule = filters();
            rule["view"] = json!(view);
            rule["mode"] = json!("alphabet");
            if view == "countries" {
                rule["countries"] = json!([null]);
            } else if view == "genres" {
                rule["genres"] = json!(["Folk"]);
            }
            for initial in [selected_initial, 20] {
                rule["alphabet"] = json!([initial, initial]);
                let expected = if initial == selected_initial {
                    expected_tracks.clone()
                } else {
                    Vec::new()
                };
                assert_eq!(
                    tracks(&parse(&rule.to_string()).unwrap(), &context),
                    expected,
                    "{view}: retained sort={manual_sort:?}, initial={initial}"
                );
            }
            // Hiding the alphabet rail must not retain its last interval.
            rule["mode"] = json!("years");
            let selected = tracks(&parse(&rule.to_string()).unwrap(), &context);
            assert!(selected.iter().all(|id| catalog.track(*id).is_some()));
            assert_eq!(selected.len(), if view == "genres" { 1 } else { 2 });
        }
    }
    assert_eq!(artist.name, "The Blue Players");
    assert_eq!(artist.sort_name, "Blue Players, The");
}

#[test]
fn saved_composer_search_follows_recording_and_work_credits() {
    use crate::model::{Credit, Recording, Work};

    let data = UserData::default();
    let mut rule = filters();
    rule["view"] = json!("composers");
    rule["composers"] = json!(["artist:writer"]);
    let catalog = Catalog {
        artists: vec![Artist {
            id: 0,
            name: "Writer".into(),
            key: "writer".into(),
            aliases: vec!["L’Inconnu".into()],
            ..Default::default()
        }],
        releases: vec![Release {
            id: 0,
            title: "First edition".into(),
            year: Some(1995),
            track_ids: vec![0, 1],
            ..Default::default()
        }],
        tracks: (0..2)
            .map(|id| Track {
                id,
                recording_id: id,
                release_id: Some(0),
                ..Default::default()
            })
            .collect(),
        recordings: vec![
            Recording {
                id: 0,
                track_ids: vec![0],
                work_ids: vec![0],
                ..Default::default()
            },
            Recording {
                id: 1,
                track_ids: vec![1],
                ..Default::default()
            },
        ],
        works: vec![Work {
            id: 0,
            mbid: "work-reference".into(),
            recording_ids: vec![0],
            ..Default::default()
        }],
        ..Default::default()
    };
    for kind in [EntityKind::Recording, EntityKind::Work] {
        let mut catalog = catalog.clone();
        catalog.credits = vec![Credit {
            artist_id: 0,
            entity_kind: kind,
            entity_id: 0,
            role: "composer".into(),
            credited_as: None,
            attributes: vec![],
            began: None,
            ended: None,
            order: None,
            source: "tags".into(),
            source_id: None,
        }];
        let context = Context::new(&catalog, &data, "owner");
        for (term, expected) in [
            ("Writer", &[0, 1][..]),
            ("Inconnu", &[0, 1]),
            ("Other", &[]),
        ] {
            rule["query"] = json!(term);
            assert_eq!(
                tracks(&parse(&rule.to_string()).unwrap(), &context),
                expected,
                "{kind:?}: {term}"
            );
        }
    }
}

#[test]
fn m2_sqlite_audit_artist_collections_search_the_projected_manual_names() {
    use crate::{
        model,
        sources::{self, ArtistFacts, Confidence, Facts, SourceRecord, Sources},
        store,
        store_lock::test_support::Directory,
    };

    let catalog = model::build(
        vec![model::tests::track(
            "/library/album/opening.flac",
            &[
                ("title", "Opening"),
                ("album", "Blue Album"),
                ("artist", "The Blue Players"),
            ],
            1000,
        )],
        vec!["/library".into()],
        42,
        &[],
    );
    let artist = &catalog.artists[0];
    let mut sources = Sources::default();
    sources.set(SourceRecord {
        key: artist.key.clone(),
        source: sources::ARTIST_DISPLAY.into(),
        source_id: None,
        confidence: Confidence::Identified,
        fetched_at: 1,
        facts: Facts::Artist(ArtistFacts {
            sort_name: Some("Zed Players".into()),
            aliases: vec!["Quiet Stage".into()],
            ..Default::default()
        }),
    });
    let directory = Directory::new("artist-collection-display-search");
    let path = directory.path().join(store::sqlite::FILE);
    store::save_catalog_only(&catalog, &path).unwrap();
    let reader = store::sqlite::browse::Reader::open(&path).unwrap().unwrap();
    assert_eq!(
        reader
            .select_artists(
                0,
                10,
                &store::sqlite::browse::Selection {
                    query: "Zed Players",
                    principal: true,
                    artist_display: Some(&sources),
                    ..Default::default()
                },
            )
            .unwrap()
            .ids,
        [artist.id]
    );
    let data = UserData::default();
    for projected in [true, false] {
        let context = Context::new(&catalog, &data, "alice");
        let context = if projected {
            context.with_sources(&sources)
        } else {
            context
        };
        for view in ["artists", "countries", "genres"] {
            for query in [
                "Zed Players",
                "Quiet Stage",
                "The Blue Players",
                "Unrelated",
            ] {
                let mut rule = filters();
                rule["view"] = json!(view);
                rule["mode"] = json!("none");
                rule["query"] = json!(query);
                let expected = if query == "The Blue Players"
                    || (projected && matches!(query, "Zed Players" | "Quiet Stage"))
                {
                    vec![catalog.tracks[0].id]
                } else {
                    Vec::new()
                };
                assert_eq!(
                    tracks(&parse(&rule.to_string()).unwrap(), &context),
                    expected,
                    "{view}: projected={projected}, query={query}"
                );
            }
        }
    }
    assert_eq!(artist.name, "The Blue Players");
    assert_eq!(artist.sort_name, "Blue Players, The");
    assert!(artist.aliases.is_empty());

    // A catalogue alias can come from another album: the canonical album's
    // raw tags cannot substitute for keeping that alias in artist search.
    let catalog = model::build(
        [
            ("Blue Album", "The Blue Players"),
            ("Alias Album", "Blue Ensemble"),
        ]
        .into_iter()
        .map(|(album, artist)| {
            model::tests::track(
                &format!("/library/{album}/opening.flac"),
                &[("title", "Opening"), ("album", album), ("artist", artist)],
                1000,
            )
        })
        .collect(),
        vec!["/library".into()],
        42,
        &[model::identity::Chosen {
            spelling: crate::text::normalize("Blue Ensemble"),
            filed_as: crate::text::normalize("The Blue Players"),
        }],
    );
    assert_eq!(catalog.artists.len(), 1);
    assert_eq!(catalog.releases.len(), 2);
    let artist = &catalog.artists[0];
    assert!(
        catalog
            .releases
            .iter()
            .all(|release| release.album_artist_id == Some(artist.id))
    );
    let original_name = artist.name.clone();
    let original_sort_name = artist.sort_name.clone();
    assert_eq!(artist.aliases, ["blue ensemble"]);
    let expected_tracks: Vec<_> = catalog
        .releases
        .iter()
        .flat_map(|release| release.track_ids.iter().copied())
        .collect();
    assert_eq!(expected_tracks.len(), 2);
    let directory = Directory::new("artist-collection-graph-alias-search");
    let path = directory.path().join(store::sqlite::FILE);
    store::save_catalog_only(&catalog, &path).unwrap();
    let reader = store::sqlite::browse::Reader::open(&path).unwrap().unwrap();
    assert_eq!(
        reader
            .select_artists(
                0,
                10,
                &store::sqlite::browse::Selection {
                    query: "blue ensemble",
                    principal: true,
                    artist_display: Some(&sources),
                    ..Default::default()
                },
            )
            .unwrap()
            .ids,
        [artist.id]
    );
    for projected in [false, true] {
        let context = Context::new(&catalog, &data, "alice");
        let context = if projected {
            context.with_sources(&sources)
        } else {
            context
        };
        for view in ["artists", "countries", "genres"] {
            for query in ["Blue Ensemble", "Zed Players", "Quiet Stage"] {
                let mut rule = filters();
                rule["view"] = json!(view);
                rule["mode"] = json!("none");
                rule["query"] = json!(query);
                let expected = if query == "Blue Ensemble" || projected {
                    expected_tracks.clone()
                } else {
                    Vec::new()
                };
                assert_eq!(
                    tracks(&parse(&rule.to_string()).unwrap(), &context),
                    expected,
                    "{view}: retained graph alias, projected={projected}, query={query}"
                );
            }
        }
    }
    assert_eq!(artist.name, original_name);
    assert_eq!(artist.sort_name, original_sort_name);
    assert_eq!(artist.aliases, ["blue ensemble"]);
}

#[test]
fn dynamic_filters_accept_future_releases_and_hidden_rails_do_not_filter() {
    let mut c = Catalog {
        artists: vec![Artist {
            id: 0,
            name: "Ensemble".into(),
            ..Default::default()
        }],
        releases: vec![Release {
            id: 0,
            title: "First".into(),
            year: Some(1995),
            album_artist_id: Some(0),
            track_ids: vec![0],
            ..Default::default()
        }],
        tracks: vec![Track {
            id: 0,
            release_id: Some(0),
            ..Default::default()
        }],
        ..Default::default()
    };
    let d = UserData::default();
    let f = parse(&filters().to_string()).unwrap();
    assert_eq!(tracks(&f, &Context::new(&c, &d, "owner")), vec![0]);
    let mut release = c.releases[0].clone();
    release.id = 1;
    release.track_ids = vec![1];
    c.releases.push(release);
    c.tracks.push(Track {
        id: 1,
        release_id: Some(1),
        ..Default::default()
    });
    assert_eq!(tracks(&f, &Context::new(&c, &d, "owner")), vec![0, 1]);
    let mut v = filters();
    v["years"] = json!([0, 0]);
    v["alphabet"] = json!([26, 26]);
    v["mode"] = json!("none");
    assert_eq!(
        tracks(
            &parse(&v.to_string()).unwrap(),
            &Context::new(&c, &d, "owner")
        ),
        vec![0, 1]
    );
    v["mode"] = json!("alphabet");
    assert!(
        tracks(
            &parse(&v.to_string()).unwrap(),
            &Context::new(&c, &d, "owner")
        )
        .is_empty()
    );
}
#[test]
fn malformed_filters_and_unknown_fields_are_refused() {
    for (key, value) in [
        ("years", json!([2000, 1990])),
        ("alphabet", json!([0, 27])),
        ("view", json!("history")),
        ("country", json!("US")),
        ("includeUnknownYear", Value::Null),
    ] {
        let mut v = filters();
        v[key] = value;
        assert!(parse(&v.to_string()).is_err(), "{key}");
    }
}

#[test]
fn a_saved_browse_query_rejects_duplicate_fields_including_escaped_keys() {
    let valid = filters().to_string();
    let prefix = valid.strip_suffix('}').unwrap();
    assert!(crate::query::parse(&format!("browse-v1:{valid}")).is_ok());
    for key in ["mode", r"\u006dode"] {
        let input = format!(r#"browse-v1:{prefix},"{key}":"none"}}"#);
        let result = crate::query::parse(&input);
        assert!(result.is_err(), "accepted two mode values: {input}");
    }
}

#[test]
fn extra_conditions_intersect_the_browsing_selection_in_its_original_order() {
    let c = Catalog {
        releases: vec![
            Release {
                id: 0,
                year: Some(1995),
                track_ids: vec![2, 1, 0],
                ..Default::default()
            },
            Release {
                id: 1,
                year: Some(2005),
                track_ids: vec![3],
                ..Default::default()
            },
        ],
        tracks: ["First", "Excluded", "Third", "First"]
            .into_iter()
            .enumerate()
            .map(|(id, title)| Track {
                id: id as Id,
                title: title.into(),
                release_id: Some(if id == 3 { 1 } else { 0 }),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let d = UserData::default();
    let context = Context::new(&c, &d, "owner");
    let mut v = filters();
    let original = tracks(&parse(&v.to_string()).unwrap(), &context);
    assert_eq!(original.len(), 3);
    v["criteria"] = json!("title:First OR title:Third");
    assert_eq!(
        tracks(&parse(&v.to_string()).unwrap(), &context),
        original
            .into_iter()
            .filter(|id| *id != 1)
            .collect::<Vec<_>>()
    );
    for invalid in [
        json!(7),
        json!(""),
        json!(format!("browse-v1:{}", filters())),
    ] {
        v["criteria"] = invalid;
        assert!(parse(&v.to_string()).is_err());
    }
}

#[test]
fn multiple_genres_are_a_bounded_union_and_legacy_genre_remains_supported() {
    let mut value = filters();
    value["genres"] = json!(["Metal", "Rock"]);
    assert!(parse(&value.to_string()).is_ok());
    value["genres"] = json!([""]);
    assert!(parse(&value.to_string()).is_err());
    value["genres"] = json!([42]);
    assert!(parse(&value.to_string()).is_err());
    value["genres"] = json!(vec!["Rock"; 257]);
    assert!(parse(&value.to_string()).is_err());
    value.as_object_mut().unwrap().remove("genres");
    value["genre"] = json!("Rock");
    assert!(parse(&value.to_string()).is_ok());
}

#[test]
fn genre_union_includes_each_matching_artist_and_still_intersects_countries() {
    use crate::model::{EntityKind, Genre, GenreLink};
    let c = Catalog {
        artists: vec![
            Artist {
                id: 0,
                name: "First ensemble".into(),
                ..Default::default()
            },
            Artist {
                id: 1,
                name: "Second ensemble".into(),
                ..Default::default()
            },
        ],
        releases: vec![
            Release {
                id: 0,
                title: "First".into(),
                year: Some(1995),
                album_artist_id: Some(0),
                track_ids: vec![0],
                ..Default::default()
            },
            Release {
                id: 1,
                title: "Second".into(),
                year: Some(1996),
                album_artist_id: Some(1),
                track_ids: vec![1],
                ..Default::default()
            },
        ],
        tracks: vec![
            Track {
                id: 0,
                release_id: Some(0),
                ..Default::default()
            },
            Track {
                id: 1,
                release_id: Some(1),
                ..Default::default()
            },
        ],
        genres: vec![
            Genre {
                id: 0,
                name: "Metal".into(),
                key: "metal".into(),
            },
            Genre {
                id: 1,
                name: "Rock".into(),
                key: "rock".into(),
            },
        ],
        genre_links: vec![
            GenreLink {
                genre_id: 0,
                entity_kind: EntityKind::Release,
                entity_id: 0,
            },
            GenreLink {
                genre_id: 1,
                entity_kind: EntityKind::Release,
                entity_id: 1,
            },
        ],
        ..Default::default()
    };
    let data = UserData::default();
    let context = Context::new(&c, &data, "owner");
    let mut value = filters();
    value["genres"] = json!(["Metal", "Rock"]);
    assert_eq!(
        tracks(&parse(&value.to_string()).unwrap(), &context),
        vec![0, 1]
    );
    value["genres"] = json!(["Rock"]);
    assert_eq!(
        tracks(&parse(&value.to_string()).unwrap(), &context),
        vec![1]
    );
    value["countries"] = json!(["FR"]);
    assert!(tracks(&parse(&value.to_string()).unwrap(), &context).is_empty());
}

#[test]
fn personal_browsing_uses_only_direct_album_ratings_and_favourites() {
    let c = Catalog {
        artists: vec![
            Artist {
                id: 0,
                name: "Ensemble".into(),
                key: "ensemble".into(),
                ..Default::default()
            },
            Artist {
                id: 1,
                name: "Guest".into(),
                key: "guest".into(),
                ..Default::default()
            },
        ],
        releases: (0..3)
            .map(|id| Release {
                id,
                title: format!("Edition {id}"),
                year: Some(1995),
                album_artist_id: Some(if id == 2 { 1 } else { 0 }),
                track_ids: vec![id],
                ..Default::default()
            })
            .collect(),
        tracks: (0..3)
            .map(|id| Track {
                id,
                release_id: Some(id),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let mut data = UserData::default();
    let artist = EntityRef::of(&c, EntityKind::Artist, 0).unwrap();
    let release = EntityRef::of(&c, EntityKind::Release, 2).unwrap();
    data.entry("owner", &artist, 1).rating = Some(4);
    data.entry("other", &release, 1).rating = Some(3);
    let mut value = filters();
    value["view"] = json!("rated");
    value["ratings"] = json!([2, 4]);
    let f = parse(&value.to_string()).unwrap();
    assert_eq!(
        tracks(&f, &Context::new(&c, &data, "owner")),
        Vec::<Id>::new()
    );
    assert_eq!(tracks(&f, &Context::new(&c, &data, "other")), vec![2]);
    data.entry("owner", &release, 2).rating = Some(3);
    assert_eq!(tracks(&f, &Context::new(&c, &data, "owner")), vec![2]);
    data.entry("owner", &artist, 3).rating = Some(5);
    assert_eq!(tracks(&f, &Context::new(&c, &data, "owner")), vec![2]);
    value["view"] = json!("favourites");
    value.as_object_mut().unwrap().remove("ratings");
    let f = parse(&value.to_string()).unwrap();
    assert!(tracks(&f, &Context::new(&c, &data, "owner")).is_empty());
    data.entry("owner", &artist, 4).loved = true;
    assert_eq!(
        tracks(&f, &Context::new(&c, &data, "owner")),
        Vec::<Id>::new()
    );
    data.entry("owner", &release, 5).loved = true;
    assert_eq!(tracks(&f, &Context::new(&c, &data, "owner")), vec![2]);
}
#[test]
fn rating_collection_bounds_are_strict_and_never_ignored() {
    for bounds in [
        json!([0, 5]),
        json!([2, 6]),
        json!([4, 2]),
        json!([2]),
        json!([2.5, 4]),
        Value::Null,
    ] {
        let mut v = filters();
        v["view"] = json!("rated");
        v["ratings"] = bounds;
        assert!(parse(&v.to_string()).is_err());
    }
    let mut v = filters();
    v["view"] = json!("rated");
    assert!(parse(&v.to_string()).is_err());
    v["view"] = json!("albums");
    v["ratings"] = json!([1, 5]);
    assert!(parse(&v.to_string()).is_err());
}

#[test]
fn tagged_collections_follow_owner_artist_album_and_track_tags_without_guest_inheritance() {
    let c = Catalog {
        artists: (0..2)
            .map(|id| Artist {
                id,
                key: format!("artist-{id}"),
                ..Default::default()
            })
            .collect(),
        releases: (0..3)
            .map(|id| Release {
                id,
                key: format!("release-{id}"),
                title: format!("Edition {id}"),
                album_artist_id: Some(if id == 0 { 0 } else { 1 }),
                track_ids: vec![id * 2, id * 2 + 1],
                ..Default::default()
            })
            .collect(),
        files: (0..7)
            .map(|id| crate::model::AudioFile {
                id,
                path: format!("/music/track-{id}.flac"),
                ..Default::default()
            })
            .collect(),
        tracks: (0..7)
            .map(|id| Track {
                id,
                file_id: id,
                release_id: (id < 6).then_some(id / 2),
                ..Default::default()
            })
            .collect(),
        credits: vec![crate::model::Credit {
            artist_id: 0,
            entity_kind: EntityKind::Track,
            entity_id: 4,
            role: "featured".into(),
            credited_as: None,
            attributes: vec![],
            began: None,
            ended: None,
            order: None,
            source: "tags".into(),
            source_id: None,
        }],
        ..Default::default()
    };
    let mut data = UserData::default();
    let artist = EntityRef::of(&c, EntityKind::Artist, 0).unwrap();
    let album = EntityRef::of(&c, EntityKind::Release, 1).unwrap();
    let track = EntityRef::of(&c, EntityKind::Track, 4).unwrap();
    let orphan = EntityRef::of(&c, EntityKind::Track, 6).unwrap();
    data.entry("owner", &artist, 1)
        .tags
        .insert("Énergie".into());
    data.entry("owner", &album, 1).tags.insert("Calme".into());
    data.entry("owner", &track, 1).tags.insert("Calme".into());
    data.entry("owner", &orphan, 1).tags.insert("Calme".into());
    data.entry("other", &album, 1).tags.insert("Énergie".into());
    let mut v = filters();
    v["view"] = json!("tags");
    v["mode"] = json!("none");
    v["tags"] = json!(["energie"]);
    let f = parse(&v.to_string()).unwrap();
    assert_eq!(tracks(&f, &Context::new(&c, &data, "owner")), vec![0, 1]);
    assert_eq!(tracks(&f, &Context::new(&c, &data, "other")), vec![2, 3]);
    v["tags"] = json!(["energie", "calme"]);
    let f = parse(&v.to_string()).unwrap();
    assert_eq!(
        tracks(&f, &Context::new(&c, &data, "owner")),
        vec![0, 1, 2, 3, 4, 6]
    );
    v["tags"] = json!([]);
    v["query"] = json!("alm");
    let f = parse(&v.to_string()).unwrap();
    assert_eq!(
        tracks(&f, &Context::new(&c, &data, "owner")),
        vec![2, 3, 4, 6]
    );
    data.entry("owner", &album, 2).tags.clear();
    assert_eq!(tracks(&f, &Context::new(&c, &data, "owner")), vec![4, 6]);
}

#[test]
fn tag_collection_payloads_are_bounded_and_cannot_be_silently_ignored() {
    let mut v = filters();
    v["view"] = json!("tags");
    v["mode"] = json!("none");
    for tags in [
        Value::Null,
        json!("music"),
        json!([""]),
        json!([" "]),
        json!([5]),
        json!(["a".repeat(257)]),
        json!(vec!["a"; 101]),
    ] {
        v["tags"] = tags;
        assert!(parse(&v.to_string()).is_err());
    }
    v["tags"] = json!(["music"]);
    v["view"] = json!("albums");
    assert!(parse(&v.to_string()).is_err());
    v["view"] = json!("tags");
    v.as_object_mut().unwrap().remove("tags");
    assert!(parse(&v.to_string()).is_err());
}

#[test]
fn label_collections_keep_stable_membership_and_include_future_matching_editions() {
    use crate::model::Label;
    let mut c = Catalog {
        labels: vec![Label {
            id: 0,
            name: "Test Label".into(),
            key: "test-label".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let d = UserData::default();
    let mut value = filters();
    value["view"] = json!("label");
    value["label"] = json!(EntityRef::of(&c, EntityKind::Label, 0).unwrap().to_token());
    let f = parse(&value.to_string()).unwrap();
    for id in 0..3 {
        c.releases.push(Release {
            id,
            title: "First".into(),
            year: Some(if id == 2 { 2010 } else { 1995 }),
            track_ids: vec![id],
            label_ids: if id == 1 { vec![] } else { vec![0] },
            ..Default::default()
        });
    }
    assert_eq!(tracks(&f, &Context::new(&c, &d, "owner")), vec![0]);
    c.releases.push(Release {
        id: 3,
        title: "Future addition".into(),
        year: Some(1997),
        track_ids: vec![3],
        label_ids: vec![0],
        ..Default::default()
    });
    assert_eq!(tracks(&f, &Context::new(&c, &d, "owner")), vec![0, 3]);
    c.labels.clear();
    assert!(tracks(&f, &Context::new(&c, &d, "owner")).is_empty());
    value["label"] = json!("artist:other");
    assert!(parse(&value.to_string()).is_err());
    value.as_object_mut().unwrap().remove("label");
    assert!(parse(&value.to_string()).is_err());
    value["view"] = json!("albums");
    value["label"] = json!("label:test-label");
    assert!(parse(&value.to_string()).is_err());
}

#[test]
fn track_filters_keep_individual_membership_unknown_years_and_numeric_order() {
    let mut c = Catalog {
        releases: vec![Release {
            id: 0,
            title: "Shared album".into(),
            year: Some(1995),
            track_ids: vec![0, 1],
            ..Default::default()
        }],
        tracks: vec![
            Track {
                id: 0,
                title: "Alpha".into(),
                release_id: Some(0),
                ..Default::default()
            },
            Track {
                id: 1,
                title: "Beta".into(),
                release_id: Some(0),
                ..Default::default()
            },
            Track {
                id: 2,
                title: "Albumless".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let data = UserData::default();
    let mut value = filters();
    value["view"] = json!("tracks");
    value["query"] = json!("Alpha");
    let selected = |c: &Catalog, v: &Value| {
        tracks(
            &parse(&v.to_string()).unwrap(),
            &Context::new(c, &data, "owner"),
        )
    };
    assert_eq!(selected(&c, &value), vec![0]);
    value["query"] = json!("");
    value["mode"] = json!("both");
    value["alphabet"] = json!([1, 1]);
    assert_eq!(selected(&c, &value), vec![0]);
    value["includeUnknownYear"] = json!(true);
    assert_eq!(selected(&c, &value), vec![0, 2]);
    value["reverse"] = json!(true);
    assert_eq!(selected(&c, &value), vec![2, 0]);
    c.tracks.push(Track {
        id: 3,
        title: "Another".into(),
        release_id: Some(0),
        ..Default::default()
    });
    assert_eq!(selected(&c, &value), vec![3, 2, 0]);
    c.releases[0].year = Some(0);
    assert_eq!(selected(&c, &value), vec![3, 2, 0]);
    value["includeUnknownYear"] = json!(false);
    assert!(selected(&c, &value).is_empty());
    value["reverse"] = json!("yes");
    assert!(parse(&value.to_string()).is_err());
}

#[test]
fn composer_collections_select_whole_editions_by_exact_credit_and_year() {
    let mut c = Catalog {
        artists: vec![Artist {
            id: 0,
            key: "writer".into(),
            name: "Writer".into(),
            ..Default::default()
        }],
        releases: vec![Release {
            id: 0,
            key: "first".into(),
            title: "First".into(),
            year: Some(1995),
            track_ids: vec![0, 1],
            ..Default::default()
        }],
        tracks: vec![
            Track {
                id: 0,
                release_id: Some(0),
                ..Default::default()
            },
            Track {
                id: 1,
                release_id: Some(0),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let d = UserData::default();
    let mut f = filters();
    f["view"] = json!("composers");
    f["composers"] = json!(["artist:writer"]);
    let rule = parse(&f.to_string()).unwrap();
    assert!(tracks(&rule, &Context::new(&c, &d, "owner")).is_empty());
    c.credits.push(crate::model::Credit {
        artist_id: 0,
        entity_kind: EntityKind::Track,
        entity_id: 0,
        role: "composer".into(),
        credited_as: None,
        attributes: vec![],
        began: None,
        ended: None,
        order: None,
        source: "tags".into(),
        source_id: None,
    });
    assert_eq!(tracks(&rule, &Context::new(&c, &d, "owner")), [0, 1]);
    f["composers"] = json!(["artist:absent"]);
    assert!(
        tracks(
            &parse(&f.to_string()).unwrap(),
            &Context::new(&c, &d, "owner")
        )
        .is_empty()
    );
    f["composers"] = json!([]);
    assert_eq!(
        tracks(
            &parse(&f.to_string()).unwrap(),
            &Context::new(&c, &d, "owner")
        ),
        [0, 1]
    );
    f["years"] = json!([2000, 2020]);
    assert!(
        tracks(
            &parse(&f.to_string()).unwrap(),
            &Context::new(&c, &d, "owner")
        )
        .is_empty()
    );
    for invalid in [
        json!(["release:first"]),
        json!([42]),
        json!(vec!["artist:writer"; 101]),
    ] {
        f["composers"] = invalid;
        assert!(parse(&f.to_string()).is_err());
    }
    f["view"] = json!("albums");
    f["composers"] = json!([]);
    assert!(parse(&f.to_string()).is_err());
}

#[test]
fn boxsets_select_whole_multidisc_editions_including_compilations_and_keep_filters() {
    let mut catalog = Catalog::default();
    for (id, discs, compilation) in [
        (0, vec![None], false),
        (1, vec![Some(1), Some(2)], false),
        (2, vec![Some(4)], false),
        (3, vec![Some(1), Some(3)], true),
    ] {
        let mut release = Release {
            id,
            title: format!("Edition {id}"),
            year: Some(1995 + id),
            is_compilation: compilation,
            ..Default::default()
        };
        for disc_no in discs {
            let track_id = catalog.tracks.len() as Id;
            catalog.tracks.push(Track {
                id: track_id,
                release_id: Some(id),
                disc_no,
                ..Default::default()
            });
            release.track_ids.push(track_id);
        }
        catalog.releases.push(release);
    }
    let data = UserData::default();
    let context = Context::new(&catalog, &data, "owner");
    let mut value = filters();
    value["view"] = json!("boxsets");
    assert_eq!(
        tracks(&parse(&value.to_string()).unwrap(), &context),
        vec![1, 2, 4, 5]
    );
    value["years"] = json!([1998, 2000]);
    assert_eq!(
        tracks(&parse(&value.to_string()).unwrap(), &context),
        vec![4, 5]
    );
}
