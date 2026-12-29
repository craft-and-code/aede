use super::*;

#[test]
fn generated_playlists_with_literal_tabs_resolve_without_opening_their_entries() {
    use crate::playlist::{Style, files, try_render};
    let directory = crate::store_lock::test_support::Directory::new("m3u_literal_tabs");
    let parent = directory.path().canonicalize().unwrap();
    let roots = vec![parent.to_str().unwrap().to_owned()];
    for name in ["\tone.flac", "middle\tname.flac", "\t#one.flac"] {
        let mut c = catalog();
        let source = parent.join(name);
        c.files[0].path = source.to_str().unwrap().into();
        let tracks = [c.tracks[0].id; 2];
        for (filename, style) in [
            ("simple.m3u", Style::Simple),
            ("extended.m3u8", Style::Extended),
        ] {
            let content = try_render(&c, &tracks, Some(&parent), style).unwrap();
            let content = format!("\u{feff}{}", content.replace('\n', "\r\n"));
            let path = parent.join(filename);
            std::fs::write(&path, &content).unwrap();
            let found = files::discover(&roots, &[]).unwrap();
            let file = found
                .files()
                .iter()
                .find(|file| Path::new(&file.path) == path)
                .unwrap();
            let document = files::read(&roots, &[], &file.id).unwrap();
            assert_eq!(document.content, content);
            assert_eq!(document.track_count, tracks.len());
            assert_eq!(
                resolve(&c, &document.content, &parent),
                Ok(tracks.to_vec()),
                "the shared reader admitted the generated tabbed filename {name:?}"
            );
            assert_eq!(std::fs::read(path).unwrap(), content.as_bytes());
        }
        assert!(
            !source.exists(),
            "catalogue resolution must never open entries"
        );
    }
    // Tabs remain literal filename bytes; other control characters and URIs
    // must not be admitted even when a matching catalogue path exists.
    for name in ["nul\0.flac", "escape\u{1b}.flac", "delete\u{7f}.flac"] {
        let mut c = catalog();
        c.files[0].path = parent.join(name).to_str().unwrap().into();
        assert!(resolve(&c, &format!("{name}\n"), &parent).is_err());
    }
    assert!(resolve(&catalog(), "https://example.invalid/track.flac", &parent).is_err());
}

