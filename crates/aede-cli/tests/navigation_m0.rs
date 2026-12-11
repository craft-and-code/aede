//! Local navigation honours the requested output, scope and window.

mod navigation_m0_support;

use aede_core::json;
use navigation_m0_support::Library;

#[test]
fn search_links_open_the_exact_track_when_titles_are_shared() {
    use aede_core::model::EntityKind;
    use aede_core::user::EntityRef;

    let mut library = Library::new("Jazz");
    let ids: Vec<_> = library
        .catalog
        .tracks
        .iter_mut()
        .filter(|track| matches!(track.title.as_str(), "Needle 11" | "Needle 21"))
        .map(|track| {
            track.title = "Shared Song".into();
            track.id
        })
        .collect();
    assert_eq!(ids.len(), 2);
    aede_core::store::save(
        &library.catalog,
        &aede_core::store::catalog_path(&library.dir),
    )
    .unwrap();

    let search = library.success(&["search", "Shared Song", "--all"]);
    for id in ids {
        let token = EntityRef::of(&library.catalog, EntityKind::Track, id)
            .unwrap()
            .to_token();
        assert!(
            search.contains(&format!("aede track '{token}'")),
            "{search}"
        );
        let result = library.success(&["track", &token, "--json"]);
        let result = json::parse(&result).unwrap();
        let rows = result.as_arr().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].field_u32("id"), Some(id));
    }
    let title_matches = library.success(&["track", "Shared Song", "--json"]);
    assert_eq!(
        json::parse(&title_matches).unwrap().as_arr().unwrap().len(),
        2
    );
}

#[test]
fn search_links_open_only_the_selected_album_when_names_or_ids_are_shared() {
    use aede_core::model::EntityKind;
    use aede_core::user::EntityRef;

    let mut library = Library::new("Jazz");
    let path = aede_core::store::catalog_path(&library.dir);
    for mbid in [None, Some("abcdefab-cdef-4abc-8def-abcdefabcdef")] {
        for release in library.catalog.releases.iter_mut().take(2) {
            release.title = "Shared edition".into();
            release.key = "shared edition".into();
            release.mbid = mbid.map(str::to_owned);
        }
        aede_core::store::save_catalog_only(&library.catalog, &path).unwrap();
        let search = library.success(&["search", "Shared edition", "--all"]);
        for release in library.catalog.releases.iter().take(2) {
            let token = EntityRef::of(&library.catalog, EntityKind::Release, release.id)
                .unwrap()
                .to_token();
            assert!(
                search.contains(&format!("aede album '{token}'")),
                "{search}"
            );
            let result = library.success(&["album", &token, "--json"]);
            let result = json::parse(&result).unwrap();
            let titles: Vec<_> = result
                .as_arr()
                .unwrap()
                .iter()
                .map(|row| row.field_str("title").unwrap())
                .collect();
            let expected: Vec<_> = release
                .track_ids
                .iter()
                .map(|&id| library.catalog.track(id).unwrap().title.clone())
                .collect();
            assert_eq!(titles, expected);
        }
        let result = library.success(&["album", mbid.unwrap_or("Shared edition"), "--json"]);
        assert_eq!(json::parse(&result).unwrap().as_arr().unwrap().len(), 4);
    }
}

#[test]
fn search_links_keep_album_titles_that_look_like_options() {
    let mut library = Library::new("Jazz");
    library.catalog.releases[0].title = "--help".into();
    library.catalog.releases[0].key = "help".into();
    aede_core::store::save_catalog_only(
        &library.catalog,
        &aede_core::store::catalog_path(&library.dir),
    )
    .unwrap();
    let search = library.success(&["search", "help", "--all"]);
    assert!(search.contains("aede album -- '--help'"), "{search}");
    let result = library.success(&["album", "--json", "--", "--help"]);
    assert_eq!(json::parse(&result).unwrap().as_arr().unwrap().len(), 2);
}

