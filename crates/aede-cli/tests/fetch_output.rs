//! Public M1 previews and refusals never mutate the library or reveal keys.

#[cfg(feature = "fetch")]
#[test]
fn m1_strict_audit_folder_scoped_portrait_previews_keep_the_local_guest_selection() {
    use aede_core::{model, store, tags::RawTags};

    let library = Library::new("Selected", false);
    let music = library.music.parent().unwrap();
    let outside = music.join("Outside");
    std::fs::create_dir_all(&outside).unwrap();
    let files = [
        (
            library.audio.clone(),
            "Guest Player",
            "Miles Davis",
            "Selected",
            "00000000-0000-4000-8000-000000000001",
            "561d854a-6a28-4aa7-8c99-323e6ce46c2a",
        ),
        (
            outside.join("02.flac"),
            "Outside Player",
            "Outside Band",
            "Outside",
            "00000000-0000-4000-8000-000000000002",
            "00000000-0000-4000-8000-000000000003",
        ),
    ]
    .into_iter()
    .map(|(path, guest, band, album, guest_id, band_id)| {
        let mut tags = RawTags::default();
        for (key, value) in [
            ("artist", guest),
            ("albumartist", band),
            ("album", album),
            ("title", "Guest Song"),
            ("musicbrainz_artistid", guest_id),
            ("musicbrainz_albumartistid", band_id),
        ] {
            tags.insert(key, value);
        }
        model::ScannedFile {
            path: path.to_string_lossy().into_owned(),
            size: 1,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }
    })
    .collect();
    let catalog = model::build(files, vec![music.to_string_lossy().into_owned()], 1, &[]);
    store::save(&catalog, &store::catalog_path(&library.data)).unwrap();
    let before = snapshot(&library.directory);
    for scoped in [false, true] {
        let mut args = vec!["fetch", "--portraits", "--dry-run"];
        let folder = library.music.to_string_lossy();
        if scoped {
            args.push(&folder);
        }
        let output = library.run(&args);
        assert!(output.status.success(), "{output:?}");
        let shown = String::from_utf8_lossy(&output.stdout);
        assert!(
            shown.contains("Attributed contributor portraits"),
            "scoped={scoped}: {shown}"
        );
        assert!(shown.contains("Guest Player"), "scoped={scoped}: {shown}");
        assert_eq!(
            shown.contains("Outside Player"),
            !scoped,
            "scoped={scoped}: {shown}"
        );
        assert!(shown.contains("nothing was asked: --dry-run"));
        assert_eq!(snapshot(&library.directory), before);
    }
}

#[cfg(any(feature = "fetch", unix))]
mod fetch_output_support;

