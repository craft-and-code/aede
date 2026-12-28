//! Local navigation honours the requested output, scope and window.

mod navigation_m0_support;

use aede_core::json;
use navigation_m0_support::Library;

#[test]
fn mixed_collections_can_list_catalogued_tracks_without_exporting_radios_to_m3u() {
    use aede_core::{collections, model::EntityKind, user};

    let library = Library::new("Jazz");
    let track = &library.catalog.tracks[0];
    let radio = collections::CollectionRadio {
        uuid: "12345678-1234-4234-8234-123456789abc".into(),
        name: "Example station".into(),
        country: "France".into(),
        country_code: Some("FR".into()),
        tags: "jazz".into(),
        codec: "MP3".into(),
        bitrate: 128,
        image: None,
    };
    let mut definition = collections::ManualCollection::default()
        .add_radios(&[radio])
        .unwrap();
    let mut personal = user::UserData::default();
    personal
        .save_collection(
            user::LOCAL_USER,
            "Stations",
            &definition.encode().unwrap(),
            1,
        )
        .unwrap();
    definition
        .tracks
        .insert(user::EntityRef::of(&library.catalog, EntityKind::Track, track.id).unwrap());
    personal
        .save_collection(user::LOCAL_USER, "Mixed", &definition.encode().unwrap(), 1)
        .unwrap();
    let personal_path = user::user_path(&library.dir);
    user::save(&personal, &personal_path).unwrap();
    let before = std::fs::read(&personal_path).unwrap();

    for options in [vec![], vec!["--csv"]] {
        let args = [vec!["collection", "Mixed"], options].concat();
        let output = library.success(&args);
        assert!(output.contains(&track.title), "{output}");
        assert!(!output.contains("Example station"), "{output}");
    }
    let output = library.success(&["collection", "Mixed", "--json"]);
    let json = json::parse(&output).unwrap();
    let rows = json.as_arr().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].field_str("title").as_deref(),
        Some(track.title.as_str())
    );
    let empty = library.success(&["collection", "Stations"]);
    assert!(empty.contains("Stations"), "{empty}");
    assert!(!empty.contains(collections::PREFIX), "{empty}");

    let rejected = library.run(&["collection", "Mixed", "--m3u"]);
    assert!(!rejected.status.success());
    assert!(rejected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("contains live radios"));
    assert_eq!(std::fs::read(&personal_path).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn scoped_checks_reach_catalogued_aliases_from_either_folder_spelling() {
    use std::{fs, path::PathBuf};

    let library = Library::new("Jazz");
    let audio = library.dir.join("audio");
    fs::create_dir(&audio).unwrap();
    let audio = audio.canonicalize().unwrap();
    let target = audio.join("z-target");
    let album = target.join("album");
    let direct = target.join("another-album");
    let neighbor = audio.join("neighbor");
    for folder in [&album, &direct, &neighbor] {
        fs::create_dir_all(folder).unwrap();
        fs::write(
            folder.join("01.flac"),
            include_bytes!("../../aede-core/tests/fixtures/track.flac"),
        )
        .unwrap();
    }
    let alias = audio.join("a-alias");
    std::os::unix::fs::symlink(&album, &alias).unwrap();
    library.success(&[
        "scan",
        "--replace",
        "--follow-symlinks",
        audio.to_str().unwrap(),
    ]);

    let aliased_track = alias.join("01.flac");
    let direct_track = direct.join("01.flac");
    let track = album.join("01.flac");
    for (selector, mut expected) in [
        (&alias, vec![aliased_track.clone()]),
        (&album, vec![aliased_track.clone()]),
        (&track, vec![aliased_track.clone()]),
        (&target, vec![aliased_track, direct_track]),
    ] {
        let output = library.success(&[
            "check",
            "--decode-test",
            "--json",
            selector.to_str().unwrap(),
        ]);
        let document = json::parse(&output).unwrap();
        let mut paths: Vec<_> = document
            .get("files")
            .unwrap()
            .as_arr()
            .unwrap()
            .iter()
            .map(|row| PathBuf::from(row.field_str("path").unwrap()))
            .collect();
        paths.sort();
        expected.sort();
        assert_eq!(paths, expected, "selector: {selector:?}");
    }
}

#[cfg(unix)]
#[test]
fn scan_keeps_an_explicit_child_when_an_ancestor_cannot_be_listed() {
    use std::{fs, os::unix::fs::PermissionsExt, path::Path};

    let library = Library::new("Jazz");
    let audio = library.dir.join("audio");
    fs::create_dir(&audio).unwrap();
    let audio = audio.canonicalize().unwrap();
    let blocked = audio.join("blocked");
    let child = blocked.join("explicit");
    fs::create_dir_all(&child).unwrap();
    let removed = child.join("previous.flac");
    let fixture = include_bytes!("../../aede-core/tests/fixtures/track.flac");
    fs::write(&removed, fixture).unwrap();
    fs::write(blocked.join("elsewhere.flac"), fixture).unwrap();
    library.success(&["scan", "--replace", audio.to_str().unwrap()]);
    fs::remove_file(&removed).unwrap();
    let track = child.join("01.flac");
    fs::write(&track, fixture).unwrap();

    for parent in [&blocked, &audio] {
        let original = fs::metadata(&blocked).unwrap().permissions();
        fs::set_permissions(&blocked, fs::Permissions::from_mode(0o111)).unwrap();
        let result = library.run(&[
            "scan",
            "--replace",
            "--dry-run",
            "--json",
            parent.to_str().unwrap(),
            child.to_str().unwrap(),
        ]);
        fs::set_permissions(&blocked, original).unwrap();
        assert!(result.status.success(), "{:?}", result.stderr);
        let output = String::from_utf8(result.stdout).unwrap();
        let document = json::parse(&output).unwrap();
        let added = document.get("added").unwrap().as_arr().unwrap();
        assert_eq!(added.len(), 1, "{output}");
        assert_eq!(added[0].as_str().map(Path::new), Some(track.as_path()));
        let removed_paths = document.get("removed").unwrap().as_arr().unwrap();
        assert_eq!(removed_paths.len(), 1, "{output}");
        assert_eq!(
            removed_paths[0].as_str().map(Path::new),
            Some(removed.as_path())
        );
        assert_eq!(
            document.get("counts").unwrap().field_u32("catalogued"),
            Some(2)
        );
    }
}

#[test]
fn scan_preview_and_publication_refuse_the_same_unreadable_personal_store() {
    use std::fs;

    let library = Library::new("Jazz");
    let audio = library.dir.join("audio");
    fs::create_dir(&audio).unwrap();
    let path = aede_core::user::user_path(&library.dir);
    let invalid = b"{broken";
    fs::write(&path, invalid).unwrap();
    let catalog_path = aede_core::store::catalog_path(&library.dir);
    let stored = fs::read(&catalog_path).unwrap();

    for preview in [true, false] {
        let mut args = vec!["scan", "--replace", "--json", audio.to_str().unwrap()];
        if preview {
            args.push("--dry-run");
        }
        let result = library.run(&args);
        assert!(!result.status.success(), "{args:?}");
        assert!(result.stdout.is_empty());
        let error = String::from_utf8(result.stderr).unwrap();
        assert!(
            error.contains("user.json") && error.contains("invalid JSON"),
            "{error}"
        );
        assert_eq!(fs::read(&catalog_path).unwrap(), stored);
        assert_eq!(fs::read(&path).unwrap(), invalid);
    }
}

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
fn cli_search_resolves_retained_artist_aliases_to_one_canonical_result() {
    let mut library = Library::new("Jazz");
    let lead = library
        .catalog
        .artists
        .iter_mut()
        .find(|artist| artist.name == "Lead")
        .unwrap();
    lead.aliases = vec!["les anciens".into(), "les anciens ensemble".into()];
    let expected_id = lead.id;
    aede_core::store::save(
        &library.catalog,
        &aede_core::store::catalog_path(&library.dir),
    )
    .unwrap();

    for query in ["Les Anciéns", "Anciens"] {
        let output = library.success(&["search", query, "--json", "--all"]);
        let document = json::parse(&output).unwrap();
        let rows = document.as_arr().unwrap();
        assert_eq!(rows.len(), 1, "{output}");
        assert_eq!(rows[0].field_str("type").as_deref(), Some("artist"));
        assert_eq!(rows[0].field_str("name").as_deref(), Some("Lead"));
        assert_eq!(rows[0].field_u32("id"), Some(expected_id));
        let human = library.success(&["search", query, "--all"]);
        assert!(human.contains("aede artist 'Lead'"), "{human}");
    }
}

#[test]
fn recording_ambiguity_lists_commands_for_untagged_local_recordings() {
    let mut library = Library::new("Jazz");
    let mut paths = Vec::new();
    for recording in &mut library.catalog.recordings {
        if matches!(recording.title.as_str(), "Needle 11" | "Needle 21") {
            recording.title = "Shared Performance".into();
            recording.key = "shared performance".into();
            let track = &library.catalog.tracks[recording.track_ids[0] as usize];
            paths.push(library.catalog.files[track.file_id as usize].path.clone());
        }
    }
    assert_eq!(paths.len(), 2);
    aede_core::store::save(
        &library.catalog,
        &aede_core::store::catalog_path(&library.dir),
    )
    .unwrap();

    let ambiguous = library.run(&["recording", "Shared Performance"]);
    assert!(!ambiguous.status.success());
    assert!(ambiguous.stdout.is_empty());
    let error = String::from_utf8_lossy(&ambiguous.stderr);
    assert!(error.contains("2 recordings match"), "{error}");
    for path in &paths {
        let reference = format!("local:{path}");
        assert!(
            error.contains(&format!("aede recording '{reference}'")),
            "{error}"
        );
        let result = library.success(&["recording", &reference]);
        assert!(result.contains(path), "{result}");
        for other in paths.iter().filter(|other| *other != path) {
            assert!(!result.contains(other), "{result}");
        }
    }
}

#[test]
fn track_validates_pagination_even_without_a_match() {
    let library = Library::new("Jazz");
    for (arguments, expected) in [
        (vec!["track", "Absent track", "--limit=0"], "--limit=0"),
        (
            vec![
                "track",
                "Needle 11",
                "--artist",
                "Absent artist",
                "--offset=bad",
            ],
            "--offset expects a whole number",
        ),
        (
            vec!["track", "Absent track", "--json", "--all", "--limit=1"],
            "--all and --limit",
        ),
    ] {
        let response = library.run(&arguments);
        assert!(!response.status.success(), "{arguments:?}");
        assert!(response.stdout.is_empty(), "{arguments:?}");
        let error = String::from_utf8_lossy(&response.stderr);
        assert!(error.contains(expected), "{arguments:?}: {error}");
    }
}

#[test]
fn album_validates_pagination_even_without_a_match() {
    let library = Library::new("Jazz");
    let response = library.run(&["album", "Absent album", "--json", "--offset=bad"]);
    assert!(!response.status.success());
    assert!(response.stdout.is_empty());
    let error = String::from_utf8_lossy(&response.stderr);
    assert!(error.contains("--offset expects a whole number"), "{error}");
}

fn library_with_measured_image() -> Library {
    use aede_core::{analysis::FileAnalysis, data_image, model, store, tags::RawTags};

    let mut library = Library::new("Jazz");
    let root = library.dir.join("music");
    std::fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let image_path = root.join("disc.iso");
    std::fs::write(
        &image_path,
        include_bytes!("../../aede-core/tests/data-images/iso9660.iso"),
    )
    .unwrap();
    let scanned = |name, tags, size| model::ScannedFile {
        path: root.join(name).to_str().unwrap().to_owned(),
        size,
        mtime: 1,
        tags,
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    };
    let track_tags = |title| {
        let mut tags = RawTags::default();
        tags.insert("title", title);
        tags.insert("artist", "Lead");
        tags.properties.container = "flac".into();
        tags.properties.codec = "flac".into();
        tags.properties.duration_ms = Some(2_000);
        tags
    };
    let mut member = track_tags("Selected member");
    member.insert("album", "Image edition");
    member.insert("grouping", "Member suite");
    member.insert("movement", "Member overture");
    member.insert("movementnumber", "1");
    member.insert("movementtotal", "3");
    let mut image = RawTags::default();
    image.insert("grouping", "Container grouping");
    image.insert("movement", "Container movement");
    image.properties.container = "iso".into();
    image.properties.codec = "data-image".into();
    let mut image_metadata = data_image::inspect(&image_path).unwrap();
    image_metadata
        .entries
        .retain(|entry| entry.path == "ALBUM/01 FIRST.FLAC");
    assert_eq!(image_metadata.entries.len(), 1);
    image_metadata.entries[0].tags = member;
    image.data_image = Some(image_metadata);
    let mut catalog = model::build(
        vec![
            scanned("disc.iso", image, image_path.metadata().unwrap().len()),
            scanned("ordinary.flac", track_tags("Ordinary track"), 2_048),
        ],
        vec![root.to_str().unwrap().to_owned()],
        1,
        &[],
    );
    catalog.analyses = catalog
        .files
        .iter()
        .map(|file| FileAnalysis {
            path: file.path.clone(),
            source: "flaccompagnon".into(),
            size_bytes: file.size,
            modified_unix: file.mtime,
            integrated_lufs: Some(-14.2),
            ..Default::default()
        })
        .collect();
    store::save(&catalog, &store::catalog_path(&library.dir)).unwrap();
    library.catalog = catalog;
    library
}

#[test]
fn terminal_track_keeps_image_measurements_off_member_pages() {
    let library = library_with_measured_image();
    let member = library.success(&["track", "Selected member"]);
    assert!(!member.contains("Analysed by flaccompagnon"), "{member}");
    assert!(!member.contains("Integrated loudness"), "{member}");
    let member_json =
        json::parse(&library.success(&["track", "Selected member", "--json"])).unwrap();
    let member = &member_json.as_arr().unwrap()[0];
    assert_eq!(
        member.field_str("image_member").as_deref(),
        Some("ALBUM/01 FIRST.FLAC")
    );
    assert!(member.get("analyses").unwrap().as_arr().unwrap().is_empty());

    let ordinary = library.success(&["track", "Ordinary track"]);
    assert!(ordinary.contains("Analysed by flaccompagnon"), "{ordinary}");
    assert!(ordinary.contains("Integrated loudness"), "{ordinary}");
}

#[test]
fn album_movements_use_the_image_members_tags() {
    let library = library_with_measured_image();
    let album = library.success(&["album", "Image edition"]);
    assert!(album.contains("Member suite"), "{album}");
    assert!(album.contains("1/3 · Member overture"), "{album}");
    assert!(!album.contains("Container grouping"), "{album}");
    assert!(!album.contains("Container movement"), "{album}");
}

#[test]
fn album_keeps_a_grouping_tag_without_a_movement() {
    let mut library = Library::new("Jazz");
    library.catalog.files[0]
        .tags
        .insert("grouping".into(), vec!["A standalone work".into()]);
    let path = aede_core::store::catalog_path(&library.dir);
    aede_core::store::save(&library.catalog, &path).unwrap();

    let album = library.success(&["album", "Needle Album 1"]);
    assert!(album.contains("Works and movements"), "{album}");
    assert!(album.contains("A standalone work"), "{album}");
}

#[test]
fn album_shows_its_catalogue_number_even_without_a_label() {
    use aede_core::store;

    let mut library = Library::new("Jazz");
    for release in &mut library.catalog.releases {
        match release.title.as_str() {
            "Needle Album 1" => {
                release.label_ids.clear();
                release.catalog_number = Some("CAT-001".into());
            }
            "Needle Album 2" => release.catalog_number = Some("CAT-002".into()),
            _ => {}
        }
    }
    store::save_catalog_only(&library.catalog, &store::catalog_path(&library.dir)).unwrap();

    let unlabelled = library.success(&["album", "Needle Album 1"]);
    assert!(
        unlabelled.contains("Catalogue number: CAT-001"),
        "{unlabelled}"
    );
    let labelled = library.success(&["album", "Needle Album 2"]);
    assert!(labelled.contains("Label 2 — CAT-002"), "{labelled}");
}

#[test]
fn classical_tags_skip_blank_values_on_album_and_track_pages() {
    use aede_core::store;

    let mut library = Library::new("Jazz");
    let (tracks, _) = library.catalog.find_tracks("Needle 11");
    let file_id = tracks[0].file_id;
    let file = library
        .catalog
        .files
        .iter_mut()
        .find(|file| file.id == file_id)
        .unwrap();
    for (key, value) in [
        ("grouping", "Evening suite"),
        ("movement", "Overture"),
        ("movementnumber", "1"),
        ("movementtotal", "3"),
    ] {
        file.tags
            .insert(key.into(), vec![String::new(), "  ".into(), value.into()]);
    }
    store::save_catalog_only(&library.catalog, &store::catalog_path(&library.dir)).unwrap();

    for args in [["album", "Needle Album 1"], ["track", "Needle 11"]] {
        let page = library.success(&args);
        assert!(page.contains("Evening suite"), "{page}");
        assert!(page.contains("1/3 · Overture"), "{page}");
    }
    let rows = json::parse(&library.success(&["track", "Needle 11", "--json"])).unwrap();
    let row = &rows.as_arr().unwrap()[0];
    assert_eq!(row.field_str("work_tag").as_deref(), Some("Evening suite"));
    assert_eq!(row.field_str("movement_tag").as_deref(), Some("Overture"));
    assert_eq!(row.field_str("movement_number").as_deref(), Some("1"));
    assert_eq!(row.field_str("movement_total").as_deref(), Some("3"));
}

#[test]
fn track_exports_honour_explicit_lyrics_or_refuse_the_format() {
    let mut library = Library::new("Jazz");
    let sidecar = library.dir.join("words.lrc");
    let contents = "[00:01.20]First line\n[00:02.30]Second line\n";
    std::fs::write(&sidecar, contents).unwrap();
    library.catalog.files[0].lyrics_path = Some(sidecar.to_str().unwrap().into());
    let data = aede_core::store::catalog_path(&library.dir);
    aede_core::store::save(&library.catalog, &data).unwrap();
    let stored = std::fs::read(&data).unwrap();

    let plain = json::parse(&library.success(&["track", "Needle 11", "--json"])).unwrap();
    assert!(plain.as_arr().unwrap()[0].get("lyrics").is_none());
    let readable = library.success(&["track", "Needle 11", "--lyrics"]);
    assert!(readable.contains("First line"), "{readable}");
    let output = library.dir.join("track.json");
    library.success(&[
        "track",
        "Needle 11",
        "--lyrics",
        "--json",
        "--output",
        output.to_str().unwrap(),
    ]);
    let text = std::fs::read_to_string(&output).unwrap();
    let parsed = json::parse(&text).unwrap();
    let lyrics = parsed.as_arr().unwrap()[0].get("lyrics").expect(&text);
    assert_eq!(
        lyrics.get("source").and_then(json::Json::as_str),
        Some("sidecar")
    );
    assert_eq!(
        lyrics.get("synced").and_then(json::Json::as_bool),
        Some(true)
    );
    let lines = lyrics.get("lines").unwrap().as_arr().unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].field_u64("at_ms"), Some(1200));
    assert_eq!(
        lines[0].get("text").and_then(json::Json::as_str),
        Some("First line")
    );
    let missing = library.success(&["track", "Needle 12", "--json", "--lyrics"]);
    assert_eq!(
        json::parse(&missing).unwrap().as_arr().unwrap()[0].get("lyrics"),
        Some(&json::Json::Null)
    );
    for format in ["--csv", "--m3u"] {
        let result = library.run(&[
            "track",
            "Needle 11",
            "--lyrics",
            format,
            "--output",
            output.to_str().unwrap(),
        ]);
        assert!(!result.status.success(), "{result:?}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("--lyrics"));
        assert_eq!(std::fs::read_to_string(&output).unwrap(), text);
    }
    assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), contents);
    assert_eq!(std::fs::read(data).unwrap(), stored);
}