#[test]
fn compilation_track_exports_use_the_same_album_artist_as_the_album() {
    let mut library = Library::new("Jazz");
    let compilation = &mut library.catalog.releases[0];
    compilation.is_compilation = true;
    compilation.album_artist_id = None;
    aede_core::store::save_catalog_only(
        &library.catalog,
        &aede_core::store::catalog_path(&library.dir),
    )
    .unwrap();

    for (args, expected) in [
        (["album", "Needle Album 1", "--json"], "Various Artists"),
        (["track", "Needle 11", "--json"], "Various Artists"),
        (["album", "Needle Album 2", "--json"], "Lead"),
        (["track", "Needle 21", "--json"], "Lead"),
    ] {
        let output = library.success(&args);
        let result = json::parse(&output).unwrap();
        let rows = result.as_arr().unwrap();
        assert!(!rows.is_empty(), "{output}");
        for row in rows {
            assert_eq!(
                row.get("album_artist").and_then(json::Json::as_str),
                Some(expected),
                "{args:?}: {output}"
            );
        }
    }
}

#[test]
fn exports_distinguish_missing_codec_properties_from_known_lossy_audio() {
    let mut library = Library::new("Jazz");
    for (file_id, codec, lossless) in [(1, "flac", true), (3, "mp3", false)] {
        let properties = &mut library.catalog.files[file_id].properties;
        properties.codec = codec.into();
        properties.lossless = lossless;
    }
    aede_core::store::save_catalog_only(
        &library.catalog,
        &aede_core::store::catalog_path(&library.dir),
    )
    .unwrap();

    let albums = json::parse(&library.success(&["albums", "--all", "--json"])).unwrap();
    let album = |title| {
        albums
            .as_arr()
            .unwrap()
            .iter()
            .find(|row| row.get("album").and_then(json::Json::as_str) == Some(title))
            .unwrap()
    };
    let first = album("Needle Album 1");
    assert_eq!(first.get("lossless"), Some(&json::Json::Null), "{first:?}");
    assert_eq!(first.field_str("formats").as_deref(), Some("flac"));
    assert_eq!(
        album("Needle Album 2")
            .get("lossless")
            .and_then(json::Json::as_bool),
        Some(false)
    );

    let tracks = json::parse(&library.success(&["album", "Needle Album 1", "--json"])).unwrap();
    let tracks = tracks.as_arr().unwrap();
    assert_eq!(tracks[0].get("lossless"), Some(&json::Json::Null));
    assert_eq!(
        tracks[1].get("lossless").and_then(json::Json::as_bool),
        Some(true)
    );
    let details = json::parse(&library.success(&["track", "Needle 11", "--json"])).unwrap();
    assert_eq!(
        details.as_arr().unwrap()[0].get("lossless"),
        Some(&json::Json::Null)
    );
}

#[test]
fn compilation_album_artist_can_be_used_to_filter_and_sort_the_inventory() {
    let mut library = Library::new("Jazz");
    library.catalog.releases[0].is_compilation = true;
    library.catalog.releases[0].album_artist_id = None;
    library.catalog.releases[1].is_compilation = true;
    library.catalog.releases[2].album_artist_id = None;
    aede_core::store::save_catalog_only(
        &library.catalog,
        &aede_core::store::catalog_path(&library.dir),
    )
    .unwrap();

    let albums = |option: &str| {
        let output = library.success(&["albums", "--json", "--all", option]);
        json::parse(&output)
            .unwrap()
            .as_arr()
            .unwrap()
            .iter()
            .map(|row| row.field_str("album").unwrap())
            .collect::<Vec<_>>()
    };
    for filter in [
        "--artist=Various Artists",
        "--artist=Various",
        "--query=albumartist:=\"Various Artists\"",
    ] {
        assert_eq!(albums(filter), ["Needle Album 1"], "{filter}");
    }
    assert_eq!(albums("--artist=Lead"), ["Needle Album 2"]);
    assert_eq!(
        albums("--sort=artist"),
        ["Needle Album 3", "Needle Album 2", "Needle Album 1"]
    );
    assert_eq!(
        albums("--sort=artist-"),
        ["Needle Album 1", "Needle Album 2", "Needle Album 3"]
    );
}

