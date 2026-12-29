use super::*;
use crate::args::Args;

fn expression(words: &[&str]) -> String {
    let args = Args::parse(words.iter().map(|w| w.to_string()));
    album_filter_expression(&args)
}

#[test]
fn sorted_inventories_measure_each_row_once_before_tie_breaking() {
    for (descending, expected) in [(false, ["A", "C", "B", "D"]), (true, ["B", "D", "A", "C"])] {
        let mut rows = [("C", 10), ("B", 20), ("D", 20), ("A", 10)];
        let calls = std::cell::Cell::new(0);
        put_in_order(&mut rows, (Order::Size, descending), |&(name, size)| {
            calls.set(calls.get() + 1);
            (name.into(), String::new(), 0, 0, 0, size, 0)
        });
        assert_eq!(rows.map(|(name, _)| name), expected);
        assert_eq!(calls.get(), rows.len());
    }
}

#[test]
fn tied_year_export_totals_keep_numeric_chronological_order() {
    use aede_core::{json, model, store};

    let output = aede_core::copy::TemporaryOutput::new(
        &std::env::temp_dir().join("aede-year-count-ties.json"),
    )
    .unwrap();
    let directory = output.path().parent().unwrap();
    let catalog = model::Catalog {
        releases: [1990, 10001, 999]
            .into_iter()
            .enumerate()
            .map(|(id, year)| model::Release {
                id: id as Id,
                title: format!("Edition {year}"),
                year: Some(year),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    store::save_catalog_only(&catalog, &store::catalog_path(directory)).unwrap();
    for sort in ["albums", "albums-", "duration-", "size"] {
        let args = Args::parse([
            "years".into(),
            "--json".into(),
            format!("--sort={sort}"),
            format!("--data={}", directory.display()),
            format!("--output={}", output.path().display()),
        ]);
        list_years(&args).unwrap();
        let result = json::parse(&std::fs::read_to_string(output.path()).unwrap()).unwrap();
        let years: Vec<_> = result
            .as_arr()
            .unwrap()
            .iter()
            .map(|row| row.field_u64("year").unwrap())
            .collect();
        assert_eq!(years, [999, 1990, 10001], "{sort}");
    }
}

#[test]
fn an_album_listing_asks_for_the_album_artist_and_not_any_credit() {
    // The one mapping that is a decision rather than a transcription, and
    // the one no end-to-end test on this library could catch: the fixtures
    // hold nobody who guests on somebody else's album, so both spellings
    // answer the same there. The decision is therefore tested where it is
    // taken. Mapping `--artist` onto `artist:` would quietly list every
    // album an artist appears on as one of theirs.
    assert_eq!(
        expression(&["albums", "--artist", "Ozzy"]),
        "albumartist:Ozzy"
    );
    assert!(
        !expression(&["albums", "--artist", "Ozzy"]).starts_with("artist:"),
        "any credit is a different question from the album's own artist"
    );
}

#[test]
fn each_track_filter_option_becomes_one_term() {
    assert_eq!(expression(&["albums", "--genre", "metal"]), "genre:metal");
    assert_eq!(
        expression(&["albums", "--label", "Earache"]),
        "label:Earache"
    );
    assert_eq!(
        expression(&["albums", "--comment", "vinyl"]),
        "comment:vinyl"
    );
    assert_eq!(expression(&["albums", "--compilations"]), "");
    assert_eq!(expression(&["albums", "--no-compilations"]), "");
    assert_eq!(expression(&["albums"]), "", "no filter is no expression");

    // A name with spaces has to survive being put into a query, or
    // `--artist Miles Davis` would become two terms and quietly ask for
    // albums whose artist is "Miles" *and* something called "Davis".
    assert_eq!(
        expression(&["albums", "--artist", "Miles Davis"]),
        "albumartist:\"Miles Davis\""
    );

    // Several options join with a space, which the grammar reads as AND.
    assert_eq!(
        expression(&["albums", "--genre", "metal", "--label", "Earache"]),
        "genre:metal label:Earache"
    );
}

#[test]
fn album_filter_values_keep_quotes_apostrophes_and_brackets_literal() {
    use aede_core::model::{self, ScannedFile};
    use aede_core::query::{self, Context};
    use aede_core::tags::RawTags;
    use aede_core::user::{LOCAL_USER, UserData};

    for value in [
        "Rock'n'roll",
        "Rock(pop)",
        "mix\"quote edition",
        "Mix\"quoted'part",
    ] {
        let files = [value, "Different artist"].map(|name| {
            let mut tags = RawTags::default();
            for key in ["artist", "albumartist", "genre", "label", "comment"] {
                tags.insert(key, name);
            }
            tags.insert("album", name);
            tags.insert("title", name);
            ScannedFile {
                path: format!("/music/{name}/01.flac"),
                size: 1,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }
        });
        let catalog = model::build(files.into(), vec!["/music".into()], 1, &[]);
        let data = UserData::default();
        let context = Context::new(&catalog, &data, LOCAL_USER);
        let expected = catalog
            .tracks
            .iter()
            .find(|track| track.title == value)
            .unwrap()
            .id;
        for option in ["--artist", "--genre", "--label", "--comment"] {
            let expression = expression(&["albums", option, value]);
            let parsed = query::parse(&expression)
                .unwrap_or_else(|error| panic!("{option} {value:?}: {error}"));
            assert_eq!(
                query::run(&parsed, &context),
                [expected],
                "{option} {value:?} must search for the literal option value"
            );
        }
    }
}

#[test]
fn label_inventory_counts_distinct_tracks_before_sorting_and_paging() {
    use aede_core::{json, model, store, tags::RawTags};
    let output = aede_core::copy::TemporaryOutput::new(
        &std::env::temp_dir().join("aede-label-inventory.json"),
    )
    .unwrap();
    let directory = output.path().parent().unwrap();
    let mut catalog = model::build(
        [
            ("First", "First Label", 1000),
            ("Second", "Second Label", 2000),
        ]
        .into_iter()
        .map(|(album, label, duration)| {
            let mut tags = RawTags::default();
            tags.insert("album", album);
            tags.insert("label", label);
            tags.insert("date", "2000");
            tags.properties.duration_ms = Some(duration);
            model::ScannedFile {
                path: format!("/music/{album}/01.flac"),
                size: 100,
                tags,
                mtime: 1,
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
    let first = &mut catalog
        .releases
        .iter_mut()
        .find(|release| release.title == "First")
        .unwrap()
        .track_ids;
    let track = first[0];
    first.extend([track, track]);
    let path = store::catalog_path(directory);
    store::save_catalog_only(&catalog, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    for (offset, name, duration) in [(0, "Second Label", 2000), (1, "First Label", 1000)] {
        list_labels(&Args::parse([
            "labels".into(),
            "--json".into(),
            "--sort=duration-".into(),
            "--limit=1".into(),
            format!("--offset={offset}"),
            format!("--data={}", directory.display()),
            format!("--output={}", output.path().display()),
        ]))
        .unwrap();
        let report = json::parse(&std::fs::read_to_string(output.path()).unwrap()).unwrap();
        let rows = report.as_arr().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].field_str("label").as_deref(), Some(name));
        assert_eq!(rows[0].field_u64("albums"), Some(1));
        assert_eq!(rows[0].field_u64("tracks"), Some(1));
        assert_eq!(rows[0].field_u64("duration_ms"), Some(duration));
        assert_eq!(rows[0].field_u64("size_bytes"), Some(100));
    }
    list_years(&Args::parse([
        "years".into(),
        "--json".into(),
        format!("--data={}", directory.display()),
        format!("--output={}", output.path().display()),
    ]))
    .unwrap();
    let report = json::parse(&std::fs::read_to_string(output.path()).unwrap()).unwrap();
    let rows = report.as_arr().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].field_u64("year"), Some(2000));
    assert_eq!(rows[0].field_u64("tracks"), Some(2));
    assert_eq!(rows[0].field_u64("duration_ms"), Some(3000));
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn a_legacy_zero_year_stays_undated_in_album_and_year_exports() {
    use aede_core::{json, model, store};
    let output = aede_core::copy::TemporaryOutput::new(
        &std::env::temp_dir().join("aede-undated-inventory.json"),
    )
    .unwrap();
    let directory = output.path().parent().unwrap();
    let catalog = model::Catalog {
        releases: [
            ("Legacy", Some(0)),
            ("Newer", Some(2001)),
            ("Older", Some(1990)),
            ("Undated", None),
        ]
        .into_iter()
        .enumerate()
        .map(|(id, (title, year))| model::Release {
            id: id as Id,
            title: title.into(),
            year,
            ..Default::default()
        })
        .collect(),
        ..Default::default()
    };
    let path = store::catalog_path(directory);
    store::save_catalog_only(&catalog, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let args = |command: &str, sort: &str| {
        Args::parse([
            command.to_owned(),
            "--json".into(),
            format!("--sort={sort}"),
            format!("--data={}", directory.display()),
            format!("--output={}", output.path().display()),
        ])
    };
    for (sort, years, albums) in [
        (
            "year",
            [1990_u64, 2001],
            ["Older", "Newer", "Legacy", "Undated"],
        ),
        (
            "year-",
            [2001, 1990],
            ["Newer", "Older", "Legacy", "Undated"],
        ),
    ] {
        list_years(&args("years", sort)).unwrap();
        let report = json::parse(&std::fs::read_to_string(output.path()).unwrap()).unwrap();
        let actual: Vec<_> = report
            .as_arr()
            .unwrap()
            .iter()
            .map(|row| row.field_u64("year").unwrap())
            .collect();
        assert_eq!(actual, years);

        list_albums(&args("albums", sort)).unwrap();
        let report = json::parse(&std::fs::read_to_string(output.path()).unwrap()).unwrap();
        let rows = report.as_arr().unwrap();
        let actual: Vec<_> = rows
            .iter()
            .map(|row| row.field_str("album").unwrap())
            .collect();
        assert_eq!(actual, albums);
        assert_eq!(rows[2].get("year"), Some(&json::Json::Null));
        assert_eq!(rows[3].get("year"), Some(&json::Json::Null));
    }
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn m0_audit_country_sort_directions_and_ties_apply_before_json_pagination() {
    use aede_core::{model, sources, store, tags::RawTags, user::EntityRef};
    let temporary = aede_core::copy::TemporaryOutput::new(
        &std::env::temp_dir().join("aede-country-sort-audit.json"),
    )
    .unwrap();
    let directory = temporary.path().parent().unwrap();
    let catalog = model::build(
        (0..5)
            .map(|index| {
                let mut tags = RawTags::default();
                tags.insert("artist", format!("Artist {index}"));
                tags.insert("album", format!("Album {index}"));
                tags.insert("title", "Song");
                tags.properties.duration_ms = Some(1000);
                model::ScannedFile {
                    path: format!("/music/{index}/01.flac"),
                    size: 100,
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
        100,
        &[],
    );
    assert_eq!((catalog.artists.len(), catalog.tracks.len()), (5, 5));
    let mut held = sources::Sources::default();
    for (index, artist) in catalog.artists.iter().enumerate() {
        let country = if index == 0 {
            "France"
        } else if index < 3 {
            "Norway"
        } else {
            "Spain"
        };
        let entity = EntityRef::of(&catalog, model::EntityKind::Artist, artist.id).unwrap();
        held.set(sources::SourceRecord {
            key: entity.key,
            source: sources::MUSICBRAINZ.into(),
            source_id: None,
            fetched_at: 1,
            confidence: sources::Confidence::Identified,
            facts: sources::Facts::Artist(sources::ArtistFacts {
                area: Some(country.into()),
                ..Default::default()
            }),
        });
    }
    assert_eq!(aede_core::places::countries(&catalog, &held).len(), 3);
    let catalog_path = directory.join(store::CATALOG_FILE);
    let sources_path = sources::sources_path(directory);
    store::save_catalog_only(&catalog, &catalog_path).unwrap();
    sources::save(&held, &sources_path).unwrap();
    let catalog_before = std::fs::read(&catalog_path).unwrap();
    let sources_before = std::fs::read(&sources_path).unwrap();
    let mut failures = Vec::new();
    let mut cases = vec![(None, vec!["Norway", "Spain", "France"])];
    for key in [
        "name", "title", "albums", "tracks", "duration", "length", "size",
    ] {
        for descending in [false, true] {
            let expected = if matches!(key, "name" | "title") && descending {
                vec!["Spain", "Norway", "France"]
            } else if !matches!(key, "name" | "title") && descending {
                // Equal measures retain alphabetical country order in both directions.
                vec!["Norway", "Spain", "France"]
            } else {
                vec!["France", "Norway", "Spain"]
            };
            cases.push((
                Some(format!("{key}{}", if descending { "-" } else { "" })),
                expected,
            ));
        }
    }
    for (sort, expected) in cases {
        for (offset, limit) in [(0, None), (1, Some(1)), (9, Some(1))] {
            let output = temporary.path();
            let mut words = vec![
                "countries".into(),
                "--json".into(),
                format!("--data={}", directory.display()),
                format!("--output={}", output.display()),
                format!("--offset={offset}"),
            ];
            if let Some(limit) = limit {
                words.push(format!("--limit={limit}"));
            } else {
                words.push("--all".into());
            }
            if let Some(sort) = &sort {
                words.push(format!("--sort={sort}"));
            }
            list_countries(&Args::parse(words)).unwrap();
            let document =
                aede_core::json::parse(&std::fs::read_to_string(output).unwrap()).unwrap();
            let actual: Vec<_> = document
                .as_arr()
                .unwrap()
                .iter()
                .map(|row| {
                    (
                        row.field_str("country").unwrap(),
                        row.field_u64("artists").unwrap(),
                        row.field_u64("tracks").unwrap(),
                        row.field_u64("duration_ms").unwrap(),
                        row.field_u64("size_bytes").unwrap(),
                    )
                })
                .collect();
            let wanted: Vec<_> = expected
                .iter()
                .skip(offset)
                .take(limit.unwrap_or(usize::MAX))
                .map(|&country| {
                    let count = if country == "France" { 1_u64 } else { 2 };
                    (country.to_string(), count, count, count * 1000, count * 100)
                })
                .collect();
            if actual != wanted {
                failures.push(format!("sort={sort:?}, offset={offset}, limit={limit:?}: {actual:?}, expected {wanted:?}"));
            }
        }
    }
    assert_eq!(std::fs::read(catalog_path).unwrap(), catalog_before);
    assert_eq!(std::fs::read(sources_path).unwrap(), sources_before);
    assert!(!directory.join("user.json").exists());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_genre_listing_counts_match_edition_query_membership_before_paging() {
    use aede_core::{model, store, tags::RawTags};
    let temporary = aede_core::copy::TemporaryOutput::new(
        &std::env::temp_dir().join("aede-genre-membership-audit.json"),
    )
    .unwrap();
    let directory = temporary.path().parent().unwrap();
    let mut original = model::build(
        (0..3)
            .map(|index| {
                let mut tags = RawTags::default();
                tags.insert("artist", "Ensemble");
                tags.insert(
                    "album",
                    if index < 2 {
                        "Jazz edition"
                    } else {
                        "Rock edition"
                    },
                );
                tags.insert("title", format!("Song {index}"));
                tags.properties.duration_ms = Some((index + 1) * 1000);
                model::ScannedFile {
                    path: format!(
                        "/music/{}/0{index}.flac",
                        if index < 2 { "Jazz" } else { "Rock" }
                    ),
                    size: (index + 1) * 100,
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
        100,
        &[],
    );
    original.genres = ["Jazz", "Rock", "Other", "Empty"]
        .into_iter()
        .enumerate()
        .map(|(id, name)| model::Genre {
            id: id as Id,
            name: name.into(),
            key: name.to_lowercase(),
        })
        .collect();
    original.releases.push(model::Release {
        id: 2,
        title: "Empty edition".into(),
        key: "empty edition|0|/music/empty".into(),
        folder: "/music/empty".into(),
        ..Default::default()
    });
    original.genre_links = vec![
        model::GenreLink {
            genre_id: 0,
            entity_kind: model::EntityKind::Release,
            entity_id: 0,
        },
        model::GenreLink {
            genre_id: 1,
            entity_kind: model::EntityKind::Track,
            entity_id: 2,
        },
        model::GenreLink {
            genre_id: 2,
            entity_kind: model::EntityKind::Recording,
            entity_id: 0,
        },
        model::GenreLink {
            genre_id: 2,
            entity_kind: model::EntityKind::Artist,
            entity_id: 0,
        },
        model::GenreLink {
            genre_id: 3,
            entity_kind: model::EntityKind::Release,
            entity_id: 2,
        },
    ];
    let mut failures = Vec::new();
    for redundant in [false, true] {
        let mut catalog = original.clone();
        if redundant {
            catalog.genre_links.push(model::GenreLink {
                genre_id: 0,
                entity_kind: model::EntityKind::Track,
                entity_id: 0,
            });
        }
        let catalog = store::from_json(&store::to_json(&catalog)).unwrap();
        let folder = directory.join(if redundant {
            "redundant"
        } else {
            "edition_only"
        });
        std::fs::create_dir(&folder).unwrap();
        let catalog_path = folder.join(store::CATALOG_FILE);
        store::save_catalog_only(&catalog, &catalog_path).unwrap();
        let before = std::fs::read(&catalog_path).unwrap();
        let output = folder.join("selection.json");
        let args = Args::parse(vec![
            "query".into(),
            "genre:=Jazz".into(),
            "--json".into(),
            format!("--data={}", folder.display()),
            format!("--output={}", output.display()),
        ]);
        super::super::annotate::query(&args).unwrap();
        let query = aede_core::json::parse(&std::fs::read_to_string(&output).unwrap()).unwrap();
        assert_eq!(
            query.as_arr().unwrap().len(),
            2,
            "the edition genre already selects both tracks"
        );
        for (offset, limit) in [(0, 10), (1, 1), (2, 1), (3, 1), (9, 1)] {
            let args = Args::parse(vec![
                "genres".into(),
                "--json".into(),
                "--sort=name".into(),
                format!("--offset={offset}"),
                format!("--limit={limit}"),
                format!("--data={}", folder.display()),
                format!("--output={}", output.display()),
            ]);
            list_genres(&args).unwrap();
            let result =
                aede_core::json::parse(&std::fs::read_to_string(&output).unwrap()).unwrap();
            let actual: Vec<_> = result
                .as_arr()
                .unwrap()
                .iter()
                .map(|row| {
                    (
                        row.field_str("genre").unwrap(),
                        row.field_u64("tracks").unwrap(),
                        row.field_u64("duration_ms").unwrap(),
                        row.field_u64("size_bytes").unwrap(),
                    )
                })
                .collect();
            let all = [
                ("Empty".to_owned(), 0, 0, 0),
                ("Jazz".to_owned(), 2, 3000, 300),
                ("Other".to_owned(), 0, 0, 0),
                ("Rock".to_owned(), 1, 3000, 300),
            ];
            let expected: Vec<_> = all.into_iter().skip(offset).take(limit).collect();
            if actual != expected {
                failures.push(format!("redundant={redundant}, offset={offset}, limit={limit}: {actual:?}, expected {expected:?}"));
            }
        }
        assert_eq!(std::fs::read(catalog_path).unwrap(), before);
        assert!(!folder.join("user.json").exists());
        assert!(!folder.join("sources.json").exists());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