#[test]
fn search_finds_catalogued_genres_and_can_open_their_details() {
    use aede_core::model::EntityKind;

    let library = Library::new("Électro sombre");
    let genre = library
        .catalog
        .genres
        .iter()
        .find(|genre| genre.name == "Électro sombre")
        .unwrap();
    let output = library.success(&["search", "electro SOMBRE", "--json"]);
    let result = json::parse(&output).unwrap();
    let rows = result.as_arr().unwrap();
    assert_eq!(rows.len(), 1, "{output}");
    assert_eq!(
        rows[0].field_str("type").as_deref(),
        Some(EntityKind::Genre.as_str())
    );
    assert_eq!(rows[0].field_u32("id"), Some(genre.id));
    assert_eq!(
        rows[0].field_str("name").as_deref(),
        Some(genre.name.as_str())
    );

    let search = library.success(&["search", "electro SOMBRE"]);
    assert!(search.contains("aede genre 'Électro sombre'"), "{search}");
    let genre = library.success(&["genre", "Électro sombre"]);
    assert!(genre.contains("Needle Album 1"), "{genre}");
}

#[test]
fn search_links_preserve_control_characters_in_track_paths() {
    use aede_core::{model::EntityKind, store, user::EntityRef};

    let mut library = Library::new("Jazz");
    let track = &library.catalog.tracks[0];
    let track_id = track.id;
    let title = track.title.clone();
    library.catalog.files[track.file_id as usize].path =
        "/music/Étage\tA\nLive's \\take\x1b[31m\u{85}.flac".into();
    store::save(&library.catalog, &store::catalog_path(&library.dir)).unwrap();

    let search = library.success(&["search", &title, "--all"]);
    let command = r"aede track $'track:/music/Étage\tA\nLive\'s \\take\033[31m\302\205.flac'";
    assert!(search.contains(command), "{search}");
    assert!(!search.contains('\x1b'), "{search:?}");

    let reference = EntityRef::of(&library.catalog, EntityKind::Track, track_id).unwrap();
    let result = library.success(&["track", &reference.to_token(), "--json"]);
    let result = json::parse(&result).unwrap();
    let rows = result.as_arr().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].field_u32("id"), Some(track_id));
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
fn search_links_disambiguate_album_titles_that_are_another_editions_reference() {
    use aede_core::{model::EntityKind, store, text, user::EntityRef};

    let mut library = Library::new("Jazz");
    let reference = |index: usize, library: &Library| {
        EntityRef::of(
            &library.catalog,
            EntityKind::Release,
            library.catalog.releases[index].id,
        )
        .unwrap()
        .to_token()
    };
    let title = reference(1, &library);
    library.catalog.releases[0].key = text::normalize(&title);
    library.catalog.releases[0].title.clone_from(&title);
    store::save_catalog_only(&library.catalog, &store::catalog_path(&library.dir)).unwrap();

    let exact = reference(0, &library);
    let search = library.success(&["search", &title, "--all"]);
    assert!(
        search.contains(&format!("aede album '{exact}'")),
        "{search}"
    );
    let output = library.success(&["album", &exact, "--json"]);
    let parsed = json::parse(&output).unwrap();
    let rows = parsed.as_arr().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|row| row.field_str("album").as_deref() == Some(title.as_str()))
    );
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
fn artist_queries_include_edition_credits_with_or_without_a_role_filter() {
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
        (
            None,
            &["Actual producer", "Guest", "Lead", "Other album artist"][..],
        ),
        (Some("producer"), &["Actual producer"][..]),
        (Some("album"), &["Lead", "Other album artist"][..]),
    ] {
        let mut args = vec!["artists", "--query", "title:=\"Needle 11\"", "--json"];
        if let Some(role) = role {
            args.extend(["--role", role]);
        }
        let output = library.success(&args);
        let result = json::parse(&output).unwrap();
        let mut names = result
            .as_arr()
            .unwrap()
            .iter()
            .map(|row| row.field_str("artist").unwrap())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(names, expected, "{role:?}: {output}");
    }
}