#[test]
fn artist_role_filters_apply_to_the_matched_tracks_and_their_album_credits() {
    use aede_core::model::{Artist, Credit, EntityKind};

    let mut library = Library::new("Jazz");
    let guest = library
        .catalog
        .artists
        .iter()
        .find(|row| row.name == "Guest")
        .unwrap()
        .id;
    let template = library.catalog.credits[0].clone();
    let producer = library.catalog.artists.len() as u32;
    let album_artist = producer + 1;
    for (id, name) in [
        (producer, "Actual producer"),
        (album_artist, "Other album artist"),
    ] {
        library.catalog.artists.push(Artist {
            id,
            name: name.into(),
            key: aede_core::text::normalize(name),
            sort_name: name.into(),
            ..Default::default()
        });
    }
    for (artist_id, entity_kind, entity_id, role) in [
        (guest, EntityKind::Track, 2, "producer"),
        (producer, EntityKind::Track, 0, "producer"),
        (album_artist, EntityKind::Release, 0, "album"),
    ] {
        library.catalog.credits.push(Credit {
            artist_id,
            entity_kind,
            entity_id,
            role: role.into(),
            ..template.clone()
        });
    }
    aede_core::store::save_catalog_only(
        &library.catalog,
        &aede_core::store::catalog_path(&library.dir),
    )
    .unwrap();
    for (role, expected) in [
        ("producer", &["Actual producer"][..]),
        ("album", &["Lead", "Other album artist"][..]),
    ] {
        let output = library.success(&[
            "artists",
            "--role",
            role,
            "--query",
            "title:=\"Needle 11\"",
            "--json",
        ]);
        let result = json::parse(&output).unwrap();
        let mut names = result
            .as_arr()
            .unwrap()
            .iter()
            .map(|row| row.field_str("artist").unwrap())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, expected, "{role}: {output}");
    }
}

#[test]
fn genre_inventory_keeps_genres_that_are_attached_to_trackless_editions() {
    use aede_core::model::{EntityKind, Genre, GenreLink, Release};
    use aede_core::store;

    let mut library = Library::new("Jazz");
    let genre_id = library.catalog.genres.len() as u32;
    let release_id = library.catalog.releases.len() as u32;
    library.catalog.genres.push(Genre {
        id: genre_id,
        name: "Empty edition genre".into(),
        key: "empty edition genre".into(),
    });
    library.catalog.releases.push(Release {
        id: release_id,
        title: "Empty edition".into(),
        key: "empty edition".into(),
        folder: "/music/Empty edition".into(),
        ..Default::default()
    });
    library.catalog.genre_links.push(GenreLink {
        genre_id,
        entity_kind: EntityKind::Release,
        entity_id: release_id,
    });
    let count = library.catalog.genres.len();
    for backend in [store::CATALOG_FILE, store::sqlite::FILE] {
        let path = library.dir.join(backend);
        store::save_catalog_only(&library.catalog, &path).unwrap();
        assert_eq!(store::catalog_path(&library.dir), path);
        let before = std::fs::read(&path).unwrap();
        for options in [
            vec!["--all"],
            vec!["--limit=1", "--sort=tracks"],
            vec!["--limit=1", "--sort=tracks-", "--offset=4"],
        ] {
            let mut args = vec!["genres", "--json"];
            args.extend_from_slice(&options);
            let output = library.success(&args);
            let report = json::parse(&output).unwrap();
            let rows = report.as_arr().unwrap();
            let expected = if options.contains(&"--all") { count } else { 1 };
            assert_eq!(rows.len(), expected, "{backend}: {args:?}: {output}");
            let empty = rows
                .iter()
                .find(|row| {
                    row.get("genre").and_then(json::Json::as_str) == Some("Empty edition genre")
                })
                .unwrap();
            for key in ["tracks", "duration_ms", "size_bytes"] {
                assert_eq!(empty.field_u64(key), Some(0), "{key}: {empty:?}");
            }
        }
        assert!(
            library
                .success(&["genre", "Empty edition genre"])
                .contains("Empty edition")
        );
        assert_eq!(std::fs::read(path).unwrap(), before);
    }
}

#[test]
fn search_outputs_write_requested_files_and_refuse_an_export_without_a_format() {
    let library = Library::new("Jazz");
    let output = library.dir.join("search.json");
    for term in ["Needle", "missing-name"] {
        let displayed = library.success(&[
            "search",
            term,
            "--json",
            "--output",
            output.to_str().unwrap(),
        ]);
        assert!(output.is_file(), "search ignored the requested JSON file");
        let text = std::fs::read_to_string(&output).unwrap();
        let exported = json::parse(&text).unwrap();
        let rows = exported.as_arr().unwrap();
        assert_eq!(rows.is_empty(), term == "missing-name");
        assert!(!displayed.trim_start().starts_with('['));
    }
    let catalog_path = aede_core::store::catalog_path(&library.dir);
    aede_core::store::save(&aede_core::model::Catalog::default(), &catalog_path).unwrap();
    let original = std::fs::read(&catalog_path).unwrap();
    let unformatted = library.dir.join("unformatted.txt");
    let result = library.run(&[
        "search",
        "Needle",
        "--output",
        unformatted.to_str().unwrap(),
    ]);
    assert!(
        !result.status.success(),
        "search ignored --output on an empty catalog"
    );
    assert!(String::from_utf8_lossy(&result.stderr).contains("--output writes what"));
    assert!(!unformatted.exists());
    assert_eq!(std::fs::read(&catalog_path).unwrap(), original);
    let output = library.success(&["search", "Needle", "--json"]);
    assert!(json::parse(&output).unwrap().as_arr().unwrap().is_empty());
    let output = library.success(&["search", "Needle", "--csv"]);
    assert_eq!(output.lines().count(), 1);
}