#[cfg(feature = "fetch")]
#[test]
fn m1_strict_audit_portrait_previews_keep_locally_resolved_credit_identities_without_a_tag() {
    use aede_core::{credit_edit, model, sources, store, tags::RawTags, user::EntityRef};
    use sources::{ArtistFacts, Confidence, Facts, ReviewDecision, SourceRecord, SourceReview};

    let credited = "00000000-0000-4000-8000-000000000001";
    let local_tag = "00000000-0000-4000-8000-000000000002";
    for (name, confidence, decision, conflicting_tag, expected) in [
        ("exact", Confidence::Identified, None, false, 1),
        (
            "accepted",
            Confidence::Matched(85),
            Some(ReviewDecision::Accepted),
            false,
            1,
        ),
        ("pending", Confidence::Matched(85), None, false, 1),
        (
            "rejected",
            Confidence::Identified,
            Some(ReviewDecision::Rejected),
            false,
            1,
        ),
        ("conflicting tag", Confidence::Identified, None, true, 2),
    ] {
        let library = Library::new("Selected", false);
        let path = store::catalog_path(&library.data);
        let original = store::load(&path).unwrap().unwrap();
        let mut tags = RawTags {
            fields: original.files[0].tags.clone(),
            ..Default::default()
        };
        tags.fields
            .insert("artist".into(), vec!["Guest Player".into()]);
        tags.fields.remove("musicbrainz_artistid");
        tags.insert(
            "musicbrainz_albumartistid",
            "561d854a-6a28-4aa7-8c99-323e6ce46c2a",
        );
        if conflicting_tag {
            tags.insert("musicbrainz_artistid", local_tag);
        }
        let mut catalog = model::build(
            vec![model::ScannedFile {
                path: library.audio.to_string_lossy().into_owned(),
                size: 1,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            }],
            original.roots,
            1,
            &[],
        );
        let uncredited = catalog.artists.len() as model::Id;
        catalog.artists.push(model::Artist {
            id: uncredited,
            name: "Uncredited Person".into(),
            key: "uncredited person".into(),
            ..Default::default()
        });
        assert!(
            catalog
                .credits
                .iter()
                .all(|credit| credit.artist_id != uncredited)
        );
        store::save(&catalog, &path).unwrap();
        let guest = catalog
            .artists
            .iter()
            .find(|artist| artist.name == "Guest Player")
            .unwrap();
        assert!(catalog.releases_as_album_artist(guest.id).is_empty());
        assert_eq!(guest.mbid.as_deref(), conflicting_tag.then_some(local_tag));
        let source_path = sources::sources_path(&library.data);
        let mut held = sources::load_all(&source_path).unwrap().unwrap();
        let recording = EntityRef::of(&catalog, model::EntityKind::Recording, 0)
            .unwrap()
            .to_token();
        credit_edit::add(
            &catalog,
            &mut held,
            &recording,
            "Guest Player",
            credited,
            "producer",
            None,
        )
        .unwrap();
        let claim = SourceRecord {
            key: guest.key.clone(),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some(credited.into()),
            fetched_at: 1,
            confidence,
            facts: Facts::Artist(ArtistFacts::default()),
        };
        held.set(claim.clone());
        if let Some(decision) = decision {
            held.set_review(SourceReview {
                entity: claim.entity(),
                source: claim.source.clone(),
                source_id: claim.source_id.clone(),
                decision,
                reviewed_at: 2,
            });
        }
        held.set(SourceRecord {
            key: "uncredited person".into(),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some("00000000-0000-4000-8000-000000000003".into()),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts::default()),
        });
        sources::save(&held, &source_path).unwrap();
        let before = snapshot(&library.directory);
        for scoped in [false, true] {
            let folder = library.music.to_string_lossy();
            let mut args = vec!["fetch", "--portraits", "--dry-run"];
            if scoped {
                args.push(&folder);
            }
            let output = library.run(&args);
            assert!(output.status.success(), "{name}: {output:?}");
            let shown = String::from_utf8_lossy(&output.stdout);
            let contributors = shown
                .split_once("Attributed contributor portraits")
                .unwrap_or_else(|| panic!("{name}, scoped={scoped}: {shown}"))
                .1;
            assert_eq!(
                contributors.matches("Guest Player").count(),
                expected,
                "{name}, scoped={scoped}: {shown}"
            );
            assert!(
                !contributors
                    .to_ascii_lowercase()
                    .contains("uncredited person")
            );
            assert!(contributors.contains("nothing was asked: --dry-run"));
            assert_eq!(snapshot(&library.directory), before);
        }
    }
}
#[cfg(any(feature = "fetch", unix))]
use fetch_output_support::Library;
#[cfg(feature = "fetch")]
#[path = "fetch_output_support/filesystem.rs"]
mod filesystem;
#[cfg(feature = "fetch")]
use filesystem::snapshot;