#[test]
fn artist_role_totals_use_only_the_tracks_and_editions_linked_by_that_role() {
    use aede_core::{
        model::{Credit, EntityKind},
        store,
    };

    let mut library = Library::new("Jazz");
    let guest = library
        .catalog
        .artists
        .iter()
        .find(|artist| artist.name == "Guest")
        .unwrap()
        .id;
    let release = &library.catalog.releases[0];
    let release_tracks = release.track_ids.len() as u64;
    let credit = Credit {
        artist_id: guest,
        entity_kind: EntityKind::Release,
        entity_id: release.id,
        role: "album".into(),
        ..library.catalog.credits[0].clone()
    };
    library.catalog.credits.push(credit);
    store::save_catalog_only(&library.catalog, &store::catalog_path(&library.dir)).unwrap();

    for (role, tracks, albums) in [("album", release_tracks, 1), ("performer", 6, 3)] {
        let output = library.success(&["artists", "--role", role, "--json"]);
        let result = json::parse(&output).unwrap();
        let guest_row = result
            .as_arr()
            .unwrap()
            .iter()
            .find(|row| row.field_str("artist").as_deref() == Some("Guest"))
            .unwrap();
        assert_eq!(guest_row.field_u64("tracks"), Some(tracks), "{output}");
        assert_eq!(guest_row.field_u64("albums"), Some(albums), "{output}");
        assert_eq!(guest_row.field_u64("size_bytes"), Some(tracks), "{output}");
    }
}