#[test]
fn search_track_exports_page_after_projecting_and_deduplicating_hits() {
    let library = Library::new("Jazz");
    for extra in [vec![], vec!["--comments"]] {
        let mut args = vec!["search", "Needle", "--m3u", "--offset=1", "--limit=1"];
        args.extend(extra);
        let output = library.success(&args);
        let paths: Vec<_> = output
            .lines()
            .filter(|line| !line.starts_with('#'))
            .collect();
        assert_eq!(paths, vec!["/music/Needle Album 1/02.flac"]);
    }
    let output = library.success(&["search", "Needle", "--csv", "--comments", "--limit=1"]);
    assert_eq!(
        output.lines().count(),
        2,
        "CSV window includes exactly one track"
    );
    assert!(output.contains("Needle 11"));
    assert!(!output.contains("Needle 12"));
}

#[test]
fn album_exports_keep_every_track_of_the_paged_editions() {
    let library = Library::new("Jazz");
    let output = library.success(&["album", "Needle Album", "--m3u", "--offset=1", "--limit=2"]);
    let paths: Vec<_> = output
        .lines()
        .filter(|line| !line.starts_with('#'))
        .collect();
    assert_eq!(
        paths,
        vec![
            "/music/Needle Album 2/01.flac",
            "/music/Needle Album 2/02.flac",
            "/music/Needle Album 3/01.flac",
            "/music/Needle Album 3/02.flac",
        ]
    );
    let output = library.success(&["album", "Needle Album 1", "--json", "--limit=1"]);
    assert_eq!(json::parse(&output).unwrap().as_arr().unwrap().len(), 2);
    let output = library.success(&["album", "Needle Album 1", "--json", "--offset=9"]);
    assert_eq!(json::parse(&output).unwrap().as_arr().unwrap().len(), 0);
    let output = library.success(&["album", "Needle Album", "--m3u", "--all"]);
    assert_eq!(
        output.lines().filter(|line| !line.starts_with('#')).count(),
        6
    );
}

#[test]
fn local_artist_tables_and_track_selections_honour_the_window() {
    let mut library = Library::new("Jazz");
    // Album identifiers follow paths, not release years. Narrowed human and
    // exported track pages must still agree when those orders differ.
    library.catalog.releases[0].year = Some(2003);
    library.catalog.releases[2].year = Some(2001);
    aede_core::store::save(
        &library.catalog,
        &aede_core::store::catalog_path(&library.dir),
    )
    .unwrap();
    let output = library.success(&["artist", "Lead", "--offset=1", "--limit=1"]);
    let discography = output
        .split("Discography")
        .nth(1)
        .unwrap()
        .split("Played with")
        .next()
        .unwrap();
    assert!(!discography.contains("Needle Album 1"));
    assert!(discography.contains("Needle Album 2"));
    assert!(!discography.contains("Needle Album 3"));
    for (narrowing, expected) in [
        (vec![], "Needle 12"),
        (vec!["--role=main"], "Needle 32"),
        (vec!["--with=Guest"], "Needle 32"),
    ] {
        let mut args = vec!["artist", "Lead", "--json", "--offset=1", "--limit=1"];
        args.extend(narrowing);
        let output = library.success(&args);
        let parsed = json::parse(&output).unwrap();
        let rows = parsed.as_arr().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].get("title").and_then(|value| value.as_str()),
            Some(expected)
        );
        let mut empty_args = args.clone();
        empty_args[3] = "--offset=99";
        let output = library.success(&empty_args);
        assert!(json::parse(&output).unwrap().as_arr().unwrap().is_empty());
    }
    for narrowing in ["--role=main", "--with=Guest"] {
        let output = library.success(&["artist", "Lead", narrowing, "--offset=1", "--limit=1"]);
        assert!(!output.contains("Needle 11"));
        assert!(output.contains("Needle 32"));
        assert!(!output.contains("Needle 21"));
    }
    let output = library.success(&["artist", "Lead", "--all", "--json"]);
    assert_eq!(json::parse(&output).unwrap().as_arr().unwrap().len(), 6);
}