#[test]
fn fetch_help_explains_the_exact_selectors_and_lyrics_providers() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(["help", "fetch", "--no-color"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    let shown = String::from_utf8(output.stdout).unwrap();
    for required in [
        "--artist-ref",
        "--credit-ref",
        "--discogs",
        "--lyrics-choice",
        "--lyrics-track",
        "LRCLIB",
        "Better Lyrics",
        "AEDE_LYRICS_RESULT",
    ] {
        assert!(
            shown.contains(required),
            "fetch help omits {required}: {shown}"
        );
    }
}

#[cfg(feature = "fetch")]
#[test]
fn a_combined_fetch_preview_is_offline_private_and_writes_no_outputs() {
    let library = Library::new("Kind of Blue", false);
    let before = snapshot(&library.directory);
    let output = library.run(&[
        "fetch",
        "--dry-run",
        "--full",
        "--labels",
        "--summaries",
        "--discography",
        "--covers",
        "--lyrics",
        "--identify",
        "--credits",
        "--portraits",
        "--fanart",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let shown = String::from_utf8_lossy(&output.stdout);
    assert!(shown.contains("nothing was asked: --dry-run"));
    for section in [
        "Summaries",
        "Discography",
        "Cover art",
        "Lyrics",
        "Identify",
        "Recording and work credits",
        "Edition credits",
        "Portraits",
        "Fanart.tv artwork",
    ] {
        assert!(shown.contains(section), "missing requested pass: {section}");
    }
    let errors = String::from_utf8_lossy(&output.stderr);
    for secret in [
        "private-test-acoustid",
        "private-test-fanart",
        "fingerprint-sentinel",
    ] {
        assert!(
            !shown.contains(secret) && !errors.contains(secret),
            "preview disclosed a private request value"
        );
    }
    assert!(
        snapshot(&library.directory) == before,
        "preview mutated files"
    );
}

#[cfg(feature = "fetch")]
#[test]
fn contradictory_label_logo_options_are_refused_before_work() {
    let library = Library::new("Kind of Blue", false);
    let before = snapshot(&library.directory);
    let output = library.run(&[
        "fetch",
        "--fanart",
        "--logos",
        "--no-label-logo",
        "--dry-run",
    ]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--logos and --no-label-logo"));
    assert!(
        snapshot(&library.directory) == before,
        "refused preview mutated files"
    );
}

#[cfg(any(feature = "fetch", unix))]
#[test]
fn missing_recognises_a_complete_empty_discography() {
    let library = Library::new("Kind of Blue", false);
    let path = aede_core::sources::sources_path(&library.data);
    let mut held = aede_core::sources::load(&path).unwrap().unwrap();
    let aede_core::sources::Facts::Artist(facts) = &mut held.records[0].facts else {
        panic!("artist facts");
    };
    facts.discography_fetched_at = Some(17);
    aede_core::sources::save(&held, &path).unwrap();
    let output = library.run(&["missing"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let shown = String::from_utf8_lossy(&output.stdout);
    assert!(
        !shown.contains("no discography has been fetched"),
        "a completed empty answer was fetched: {shown}"
    );
    assert!(
        shown.contains("no missing studio albums in the discographies fetched so far"),
        "the missing report must use the empty answer: {shown}"
    );
    let filtered = library.run(&["missing", "Another artist"]);
    assert!(filtered.status.success());
    assert!(
        String::from_utf8_lossy(&filtered.stdout)
            .contains("no matching missing releases in the discographies fetched so far")
    );
    #[cfg(feature = "fetch")]
    {
        let preview = library.run(&["fetch", "--discography", "--dry-run"]);
        assert!(preview.status.success());
        let shown = String::from_utf8_lossy(&preview.stdout);
        assert!(
            shown.contains("stored discographies are already complete"),
            "a cached empty answer must not suggest running the identity fetch first: {shown}"
        );
    }
    held.records[0].source = "discogs".into();
    aede_core::sources::save(&held, &path).unwrap();
    let output = library.run(&["missing"]);
    assert!(output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("no discography has been fetched"),
        "another source's cache must not claim that a MusicBrainz browse succeeded"
    );
}

#[cfg(all(unix, feature = "fetch"))]
#[test]
fn fetch_previews_display_album_controls_literally() {
    use aede_core::{model, sources, store, tags::RawTags};

    let album = "Album\x1b[31m\rInjected\x1b]0;Title\x07";
    let artist = "Artist\x1b[1m\rInjected";
    let library = Library::new(album, false);
    let path = store::catalog_path(&library.data);
    let original = store::load(&path).unwrap().unwrap();
    let file = &original.files[0];
    let mut tags = RawTags {
        fields: file.tags.clone(),
        properties: file.properties.clone(),
        ..Default::default()
    };
    tags.fields.insert("artist".into(), vec![artist.into()]);
    tags.fields
        .insert("albumartist".into(), vec![artist.into()]);
    let catalog = model::build(
        vec![model::ScannedFile {
            path: file.path.clone(),
            size: file.size,
            mtime: file.mtime,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        original.roots,
        1,
        &[],
    );
    store::save(&catalog, &path).unwrap();
    sources::save(
        &sources::Sources::default(),
        &sources::sources_path(&library.data),
    )
    .unwrap();
    let before = snapshot(&library.directory);
    for pass in [None, Some("--covers")] {
        for full in [false, true] {
            let mut arguments = vec!["fetch", "--dry-run"];
            if let Some(pass) = pass {
                arguments.push(pass);
            }
            if full {
                arguments.push("--full");
            }
            let output = library.run(&arguments);
            assert!(
                output.status.success(),
                "{arguments:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let shown = String::from_utf8_lossy(&output.stdout);
            for control in ['\x1b', '\r', '\x07'] {
                assert!(!shown.contains(control), "{arguments:?}: {shown:?}");
            }
            assert!(
                shown.contains("Album\\u{1b}[31m\\rInjected\\u{1b}]0;Title\\u{7}"),
                "the album remains literal for {arguments:?}: {shown}"
            );
            if pass.is_none() {
                assert!(
                    shown.contains("Artist\\u{1b}[1m\\rInjected"),
                    "the artist remains literal for {arguments:?}: {shown}"
                );
            }
            assert_eq!(snapshot(&library.directory), before);
        }
    }

    let folder = library.music.to_string_lossy();
    let literal_folder = folder
        .replace('\x1b', "\\u{1b}")
        .replace('\r', "\\r")
        .replace('\x07', "\\u{7}");
    let mut missing_literal_scopes = Vec::new();
    for pass in [
        "--covers",
        "--portraits",
        "--summaries",
        "--discography",
        "--lyrics",
    ] {
        let output = library.run(&["fetch", pass, "--dry-run", "absent", &folder]);
        assert!(
            output.status.success(),
            "{pass}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let shown = String::from_utf8_lossy(&output.stdout);
        for control in ['\x1b', '\r', '\x07'] {
            assert!(!shown.contains(control), "{pass}: {shown:?}");
        }
        if !shown.contains(&format!("absent under {literal_folder}")) {
            missing_literal_scopes.push(format!("{pass}: {shown}"));
        }
        assert_eq!(snapshot(&library.directory), before);
    }
    assert!(
        missing_literal_scopes.is_empty(),
        "{}",
        missing_literal_scopes.join("\n")
    );
}

#[cfg(unix)]
#[test]
fn extraction_errors_display_folder_controls_literally() {
    let library = Library::new("Album\x1b[2J\r", true);
    let original = std::fs::read(&library.audio).unwrap();
    let output = library.run(&["extract"]);
    let shown = String::from_utf8_lossy(&output.stderr);
    assert!(
        !shown.contains('\x1b'),
        "the folder injected a terminal control"
    );
    assert!(
        !shown.contains('\r'),
        "the folder injected a carriage return"
    );
    assert!(
        shown.contains("Album\\u{1b}[2J\\r"),
        "the path remains visible: {shown}"
    );
    assert_eq!(std::fs::read(&library.audio).unwrap(), original);
    assert_eq!(std::fs::read_dir(&library.music).unwrap().count(), 1);
}

#[cfg(feature = "fetch")]
#[test]
fn credit_previews_display_recording_and_edition_controls_literally() {
    let library = Library::new("Kind of Blue", false);
    let path = aede_core::store::catalog_path(&library.data);
    let mut catalog = aede_core::store::load(&path).unwrap().unwrap();
    catalog.recordings[0].title = "Recording\x1b[31m\x1b[2J\rInjected".into();
    catalog.tracks[0].title = catalog.recordings[0].title.clone();
    catalog.releases[0].title = "Edition\x1b[1m\x1b]0;Injected\x07".into();
    aede_core::store::save(&catalog, &path).unwrap();
    let before = snapshot(&library.directory);

    let output = library.run(&["fetch", "--credits", "--dry-run"]);
    assert!(output.status.success(), "{:?}", output.stderr);
    let shown = String::from_utf8(output.stdout).unwrap();
    for control in ['\x1b', '\r', '\x07'] {
        assert!(
            !shown.contains(control),
            "a title injected {control:?}: {shown:?}"
        );
    }
    assert!(
        shown.contains("Recording\\u{1b}[31m\\u{1b}[2J\\rInjected"),
        "{shown}"
    );
    assert!(
        shown.contains("Edition\\u{1b}[1m\\u{1b}]0;Injected\\u{7}"),
        "{shown}"
    );
    assert!(shown.contains("Recording and work credits"), "{shown}");
    assert!(shown.contains("Edition credits"), "{shown}");
    assert!(
        snapshot(&library.directory) == before,
        "preview mutated files"
    );
}

#[cfg(any(feature = "fetch", unix))]
#[test]
fn m0_audit_embedded_image_extraction_reports_every_persisted_extra_after_a_refusal() {
    use aede_core::{artwork, conclusions, coverart::Kind, store};

    fn picture(kind: u32, image: &[u8], last: bool) -> Vec<u8> {
        let mut body = kind.to_be_bytes().to_vec();
        body.extend_from_slice(&9_u32.to_be_bytes());
        body.extend_from_slice(b"image/png");
        body.extend_from_slice(&0_u32.to_be_bytes()); // Empty description.
        for value in [1_u32, 1, 32, 0, u32::try_from(image.len()).unwrap()] {
            body.extend_from_slice(&value.to_be_bytes());
        }
        body.extend_from_slice(image);
        let size = u32::try_from(body.len()).unwrap().to_be_bytes();
        assert_eq!(size[0], 0, "FLAC metadata length fits in 24 bits");
        let mut block = vec![6 | if last { 0x80 } else { 0 }];
        block.extend_from_slice(&size[1..]);
        block.extend_from_slice(&body);
        block
    }

    let library = Library::new("PartialExtras", true);
    let fixtures =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures");
    let original = std::fs::read(fixtures.join("track.flac")).unwrap();
    let png: &[u8] = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
    let animated: &[u8] = include_bytes!("../../aede-core/tests/fixtures/images/animated.png");
    assert_eq!(&original[..4], b"fLaC");
    assert_eq!(original[4] & 0x7f, 0);
    let first_end = 8 + u32::from_be_bytes([0, original[5], original[6], original[7]]) as usize;
    assert_eq!(first_end, 42, "real STREAMINFO remains first");
    let only_metadata = original[4] & 0x80 != 0;
    let mut encoded = original[..first_end].to_vec();
    encoded[4] &= 0x7f;
    // Keep every original audio byte; only append real PNG/APNG PICTURE metadata
    // immediately after STREAMINFO and before the original remaining blocks.
    for (index, (kind, image)) in [(4_u32, png), (5, animated), (6, png)]
        .into_iter()
        .enumerate()
    {
        encoded.extend(picture(kind, image, only_metadata && index == 2));
    }
    encoded.extend_from_slice(&original[first_end..]);
    std::fs::write(&library.audio, &encoded).unwrap();
    let pictures = artwork::pictures(&library.audio).unwrap();
    assert_eq!(
        pictures.iter().map(|(kind, _)| *kind).collect::<Vec<_>>(),
        [Kind::Back, Kind::Booklet, Kind::Media]
    );
    assert_eq!(pictures[0].1, png);
    assert_eq!(pictures[1].1, animated);
    assert_eq!(pictures[2].1, png);
    let cover = library.music.join("cover.png");
    std::fs::write(&cover, png).unwrap();
    let scanned = library.run(&["scan", library.music.to_str().unwrap()]);
    assert!(scanned.status.success(), "{scanned:?}");
    let stores: Vec<_> = [
        store::CATALOG_FILE,
        store::sqlite::FILE,
        conclusions::CONCLUSIONS_FILE,
        "user.json",
        "sources.json",
    ]
    .into_iter()
    .map(|name| (name, std::fs::read(library.data.join(name)).ok()))
    .collect();
    let source_time = std::fs::metadata(&library.audio)
        .unwrap()
        .modified()
        .unwrap();
    let mut failures = Vec::new();
    let mut saved_times = Vec::new();
    for retry in [false, true] {
        let output = library.run(&["extract", "--images"]);
        assert!(
            output.status.success(),
            "retain the existing per-item error exit policy: {output:?}"
        );
        let shown = String::from_utf8_lossy(&output.stdout);
        let errors = String::from_utf8_lossy(&output.stderr).to_lowercase();
        let expected = if retry {
            "0 cover and 0 other image extracted, 1 failed"
        } else {
            "0 cover and 2 other images extracted, 1 failed"
        };
        if !shown.contains(expected) {
            failures.push(format!("retry={retry}: expected {expected:?}, got {shown}"));
        }
        assert!(
            errors.contains("booklet") && errors.contains("animat"),
            "{errors}"
        );
        for name in ["back.png", "media.png"] {
            let path = library.music.join("artwork").join(name);
            assert_eq!(
                std::fs::read(&path).unwrap(),
                png,
                "{name}: valid sibling is retained"
            );
            if shown.contains(name) == retry {
                failures.push(format!(
                    "retry={retry}: every newly saved image must be announced once: {name}: {shown}"
                ));
            }
            let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
            if !retry {
                saved_times.push((path, modified));
            }
        }
        assert!(!library.music.join("artwork/booklet.png").exists());
        assert_eq!(
            std::fs::read_dir(library.music.join("artwork"))
                .unwrap()
                .count(),
            2
        );
        assert_eq!(std::fs::read(&library.audio).unwrap(), encoded);
        assert_eq!(
            std::fs::metadata(&library.audio)
                .unwrap()
                .modified()
                .unwrap(),
            source_time
        );
        assert_eq!(std::fs::read(&cover).unwrap(), png);
        for (name, bytes) in &stores {
            assert_eq!(
                &std::fs::read(library.data.join(name)).ok(),
                bytes,
                "changed {name}"
            );
        }
    }
    for (path, modified) in saved_times {
        assert_eq!(
            std::fs::metadata(path).unwrap().modified().unwrap(),
            modified,
            "retry did not replace an image"
        );
    }
    assert_eq!(
        std::fs::read(fixtures.join("track.flac")).unwrap(),
        original
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