#[test]
fn artist_query_and_role_totals_follow_recording_and_work_credits() {
    use aede_core::{
        model::{Artist, Credit, EntityKind, Work},
        store,
    };

    let mut library = Library::new("Jazz");
    let recording = library.catalog.tracks[0].recording_id;
    let other_recording = library.catalog.tracks[2].recording_id;
    library.catalog.recordings[recording as usize]
        .work_ids
        .push(0);
    library.catalog.recordings[other_recording as usize]
        .work_ids
        .push(1);
    for (id, recording_id) in [(0, recording), (1, other_recording)] {
        library.catalog.works.push(Work {
            id,
            title: format!("Work {id}"),
            key: format!("work {id}"),
            mbid: format!("12345678-1234-4234-8234-{id:012}"),
            recording_ids: vec![recording_id],
        });
    }

    let template = library.catalog.credits[0].clone();
    for (name, entity_kind, entity_id) in [
        ("Matched composer", EntityKind::Work, 0),
        ("Matched musician", EntityKind::Recording, recording),
        ("Other composer", EntityKind::Work, 1),
    ] {
        let artist_id = library.catalog.artists.len() as u32;
        library.catalog.artists.push(Artist {
            id: artist_id,
            name: name.into(),
            key: aede_core::text::normalize(name),
            sort_name: name.into(),
            ..Default::default()
        });
        library.catalog.credits.push(Credit {
            artist_id,
            entity_kind,
            entity_id,
            role: if entity_kind == EntityKind::Work {
                "composer".into()
            } else {
                "performer".into()
            },
            ..template.clone()
        });
    }
    store::save_catalog_only(&library.catalog, &store::catalog_path(&library.dir)).unwrap();

    let output = library.success(&["artists", "--query", "title:=\"Needle 11\"", "--json"]);
    let listing = json::parse(&output).unwrap();
    let names: Vec<_> = listing
        .as_arr()
        .unwrap()
        .iter()
        .map(|row| row.field_str("artist").unwrap())
        .collect();
    assert!(
        names.iter().any(|name| name == "Matched composer"),
        "{output}"
    );
    assert!(
        names.iter().any(|name| name == "Matched musician"),
        "{output}"
    );
    assert!(
        !names.iter().any(|name| name == "Other composer"),
        "{output}"
    );

    for (role, name) in [
        ("composer", "Matched composer"),
        ("performer", "Matched musician"),
    ] {
        let output = library.success(&[
            "artists",
            "--query",
            "title:=\"Needle 11\"",
            "--role",
            role,
            "--json",
        ]);
        let result = json::parse(&output).unwrap();
        let row = result
            .as_arr()
            .unwrap()
            .iter()
            .find(|row| row.field_str("artist").as_deref() == Some(name))
            .unwrap();
        assert_eq!(row.field_u64("tracks"), Some(1), "{output}");
        assert_eq!(row.field_u64("albums"), Some(1), "{output}");
    }
}