#[test]
fn incompatible_artist_questions_are_refused_instead_of_ignored() {
    let library = Library::new("Jazz");
    for options in [
        vec!["--with=Guest", "--role=main"],
        vec!["--members", "--role=main"],
        vec!["--members", "--with=Guest"],
    ] {
        let mut args = vec!["artist", "Lead"];
        args.extend(options);
        let result = library.run(&args);
        assert!(!result.status.success(), "ignored option in {args:?}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("cannot be combined"));
    }
    for option in [
        "--json",
        "--csv",
        "--m3u",
        "--offset=1",
        "--limit=1",
        "--all",
    ] {
        let result = library.run(&["artist", "Lead", "--members", option]);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("options are not supported"));
    }
    assert!(
        !library
            .run(&["artist", "Lead", "--limit=0"])
            .status
            .success()
    );
}

#[test]
fn artist_genre_tags_display_literally_and_exports_keep_original_values() {
    let genre = "Jazz\x1b]52;c;dGVzdA==\x07\rgenre";
    let library = Library::new(genre);
    let output = library.success(&["artist", "Lead"]);
    assert!(
        !output
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
    );
    assert!(output.contains("\\u{1b}]52"));
    assert!(output.contains("\\u{7}\\rgenre"));
    let output = library.success(&["genres", "--json"]);
    let exported = json::parse(&output).unwrap();
    // Semicolons separate genre values during catalog construction; exports
    // preserve each stored name, including its original control characters.
    let mut actual: Vec<_> = exported
        .as_arr()
        .unwrap()
        .iter()
        .map(|row| row.get("genre").and_then(|value| value.as_str()).unwrap())
        .collect();
    let mut expected: Vec<_> = library
        .catalog
        .genres
        .iter()
        .map(|genre| genre.name.as_str())
        .collect();
    actual.sort_unstable();
    expected.sort_unstable();
    assert_eq!(actual, expected);
}