fn catalog() -> Catalog {
    crate::model::build(
        vec![crate::model::ScannedFile {
            path: std::env::temp_dir()
                .join("fictional-queue/album/one.flac")
                .to_str()
                .unwrap()
                .into(),
            size: 1,
            mtime: 0,
            tags: crate::tags::RawTags::default(),
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![],
        0,
        &[],
    )
}
#[test]
fn ordered_relative_absolute_and_repeated_entries_resolve_without_opening_audio() {
    let c = catalog();
    let parent = Path::new(&c.files[0].path).parent().unwrap();
    let text = format!(
        "\u{feff}#EXTM3U\r\n#EXTINF:1,Example\r\none.flac\r\n./one.flac\r\n{}\r\n",
        c.files[0].path
    );
    assert_eq!(resolve(&c, &text, parent).unwrap(), vec![0, 0, 0]);
}

#[cfg(unix)]
#[test]
fn url_like_separators_inside_an_absolute_local_path_keep_the_track() {
    let mut c = catalog();
    let parent = Path::new(&c.files[0].path).parent().unwrap().to_owned();
    c.files[0].path = parent.join("Disc:/one.flac").to_str().unwrap().into();
    let entry = format!("{}/Disc://one.flac", parent.display());

    assert_eq!(resolve(&c, &entry, &parent), Ok(vec![0]));
    assert!(resolve(&c, "https://example.invalid/one.flac", &parent).is_err());
}

#[cfg(unix)]
#[test]
fn windows_absolute_entries_do_not_select_lookalike_relative_paths() {
    use crate::playlist::{Style, try_render};

    for name in ["C:/Album/one.flac", r"\\server\share\one.flac"] {
        let mut c = catalog();
        let parent = Path::new(&c.files[0].path).parent().unwrap().to_owned();
        c.files[0].path = parent.join(name).to_str().unwrap().into();

        assert!(resolve(&c, &format!("{name}\n"), &parent).is_err());
        let generated = try_render(&c, &[0, 0], Some(&parent), Style::Simple).unwrap();
        assert_eq!(generated, format!("./{name}\n./{name}\n"));
        assert_eq!(resolve(&c, &generated, &parent).unwrap(), [0, 0]);
    }
}

#[test]
#[cfg(windows)]
fn ordinary_windows_entries_resolve_verbatim_drive_and_share_paths_unambiguously() {
    for (ordinary, verbatim) in [
        (r"C:\Music\Album\one.flac", r"\\?\C:\Music\Album\one.flac"),
        (
            r"\\nas\music\Album\one.flac",
            r"\\?\UNC\nas\music\Album\one.flac",
        ),
    ] {
        let mut c = catalog();
        c.files[0].path = verbatim.into();
        let parent = Path::new(verbatim).parent().unwrap();
        let content = format!("{ordinary}\n{verbatim}\none.flac\n");
        assert_eq!(resolve(&c, &content, parent), Ok(vec![0, 0, 0]));

        let mut duplicate = c.tracks[0].clone();
        duplicate.id = 1;
        c.tracks.push(duplicate);
        assert!(resolve(&c, ordinary, parent).is_err());
    }

    let mut c = catalog();
    c.files[0].path = r"\\?\C:\Music\Album\one.flac".into();
    assert!(resolve(&c, r"\\?\C:\Music/Album\one.flac", Path::new(r"C:\Music")).is_err());

    let verbatim_only_name = r"\\?\C:\Music\Album\one.flac. ";
    c.files[0].path = verbatim_only_name.into();
    let parent = Path::new(verbatim_only_name).parent().unwrap();
    assert_eq!(resolve(&c, verbatim_only_name, parent), Ok(vec![0]));
    assert!(resolve(&c, r"C:\Music\Album\one.flac. ", parent).is_err());
}

#[cfg(windows)]
#[test]
fn ordinary_windows_drive_paths_can_contain_repeated_forward_slashes() {
    let mut c = catalog();
    c.files[0].path = r"\\?\C:\Music\Album\one.flac".into();
    let parent = Path::new(r"\\?\C:\Music\Album");

    assert_eq!(resolve(&c, "C://Music/Album/one.flac", parent), Ok(vec![0]));
}

#[cfg(windows)]
#[test]
fn explicit_verbatim_paths_cannot_borrow_a_track_by_normalizing_dot_segments() {
    for (exact, dot, parent_segment, ordinary_parent) in [
        (
            r"\\?\C:\Music\Album\one.flac",
            r"\\?\C:\Music\Album\.\one.flac",
            r"\\?\C:\Music\Album\Other\..\one.flac",
            r"C:\Music\Album\Other\..\one.flac",
        ),
        (
            r"\\?\UNC\nas\music\Album\one.flac",
            r"\\?\UNC\nas\music\Album\.\one.flac",
            r"\\?\UNC\nas\music\Album\Other\..\one.flac",
            r"\\nas\music\Album\Other\..\one.flac",
        ),
    ] {
        let mut c = catalog();
        c.files[0].path = exact.into();
        let parent = Path::new(exact).parent().unwrap();

        assert_eq!(resolve(&c, exact, parent), Ok(vec![0]));
        assert_eq!(resolve(&c, ordinary_parent, parent), Ok(vec![0]));
        assert!(resolve(&c, dot, parent).is_err());
        assert!(resolve(&c, parent_segment, parent).is_err());
    }
}

#[test]
fn a_single_virtual_track_cannot_be_selected_by_its_container_path() {
    use crate::{model::EntityKind, user::EntityRef};
    for (name, member, sacd) in [
        ("programme.ape", Some("cue-track-01"), None),
        ("album.iso", Some("one.flac"), None),
        (
            "disc.iso",
            None,
            Some(crate::sacd::Selection {
                area: 0,
                track: 0,
                first_frame: 0,
                frames: 75,
            }),
        ),
    ] {
        let mut c = catalog();
        let parent = Path::new(&c.files[0].path).parent().unwrap().to_owned();
        c.files[0].path = parent.join(name).into_os_string().into_string().unwrap();
        c.tracks[0].image_member = member.map(str::to_owned);
        c.tracks[0].sacd = sacd;
        let id = c.tracks[0].id;
        let reference = EntityRef::of(&c, EntityKind::Track, id).unwrap();
        let index = Index::new(&c);
        for entry in [name, c.files[0].path.as_str()] {
            let error = index.resolve(entry, &parent).unwrap_err();
            assert!(error.contains("whole-file track"), "{error}");
        }
        assert_eq!(index.reference(&reference), Some(id));
    }
}

#[test]
fn raw_relative_entries_preserve_initial_whitespace_instead_of_selecting_another_track() {
    let base = catalog();
    let parent = Path::new(&base.files[0].path).parent().unwrap();
    let scanned: Vec<_> = ["one.flac", " one.flac", "\u{3000}one.flac", " #one.flac"]
        .into_iter()
        .map(|name| crate::model::ScannedFile {
            path: parent.join(name).to_str().unwrap().into(),
            size: 1,
            mtime: 0,
            tags: crate::tags::RawTags::default(),
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        })
        .collect();
    let c = crate::model::build(scanned, vec![], 0, &[]);
    let content =
        "\u{feff}#EXTM3U\r\n \r\n one.flac\r\n\u{3000}one.flac\r\n #one.flac\r\n one.flac\r\n";
    let resolved = resolve(&c, content, parent).unwrap();
    let paths: Vec<_> = resolved
        .iter()
        .map(|id| Path::new(&c.file(c.track(*id).unwrap().file_id).unwrap().path))
        .collect();
    assert_eq!(
        paths,
        [" one.flac", "\u{3000}one.flac", " #one.flac", " one.flac"].map(|name| parent.join(name))
    );
}

#[test]
fn an_encoding_bom_does_not_consume_initial_bom_characters_from_the_first_filename() {
    for name in [
        "\u{feff}one.flac",
        "\u{feff}\u{feff}one.flac",
        "\u{feff}#one.flac",
    ] {
        let mut c = catalog();
        let parent = Path::new(&c.files[0].path).parent().unwrap().to_owned();
        c.files[0].path = parent.join(name).to_str().unwrap().into();
        let content = format!("\u{feff}{name}\r\n./{name}\r\n");
        assert_eq!(
            crate::playlist::entry_lines(&content).count(),
            2,
            "{name:?}"
        );
        assert_eq!(resolve(&c, &content, &parent).unwrap(), [0, 0], "{name:?}");
    }
}

#[test]
fn unknown_urls_empty_oversized_and_ambiguous_entries_fail_wholly() {
    let mut c = catalog();
    let parent = Path::new(&c.files[0].path).parent().unwrap().to_owned();
    for text in [
        "one.flac\nmissing.flac",
        "https://example.invalid/a.flac",
        "file:///unknown.flac",
        "#EXTM3U",
        "one.flac\0",
        &"one.flac\n".repeat(4097),
    ] {
        assert!(resolve(&c, text, &parent).is_err(), "{text}");
    }
    let mut other = c.tracks[0].clone();
    other.id = 1;
    c.tracks.push(other);
    assert!(resolve(&c, "one.flac", &parent).is_err());
}

#[test]
fn indexed_private_references_refuse_unknown_kinds_and_ambiguous_placements() {
    use crate::model::EntityKind;
    use crate::user::EntityRef;
    let mut c = catalog();
    let reference = EntityRef::of(&c, EntityKind::Track, 0).unwrap();
    assert_eq!(Index::new(&c).reference(&reference), Some(0));
    assert_eq!(
        Index::new(&c).reference(&EntityRef::new(EntityKind::Release, reference.key.clone())),
        None
    );
    assert_eq!(
        Index::new(&c).reference(&EntityRef::new(EntityKind::Track, "unknown")),
        None
    );
    let mut duplicate = c.tracks[0].clone();
    duplicate.id = 1;
    c.tracks.push(duplicate);
    assert_eq!(Index::new(&c).reference(&reference), None);
}