#[test]
fn a_known_role_without_local_credits_produces_an_empty_artist_listing() {
    let library = Library::new("Jazz");
    let output = library.success(&["artists", "--role", "remixer", "--json"]);
    assert!(json::parse(&output).unwrap().as_arr().unwrap().is_empty());

    let output = library.success(&["artists", "--role", "remixer", "--csv"]);
    assert!(output.starts_with("artist,sort_name,tracks,albums,"));
    assert_eq!(output.lines().count(), 1);

    let unknown = library.run(&["artists", "--role", "invalid-audit-role", "--json"]);
    assert!(!unknown.status.success());
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("no role is called"));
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
fn search_note_json_uses_the_same_pages_as_the_terminal_when_a_target_is_missing() {
    use aede_core::model::EntityKind;
    use aede_core::user::{self, EntityRef, UserData};

    let library = Library::new("Jazz");
    let missing = EntityRef::new(EntityKind::Track, "/music/00-waiting.flac");
    let track_id = library.catalog.tracks[0].id;
    let present = EntityRef::of(&library.catalog, EntityKind::Track, track_id).unwrap();
    let mut data = UserData::default();
    for (reference, note) in [(&missing, "marker waiting"), (&present, "marker present")] {
        data.entry(user::LOCAL_USER, reference, 1).note = Some(note.into());
    }
    user::save(&data, &user::user_path(&library.dir)).unwrap();

    let terminal = library.success(&["search", "marker", "--notes", "--limit=1"]);
    assert!(terminal.contains("00-waiting.flac"), "{terminal}");
    for (offset, reference, id, note) in [
        ("--offset=0", missing, json::Json::Null, "marker waiting"),
        ("--offset=1", present, track_id.into(), "marker present"),
    ] {
        let output =
            library.success(&["search", "marker", "--notes", "--limit=1", offset, "--json"]);
        let result = json::parse(&output).unwrap();
        let rows = result.as_arr().unwrap();
        assert_eq!(rows.len(), 1, "{output}");
        let row = &rows[0];
        assert_eq!(row.get("id"), Some(&id));
        assert_eq!(row.field_str("found_in").as_deref(), Some("note"));
        assert_eq!(row.field_str("reference"), Some(reference.to_token()));
        assert_eq!(
            row.field_str("name"),
            Some(reference.display_name(&library.catalog))
        );
        assert_eq!(row.field_str("context").as_deref(), Some(note));
    }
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
fn album_describes_the_last_page_and_offsets_past_the_end() {
    let library = Library::new("Jazz");
    let last = library.success(&["album", "Needle Album", "--all", "--offset=1"]);
    assert!(last.contains("2–3 of 3 albums"), "{last}");
    assert!(
        last.contains("drop --offset to start from the first"),
        "{last}"
    );
    assert!(!last.contains("raise --limit"), "{last}");

    let empty = library.success(&["album", "Needle Album", "--offset=3"]);
    assert!(
        empty.contains("3 albums in all, and --offset=3 starts past the end"),
        "{empty}"
    );
    assert!(!empty.contains("raise --limit"), "{empty}");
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
fn album_exports_order_zero_and_missing_disc_numbers_with_disc_one() {
    use aede_core::{model, store, tags::RawTags};
    use std::path::Path;

    let library = Library::new("Jazz");
    let root = library.dir.join("audio");
    let files = [
        ("Opening", "01.flac", Some("1"), "1"),
        ("Middle", "02.flac", None, "2"),
        ("Closing", "03.flac", Some("0"), "3"),
        ("Second disc", "04.flac", Some("2"), "1"),
    ]
    .map(|(title, filename, disc, position)| {
        let mut tags = RawTags::default();
        tags.insert("artist", "Fixture band");
        tags.insert("album", "Mixed disc numbers");
        tags.insert("title", title);
        tags.insert("tracknumber", position);
        if let Some(disc) = disc {
            tags.insert("discnumber", disc);
        }
        model::ScannedFile {
            path: root.join(filename).to_str().unwrap().into(),
            size: 20,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }
    });
    let catalog = model::build(files.into(), vec![root.to_str().unwrap().into()], 1, &[]);
    let path = store::catalog_path(&library.dir);
    store::save_catalog_only(&catalog, &path).unwrap();
    let output = library.success(&["album", "Mixed disc numbers", "--json"]);
    let parsed = json::parse(&output).unwrap();
    let rows = parsed.as_arr().unwrap();
    let titles: Vec<_> = rows
        .iter()
        .map(|row| row.field_str("title").unwrap())
        .collect();
    assert_eq!(titles, ["Opening", "Middle", "Closing", "Second disc"]);
    let discs: Vec<_> = rows.iter().map(|row| row.field_u32("disc_no")).collect();
    assert_eq!(discs, [Some(1), None, Some(0), Some(2)]);

    let playlist = library.success(&["album", "Mixed disc numbers", "--m3u"]);
    let paths: Vec<_> = playlist
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(Path::new)
        .collect();
    let expected = ["01.flac", "02.flac", "03.flac", "04.flac"].map(|filename| root.join(filename));
    assert_eq!(
        paths,
        expected
            .iter()
            .map(|path| path.as_path())
            .collect::<Vec<_>>()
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
fn albums_keep_undated_editions_last_for_either_year_sort_direction() {
    let mut library = Library::new("Jazz");
    library.catalog.releases[1].year = None;
    library.catalog.releases[1].date = None;
    aede_core::store::save_catalog_only(
        &library.catalog,
        &aede_core::store::catalog_path(&library.dir),
    )
    .unwrap();
    for (sort, expected) in [
        (
            "--sort=year",
            ["Needle Album 1", "Needle Album 3", "Needle Album 2"],
        ),
        (
            "--sort=year-",
            ["Needle Album 3", "Needle Album 1", "Needle Album 2"],
        ),
    ] {
        let output = library.success(&["albums", "--json", "--all", sort]);
        let parsed = json::parse(&output).unwrap();
        let rows = parsed.as_arr().unwrap();
        let titles: Vec<_> = rows
            .iter()
            .map(|row| row.field_str("album").unwrap())
            .collect();
        assert_eq!(titles, expected, "{sort}");
        assert_eq!(rows[2].get("year"), Some(&json::Json::Null));

        let csv = library.success(&["albums", "--csv", sort, "--offset=1", "--limit=1"]);
        let row = csv.lines().nth(1).unwrap();
        assert!(row.contains(expected[1]), "{sort}: {csv}");
        assert_eq!(csv.lines().count(), 2);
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

#[test]
fn the_album_year_option_reports_a_malformed_year() {
    let library = Library::new("Jazz");
    let result = library.run(&["albums", "--year=abc"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("--year expects a year"));
}

#[test]
fn drilling_into_a_year_includes_dated_editions_without_tracks() {
    use aede_core::{model::Release, store};

    let mut library = Library::new("Jazz");
    library.catalog.releases.push(Release {
        id: library.catalog.releases.len() as u32,
        title: "Empty edition".into(),
        key: "empty edition".into(),
        folder: "/music/Empty edition".into(),
        date: Some("2001".into()),
        year: Some(2001),
        ..Default::default()
    });
    for backend in [store::CATALOG_FILE, store::sqlite::FILE] {
        let path = library.dir.join(backend);
        store::save_catalog_only(&library.catalog, &path).unwrap();
        assert_eq!(store::catalog_path(&library.dir), path);

        let output = library.success(&["years", "--json"]);
        let years = json::parse(&output).unwrap();
        let year = years
            .as_arr()
            .unwrap()
            .iter()
            .find(|row| row.field_u32("year") == Some(2001))
            .unwrap();
        assert_eq!(year.field_u32("albums"), Some(2));
        assert_eq!(year.field_u32("tracks"), Some(2));

        for (extra, expected) in [
            (vec![], vec!["Empty edition", "Needle Album 1"]),
            (vec!["--genre", "Jazz"], vec!["Needle Album 1"]),
            (vec!["--query", "year:2002"], vec![]),
        ] {
            let mut args = vec!["albums", "--year=2001", "--json", "--all"];
            args.extend(extra);
            let output = library.success(&args);
            let albums = json::parse(&output).unwrap();
            let titles: Vec<_> = albums
                .as_arr()
                .unwrap()
                .iter()
                .map(|row| row.field_str("album").unwrap())
                .collect();
            assert_eq!(titles, expected, "{backend}: {args:?}");
        }
    }
}

#[test]
fn compilation_flags_filter_editions_even_when_no_tracks_are_catalogued() {
    use aede_core::{model::Release, store};

    let mut library = Library::new("Jazz");
    for (title, is_compilation) in [("Empty anthology", true), ("Empty studio edition", false)] {
        library.catalog.releases.push(Release {
            id: library.catalog.releases.len() as u32,
            title: title.into(),
            key: title.to_lowercase(),
            folder: format!("/music/{title}"),
            year: Some(1998),
            is_compilation,
            ..Default::default()
        });
    }
    for backend in [store::CATALOG_FILE, store::sqlite::FILE] {
        store::save_catalog_only(&library.catalog, &library.dir.join(backend)).unwrap();
        for (flag, expected) in [
            ("--compilations", "Empty anthology"),
            ("--no-compilations", "Empty studio edition"),
        ] {
            let output = library.success(&["albums", "--year=1998", flag, "--json"]);
            let parsed = json::parse(&output).unwrap();
            let rows = parsed.as_arr().unwrap();
            assert_eq!(rows.len(), 1, "{backend} {flag}: {output}");
            assert_eq!(rows[0].field_str("album").as_deref(), Some(expected));

            let output = library.success(&[
                "albums",
                "--year=1998",
                flag,
                "--query",
                "genre:Jazz",
                "--json",
            ]);
            assert!(json::parse(&output).unwrap().as_arr().unwrap().is_empty());
        }
    }
    let invalid = library.run(&["albums", "--compilations", "--no-compilations", "--json"]);
    assert!(!invalid.status.success());
}