#[test]
fn album_views_distinguish_unknown_artists_from_compilations() {
    use aede_core::{model, store, tags::RawTags};

    let library = Library::new("Jazz");
    let files = [
        ("Uncredited", None, false),
        ("Sampler", None, true),
        ("Signed", Some("Lead"), false),
    ]
    .map(|(title, artist, compilation)| {
        let mut tags = RawTags::default();
        tags.insert("album", title);
        tags.insert("title", "Track");
        tags.insert(
            "musicbrainz_releasegroupid",
            "d4c61052-1633-421c-a1d9-9542ec52ac30",
        );
        if let Some(artist) = artist {
            tags.insert("artist", artist);
        }
        if compilation {
            tags.insert("compilation", "1");
        }
        model::ScannedFile {
            path: format!("/music/{title}/01.flac"),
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
    store::save(&catalog, &store::catalog_path(&library.dir)).unwrap();
    let report = json::parse(&library.success(&["albums", "--json"])).unwrap();
    let rows = report.as_arr().unwrap();
    for (title, artist) in [
        ("Uncredited", None),
        ("Sampler", Some("Various Artists")),
        ("Signed", Some("Lead")),
    ] {
        let row = rows
            .iter()
            .find(|row| row.field_str("album").as_deref() == Some(title))
            .unwrap();
        let actual = row.get("album_artist").unwrap();
        if let Some(artist) = artist {
            assert_eq!(actual.as_str(), Some(artist));
        } else {
            assert_eq!(actual, &json::Json::Null);
        }
    }
    let listing = library.success(&["albums"]);
    assert_eq!(listing.matches("Various Artists").count(), 1, "{listing}");
    let detail = library.success(&["album", "Uncredited"]);
    assert!(!detail.contains("Various Artists"), "{detail}");

    let group = library.success(&["release-group", "d4c61052-1633-421c-a1d9-9542ec52ac30"]);
    assert!(group.contains("Uncredited"), "{group}");
    assert!(group.contains("Sampler"), "{group}");
    assert_eq!(group.matches("Various Artists").count(), 1, "{group}");
    for (album, compilation) in [("Uncredited", false), ("Sampler", true)] {
        let track = library.success(&["track", "Track", "--album", album]);
        assert_eq!(track.contains("Various Artists"), compilation, "{track}");
        let search = library.success(&["search", album, "--json"]);
        let search = json::parse(&search).unwrap();
        let row = search
            .as_arr()
            .unwrap()
            .iter()
            .find(|row| row.field_str("type").as_deref() == Some("release"))
            .unwrap();
        let expected = if compilation {
            "Various Artists"
        } else {
            "—"
        };
        assert_eq!(row.field_str("context").as_deref(), Some(expected));
    }
}

#[test]
fn a_zero_disc_number_uses_the_unnumbered_track_display() {
    let mut library = Library::new("Jazz");
    for (title, disc) in [("Needle 11", 0), ("Needle 12", 2)] {
        library
            .catalog
            .tracks
            .iter_mut()
            .find(|track| track.title == title)
            .unwrap()
            .disc_no = Some(disc);
    }
    aede_core::store::save(
        &library.catalog,
        &aede_core::store::catalog_path(&library.dir),
    )
    .unwrap();

    let album = library.success(&["album", "Needle Album 1"]);
    assert!(album.contains("1-01"), "{album}");
    assert!(album.contains("2-02"), "{album}");
    assert!(!album.contains("0-01"), "{album}");

    let track = library.success(&["track", "Needle 11"]);
    assert!(track.contains("track 1"), "{track}");
    assert!(!track.contains("disc 0"), "{track}");
    let track = json::parse(&library.success(&["track", "Needle 11", "--json"])).unwrap();
    assert_eq!(track.as_arr().unwrap()[0].field_u64("disc_no"), Some(0));
}

#[test]
fn genre_bars_use_the_largest_group_even_when_it_is_outside_the_page() {
    let library = Library::new("Jazz");
    for flags in [vec!["--sort=name"], vec!["--sort=name", "--limit=1"]] {
        let mut args = vec!["genres"];
        args.extend(flags);
        let output = library.success(&args);
        let facet = output
            .lines()
            .find(|line| line.contains("Facet 1"))
            .unwrap();
        assert_eq!(facet.matches('█').count(), 7, "{output}");
        if let Some(jazz) = output.lines().find(|line| line.contains("Jazz")) {
            assert_eq!(jazz.matches('█').count(), 20, "{output}");
        }
    }
}

#[test]
fn facet_exports_preserve_the_sorted_window_including_an_empty_page() {
    let library = Library::new("Jazz");
    for (command, column, expected) in [
        ("genres", "genre", "Facet 2"),
        ("labels", "label", "Label 2"),
    ] {
        let output =
            library.success(&[command, "--json", "--sort=name", "--offset=1", "--limit=1"]);
        let parsed = json::parse(&output).unwrap();
        let rows = parsed.as_arr().unwrap();
        assert_eq!(rows.len(), 1, "{command} ignored its export window");
        assert_eq!(
            rows[0].get(column).and_then(|value| value.as_str()),
            Some(expected)
        );
        let output = library.success(&[command, "--csv", "--sort=name", "--offset=1", "--limit=1"]);
        assert_eq!(output.lines().count(), 2);
        assert!(output.contains(expected));
        let output = library.success(&[command, "--json", "--offset=99"]);
        assert!(json::parse(&output).unwrap().as_arr().unwrap().is_empty());
        let output = library.success(&[command, "--csv", "--offset=99"]);
        assert_eq!(output.lines().count(), 1);
    }
}

#[test]
fn year_exports_apply_the_requested_sort_and_refuse_an_unknown_column() {
    let library = Library::new("Jazz");
    let output = library.success(&["years", "--json", "--sort=year-"]);
    let parsed = json::parse(&output).unwrap();
    let years: Vec<_> = parsed
        .as_arr()
        .unwrap()
        .iter()
        .map(|row| row.get("year").unwrap().as_u32().unwrap())
        .collect();
    assert_eq!(years, vec![2003, 2002, 2001]);
    let output = library.success(&["years", "--csv", "--sort=year-"]);
    assert!(output.lines().nth(1).unwrap().starts_with("2003,"));
    for format in ["--json", "--csv"] {
        let result = library.run(&["years", format, "--sort=banana"]);
        assert!(
            !result.status.success(),
            "years export ignored an invalid sort"
        );
        assert!(String::from_utf8_lossy(&result.stderr).contains("not something to sort on"));
    }
}
