use super::*;

#[test]
fn whitespace_only_playlist_lines_do_not_count_as_omitted_tracks() {
    let mapping = BTreeMap::from([(
        path_key("/music/Album/ 01.flac"),
        PathBuf::from("Album/01.flac"),
    )]);
    let (rendered, omitted) = remap(
        "#EXTM3U\r\n#EXTINF:1,First track\r\n \t \r\n 01.flac\r\n\t\nmissing.flac\n",
        Some(Path::new("/music/Album/list.m3u")),
        Path::new("Album/list.m3u"),
        &mapping,
    )
    .unwrap();
    assert_eq!(omitted, 1);
    assert_eq!(rendered, "#EXTM3U\n#EXTINF:1,First track\n01.flac\n");
}

#[test]
fn companion_remapping_keeps_explicit_relative_paths_with_uri_like_segments() {
    let mapping = BTreeMap::from([
        (
            path_key("/music/Album/https:/Archive/song.flac"),
            PathBuf::from("Album/first.flac"),
        ),
        (
            path_key("/music/file:/Archive/song.flac"),
            PathBuf::from("Album/second.flac"),
        ),
    ]);
    let (rendered, omitted) = remap(
        "https://Archive/song.flac\n./https://Archive/song.flac\n../file://Archive/song.flac\n",
        Some(Path::new("/music/Album/list.m3u")),
        Path::new("Album/list.m3u"),
        &mapping,
    )
    .unwrap();
    assert_eq!(rendered, "first.flac\nsecond.flac\n");
    assert_eq!(omitted, 1);
}

#[test]
fn companion_remapping_distinguishes_absolute_local_paths_from_url_schemes() {
    let mapping = BTreeMap::from([
        (
            path_key("/music/Disc:/Archive/song.flac"),
            PathBuf::from("first.flac"),
        ),
        (
            path_key(r"C:\Music\Album\song.flac"),
            PathBuf::from("second.flac"),
        ),
    ]);
    let (rendered, omitted) = remap(
        "/music/Disc://Archive/song.flac\nC://Music/Album/song.flac\nhttps://Archive/song.flac\n",
        None,
        Path::new("list.m3u"),
        &mapping,
    )
    .unwrap();
    assert_eq!(rendered, "first.flac\nsecond.flac\n");
    assert_eq!(omitted, 1);
}

#[test]
fn carriage_returns_outside_crlf_do_not_alias_selected_files() {
    let mapping = BTreeMap::from([(
        path_key("/music/Album/01.flac"),
        PathBuf::from("Album/01.opus"),
    )]);
    let (rendered, omitted) = remap(
        "#EXTM3U\r\n#EXTINF:1,Good\r\n01.flac\r\n\
         #EXTINF:2,Extra CR\r\n01.flac\r\r\n#EXTINF:3,Final CR\r\n01.flac\r",
        Some(Path::new("/music/Album/list.m3u")),
        Path::new("Album/list.m3u"),
        &mapping,
    )
    .unwrap();
    assert_eq!(omitted, 2);
    assert_eq!(rendered, "#EXTM3U\n#EXTINF:1,Good\n01.opus\n");
}

#[test]
fn companion_remapping_cleans_comments_and_refuses_unrepresentable_destinations() {
    let source = Some(Path::new("/music/Album/list.m3u"));
    let output = Path::new("Album/list.m3u");
    let entry = "#EXTM3U\n#EXTINF:1,First\0Part\n01\u{7f}.flac\n";
    let mut mapping = BTreeMap::from([(
        path_key("/music/Album/01\u{7f}.flac"),
        PathBuf::from("Album/01_.flac"),
    )]);
    let (rendered, omitted) = remap(entry, source, output, &mapping).unwrap();
    assert_eq!(rendered, "#EXTM3U\n#EXTINF:1,First Part\n01_.flac\n");
    assert_eq!(omitted, 0);

    mapping.insert(
        path_key("/music/Album/01\u{7f}.flac"),
        PathBuf::from("Album/01\u{7f}.flac"),
    );
    let error = remap(entry, source, output, &mapping).unwrap_err();
    assert!(error.contains("cannot be represented in M3U"), "{error}");
}

#[test]
fn drive_like_relative_entries_survive_playlist_generation_and_copy_remapping() {
    let mut failures = Vec::new();
    for drive in ["C:", "z:"] {
        let source = format!("/music/Album/{drive}/01.flac");
        let catalog = crate::model::build(
            vec![crate::model::tests::track(
                &source,
                &[("title", "Song")],
                1000,
            )],
            vec!["/music".into()],
            1,
            &[],
        );
        let tracks = [catalog.tracks[0].id; 2];
        for style in [
            crate::playlist::Style::Simple,
            crate::playlist::Style::Extended,
        ] {
            let generated = crate::playlist::try_render(
                &catalog,
                &tracks,
                Some(Path::new("/music/Album")),
                style,
            )
            .unwrap();
            for (relative, expected) in [
                (
                    format!("Album/{drive}/01.flac"),
                    format!("./{drive}/01.flac"),
                ),
                ("Album/portable/01.flac".into(), "portable/01.flac".into()),
            ] {
                let mapping = BTreeMap::from([(path_key(&source), PathBuf::from(relative))]);
                let (rendered, omitted) = remap(
                    &generated,
                    Some(Path::new("/music/Album/list.m3u")),
                    Path::new("Album/list.m3u"),
                    &mapping,
                )
                .unwrap();
                let entries: Vec<_> = crate::playlist::entry_lines(&rendered)
                    .map(|(_, path)| path)
                    .collect();
                if omitted != 0 || entries != [expected.as_str(); 2] {
                    failures.push(format!("{drive}: generated relative entries were lost or reinterpreted: omitted={omitted}, entries={entries:?}"));
                }
            }
            let absolute = crate::playlist::try_render(&catalog, &tracks, None, style).unwrap();
            assert_eq!(
                crate::playlist::entry_lines(&absolute)
                    .map(|(_, path)| path)
                    .collect::<Vec<_>>(),
                [source.as_str(); 2]
            );
        }
        let mapping = BTreeMap::from([(
            path_key(&source),
            PathBuf::from(format!("Album/{drive}/01.flac")),
        )]);
        let explicit = format!("./{drive}/01.flac\n./{drive}/01.flac\n");
        let (rendered, omitted) = remap(
            &explicit,
            Some(Path::new("/music/Album/list.m3u")),
            Path::new("Album/list.m3u"),
            &mapping,
        )
        .unwrap();
        assert_eq!(omitted, 0);
        if rendered != explicit {
            failures.push(format!(
                "{drive}: remapped relative path became a Windows absolute spelling: {rendered:?}"
            ));
        }
    }
    for source in [
        r"C:\Music\01.flac",
        r"\\nas\music\01.flac",
        r"\\?\C:\Music\01.flac",
    ] {
        let catalog = crate::model::build(
            vec![crate::model::tests::track(source, &[], 1000)],
            vec![],
            1,
            &[],
        );
        assert_eq!(
            crate::playlist::try_render(
                &catalog,
                &[catalog.tracks[0].id],
                None,
                crate::playlist::Style::Simple
            )
            .unwrap(),
            format!("{source}\n")
        );
    }
    assert!(
        failures.is_empty(),
        "drive-like relative playlists: {failures:#?}"
    );
}

#[test]
fn oversized_companion_playlists_are_refused_without_preparing_a_partial_plan() {
    let directory = crate::store_lock::test_support::Directory::new("copy_playlist_limit");
    let path = directory.path().join("large.m3u8");
    let file = std::fs::File::create(&path).unwrap();
    let size = 16 * 1024 * 1024 + 1;
    file.set_len(size).unwrap();
    drop(file);
    let valid = directory.path().join("valid.m3u8");
    let valid_text = "#EXTM3U\nunselected.flac\n";
    std::fs::write(&valid, valid_text).unwrap();
    let companion = |source, relative, size| Item {
        image_member: None,
        sacd: None,
        source,
        relative: PathBuf::from(relative),
        size,
        kind: ItemKind::Other,
        convert: None,
        contents: None,
    };
    let mut plan = Plan {
        items: vec![
            companion(valid.clone(), "valid.m3u8", valid_text.len() as u64),
            companion(path.clone(), "large.m3u8", size),
        ],
        ..Default::default()
    };
    let before = plan.clone();
    let outcome = plan.prepare_playlists(&Catalog::default(), &[]);
    assert!(
        outcome.is_err(),
        "oversized M3U input must not be read as an unbounded companion"
    );
    assert_eq!(plan, before);
    assert_eq!(std::fs::metadata(path).unwrap().len(), size);
    assert_eq!(std::fs::read_to_string(valid).unwrap(), valid_text);

    plan.items.pop();
    assert_eq!(plan.remap_playlists().unwrap(), 1);
    assert_eq!(plan.items[0].contents.as_deref(), Some("#EXTM3U\n"));
}

#[test]
fn sidecars_follow_adapted_and_converted_paths_and_drop_unselected_entries() {
    let mapping = BTreeMap::from([
        (
            path_key("/music/Album:Live/01?.flac"),
            PathBuf::from("Album_Live/01_.mp3"),
        ),
        (
            path_key("/music/Other/02.flac"),
            PathBuf::from("Other/02.flac"),
        ),
    ]);
    let text = "#EXTM3U\n#EXTINF:1,First\n01?.flac\n#EXTINF:2,Missing\n03.flac\n../Other/02.flac\nhttps://example.invalid/radio\n";
    let (rendered, omitted) = remap(
        text,
        Some(Path::new("/music/Album:Live/list.m3u")),
        Path::new("Album_Live/list.m3u"),
        &mapping,
    )
    .unwrap();
    assert_eq!(
        rendered,
        "#EXTM3U\n#EXTINF:1,First\n01_.mp3\n../Other/02.flac\n"
    );
    assert_eq!(omitted, 2);
}

#[test]
fn remote_urls_cannot_become_selected_local_colon_paths() {
    let mapping = BTreeMap::from([
        (
            path_key("/music/Album/https:/example.invalid/song.flac"),
            PathBuf::from("Album/selected-local.flac"),
        ),
        (
            path_key("/music/Album/file:/example.invalid/song.flac"),
            PathBuf::from("Album/selected-file-uri-shaped.flac"),
        ),
        (
            path_key("/music/Album/FILE:/example.invalid/song.flac"),
            PathBuf::from("Album/selected-uppercase.flac"),
        ),
        (
            path_key("/music/Album/file:track.flac"),
            PathBuf::from("Album/file_track.flac"),
        ),
        (
            path_key("/music/Album/C:Interlude.flac"),
            PathBuf::from("Album/C_Interlude.flac"),
        ),
    ]);
    let text = "#EXTM3U\n#EXTINF:1,Remote URL\nhttps://example.invalid/song.flac\n\
                #EXTINF:2,File URI\nfile://example.invalid/song.flac\n\
                #EXTINF:3,Single slash file URI\nfile:/example.invalid/song.flac\n\
                FILE:/example.invalid/song.flac\n\
                #EXTINF:3,Literal local path\n./https:/example.invalid/song.flac\n\
                ./file:/example.invalid/song.flac\n\
                ./FILE:/example.invalid/song.flac\n\
                file:track.flac\nC:Interlude.flac\n";
    let (rendered, omitted) = remap(
        text,
        Some(Path::new("/music/Album/list.m3u")),
        Path::new("Album/list.m3u"),
        &mapping,
    )
    .unwrap();
    assert_eq!(omitted, 4);
    assert_eq!(
        rendered,
        "#EXTM3U\n#EXTINF:3,Literal local path\nselected-local.flac\nselected-file-uri-shaped.flac\nselected-uppercase.flac\nfile_track.flac\nC_Interlude.flac\n"
    );

    for root in [
        r"C:\Music\Album",
        r"\\nas\music\Album",
        r"\\?\C:\Music\Album",
        r"\\?\UNC\nas\music\Album",
    ] {
        let audio = format!("{root}\\01.flac");
        let source = format!("{root}\\list.m3u");
        let mapping = BTreeMap::from([(path_key(&audio), PathBuf::from("Album/01.opus"))]);
        let (rendered, omitted) = remap(
            &format!("{audio}\n.\\01.flac\n"),
            Some(Path::new(&source)),
            Path::new("Album/list.m3u"),
            &mapping,
        )
        .unwrap();
        assert_eq!(rendered, "01.opus\n01.opus\n", "{root}");
        assert_eq!(omitted, 0, "{root}");
        if root.starts_with(r"\\") {
            let (rendered, omitted) = remap(
                &format!("{}\n", audio.replace('\\', "/")),
                None,
                Path::new("Album/list.m3u"),
                &mapping,
            )
            .unwrap();
            assert_eq!(rendered, "01.opus\n", "{root}");
            assert_eq!(omitted, 0, "{root}");
        }
    }
}

#[test]
fn windows_playlist_remapping_matches_ordinary_drive_and_unc_paths_to_verbatim_paths() {
    for (ordinary, verbatim) in [
        (
            r"C:\Music\Album\Track.flac",
            r"\\?\C:\Music\Album\Track.flac",
        ),
        (
            r"\\nas\music\Album\Track.flac",
            r"\\?\UNC\nas\music\Album\Track.flac",
        ),
    ] {
        for (stored, entry) in [(ordinary, verbatim), (verbatim, ordinary)] {
            let mapping = BTreeMap::from([(path_key(stored), PathBuf::from("Album/01.opus"))]);
            let (rendered, omitted) = remap(
                &format!("{entry}\n"),
                None,
                Path::new("Album/list.m3u"),
                &mapping,
            )
            .unwrap();
            assert_eq!(rendered, "01.opus\n", "{stored} and {entry}");
            assert_eq!(omitted, 0, "{stored} and {entry}");
        }
    }
}

#[test]
fn explicit_verbatim_playlist_entries_do_not_normalize_dot_segments() {
    for (ordinary, verbatim, sep) in [
        (r"C:\Music", r"\\?\C:\Music", '\\'),
        (r"\\nas\music", r"\\?\UNC\nas\music", '\\'),
        ("C:/Music", "//?/C:/Music", '/'),
    ] {
        let track = format!("{ordinary}{sep}Album{sep}track.flac");
        let mapping = BTreeMap::from([(path_key(&track), PathBuf::from("track.opus"))]);
        let input = [
            format!("{verbatim}{sep}Album{sep}Disc{sep}..{sep}track.flac"),
            format!("{verbatim}{sep}Album{sep}.{sep}track.flac"),
            format!("{ordinary}{sep}Album{sep}Disc{sep}..{sep}track.flac"),
            format!("{verbatim}{sep}Album{sep}track.flac"),
        ]
        .join("\n");
        let (rendered, omitted) = remap(&input, None, Path::new("list.m3u"), &mapping).unwrap();
        assert_eq!(rendered, "track.opus\ntrack.opus\n", "{verbatim}");
        assert_eq!(omitted, 2, "{verbatim}");
    }
}

#[test]
fn literal_verbatim_paths_with_forward_slashes_cannot_alias_selected_tracks() {
    for (ordinary, verbatim) in [
        (r"C:\Music", r"\\?\C:\Music"),
        (r"\\nas\music", r"\\?\UNC\nas\music"),
    ] {
        let track = format!(r"{verbatim}\Album\track.flac");
        let mapping = BTreeMap::from([(path_key(&track), PathBuf::from("track.opus"))]);
        let input = format!(
            "{verbatim}\\Album/track.flac\n{verbatim}/Album\\track.flac\n{track}\n{ordinary}/Album/track.flac\n"
        );
        let (rendered, omitted) = remap(&input, None, Path::new("list.m3u"), &mapping).unwrap();
        assert_eq!(rendered, "track.opus\ntrack.opus\n", "{verbatim}");
        assert_eq!(omitted, 2, "{verbatim}");
    }
}

#[test]
fn windows_playlist_remapping_retains_unicode_names_above_the_portable_byte_limit() {
    let album = "音".repeat(90);
    let track = format!("{}.flac", "楽".repeat(90));
    assert!(album.len() > 255 && track.len() > 255);
    for (ordinary, verbatim) in [
        (r"C:\Music", r"\\?\C:\Music"),
        (r"\\nas\music", r"\\?\UNC\nas\music"),
    ] {
        let ordinary = format!(r"{ordinary}\{album}\{track}");
        let verbatim = format!(r"{verbatim}\{album}\{track}");
        for (stored, entry) in [(&ordinary, &verbatim), (&verbatim, &ordinary)] {
            let mapping = BTreeMap::from([(path_key(stored), PathBuf::from("Album/01.opus"))]);
            let (rendered, omitted) = remap(
                &format!("{entry}\n"),
                None,
                Path::new("Album/list.m3u"),
                &mapping,
            )
            .unwrap();
            assert_eq!(rendered, "01.opus\n");
            assert_eq!(omitted, 0);
        }
    }
}

#[test]
fn a_verbatim_device_like_filename_has_no_ordinary_alias() {
    let verbatim = r"\\?\C:\Music\Album\AUX.flac";
    let mapping = BTreeMap::from([(path_key(verbatim), PathBuf::from("Album/AUX_.flac"))]);
    let (rendered, omitted) = remap(
        &format!("C:\\Music\\Album\\AUX.flac\n{verbatim}\n"),
        None,
        Path::new("Album/list.m3u"),
        &mapping,
    )
    .unwrap();
    assert_eq!(rendered, "AUX_.flac\n");
    assert_eq!(omitted, 1);
}

#[test]
fn windows_playlist_parents_cannot_select_another_unc_share() {
    for (root, other) in [
        (r"\\nas\music", r"\\nas\other\song.flac"),
        (r"\\?\UNC\nas\music", r"\\?\UNC\nas\other\song.flac"),
    ] {
        let valid = format!(r"{root}\shared.flac");
        let mapping = BTreeMap::from([
            (path_key(other), PathBuf::from("other-share.flac")),
            (path_key(&valid), PathBuf::from("same-share.flac")),
        ]);
        let source = format!(r"{root}\Album\list.m3u");
        let input =
            format!("{root}\\..\\other\\song.flac\n..\\..\\other\\song.flac\n..\\shared.flac\n");
        let (rendered, omitted) = remap(
            &input,
            Some(Path::new(&source)),
            Path::new("list.m3u"),
            &mapping,
        )
        .unwrap();
        assert_eq!(rendered, "same-share.flac\n", "{root}");
        assert_eq!(omitted, 2, "{root}");
    }
}

#[test]
fn windows_root_relative_entries_use_the_playlist_drive_or_share() {
    for root in [r"C:\", r"\\nas\music\", r"\\?\UNC\nas\music\"] {
        let rooted = format!(r"{root}track.flac");
        let neighbour = format!(r"{root}Album\track.flac");
        let source = format!(r"{root}Album\list.m3u");
        assert!(playlist_entry_key(Some(Path::new(&source)), "C:track.flac").is_none());
        let mapping = BTreeMap::from([
            (path_key(&rooted), PathBuf::from("at-root.flac")),
            (path_key(&neighbour), PathBuf::from("next-to-playlist.flac")),
        ]);
        let (rendered, omitted) = remap(
            "\\track.flac\n/track.flac\ntrack.flac\n",
            Some(Path::new(&source)),
            Path::new("list.m3u"),
            &mapping,
        )
        .unwrap();
        assert_eq!(
            rendered, "at-root.flac\nat-root.flac\nnext-to-playlist.flac\n",
            "{root}"
        );
        assert_eq!(omitted, 0, "{root}");
    }
}

#[test]
fn windows_playlist_remapping_prefers_exact_case_and_omits_ambiguous_alternatives() {
    let mapping = BTreeMap::from([
        (
            path_key(r"\\?\C:\Music\Album\Track.flac"),
            PathBuf::from("Album/upper.opus"),
        ),
        (
            path_key(r"C:\Music\Album\track.flac"),
            PathBuf::from("Album/lower.opus"),
        ),
        (
            path_key(r"C:\Music\Album\Only.flac"),
            PathBuf::from("Album/only.opus"),
        ),
    ]);
    let (rendered, omitted) = remap(
        "Track.flac\ntrack.flac\nTRACK.flac\nONLY.FLAC\nC:/Music/Album/Track.flac\n",
        Some(Path::new(r"C:\Music\Album\list.m3u")),
        Path::new("Album/list.m3u"),
        &mapping,
    )
    .unwrap();
    assert_eq!(rendered, "upper.opus\nlower.opus\nonly.opus\nupper.opus\n");
    assert_eq!(omitted, 1);
}

#[test]
fn windows_relative_playlists_resolve_without_changing_stored_source_paths() {
    let mapping = BTreeMap::from([(
        path_key(r"C:\Music\Album\01.flac"),
        PathBuf::from("Album/01.opus"),
    )]);
    let (rendered, _) = remap(
        ".\\01.flac\n",
        Some(Path::new(r"C:\Music\Album\list.m3u")),
        Path::new("Album/list.m3u"),
        &mapping,
    )
    .unwrap();
    assert_eq!(rendered, "01.opus\n");
}

#[test]
fn playlist_paths_beginning_with_hash_are_not_comments() {
    let mapping = BTreeMap::from([(path_key("/music/#first.flac"), PathBuf::from("#first.flac"))]);
    let (rendered, _) = remap(
        "/music/#first.flac\n",
        None,
        Path::new("selection.m3u8"),
        &mapping,
    )
    .unwrap();
    assert_eq!(rendered, "./#first.flac\n");
}

#[test]
fn remapped_filename_bom_is_not_mistaken_for_a_playlist_encoding_mark() {
    let mapping = BTreeMap::from([(
        path_key("/music/\u{feff}first.flac"),
        PathBuf::from("\u{feff}first.flac"),
    )]);
    for input in [
        "/music/\u{feff}first.flac\n/music/\u{feff}first.flac\n",
        "\u{feff}\u{feff}first.flac\n./\u{feff}first.flac\n",
    ] {
        let (rendered, omitted) = remap(
            input,
            Some(Path::new("/music/selection.m3u8")),
            Path::new("selection.m3u8"),
            &mapping,
        )
        .unwrap();
        assert_eq!(omitted, 0);
        assert_eq!(
            crate::playlist::entry_lines(&rendered)
                .map(|(_, path)| path)
                .collect::<Vec<_>>(),
            ["./\u{feff}first.flac"; 2]
        );
    }
}

#[test]
fn generated_selection_playlist_preserves_track_order_and_real_paths() {
    let mut first = crate::model::ScannedFile {
        path: "/music/Album?/01.flac".into(),
        size: 100,
        mtime: 0,
        tags: crate::tags::RawTags::default(),
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    };
    first.tags.insert("title", "First");
    first.tags.properties.lossless = true;
    let mut second = first.clone();
    second.path = "/music/Album?/02.flac".into();
    second.tags.insert("title", "Second");
    let catalog = crate::model::build(vec![first, second], vec!["/music".into()], 0, &[]);
    let tracks = vec![catalog.tracks[1].id, catalog.tracks[0].id];
    let mut plan = super::super::plan(
        &catalog,
        &tracks,
        &super::super::Recipe {
            extras: super::super::Extras::None,
            restrict_names: true,
            convert: Some(super::super::transcode::Target::Opus),
            ..Default::default()
        },
    );
    assert_eq!(plan.prepare_playlists(&catalog, &tracks).unwrap(), 0);
    let playlist = plan.items.last().unwrap();
    assert_eq!(playlist.relative, Path::new("aede-selection.m3u8"));
    let content = playlist.contents.as_ref().unwrap();
    let paths: Vec<_> = content
        .lines()
        .filter(|line| !line.starts_with('#'))
        .collect();
    assert_eq!(paths, vec!["Album_/02.opus", "Album_/01.opus"]);
}

#[test]
fn initial_whitespace_survives_generated_and_remapped_playlists_with_repeated_tracks() {
    let root = std::env::temp_dir().join(format!(
        "aede-copy-playlist-whitespace-{}",
        std::process::id()
    ));
    std::fs::create_dir(&root).unwrap();
    let originals = [
        (" Leading.flac", b"first original".as_slice()),
        ("#Hash.flac", b"second original".as_slice()),
    ];
    let mut scanned = Vec::new();
    for (name, bytes) in originals {
        let path = root.join(name);
        std::fs::write(&path, bytes).unwrap();
        scanned.push(crate::model::ScannedFile {
            path: path.to_str().unwrap().into(),
            size: bytes.len() as u64,
            mtime: 0,
            tags: crate::tags::RawTags::default(),
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        });
    }
    let source_text = "#EXTM3U\n Leading.flac\n./#Hash.flac\n Leading.flac\n";
    let source_playlist = root.join("source.m3u8");
    std::fs::write(&source_playlist, source_text).unwrap();
    let catalog = crate::model::build(scanned, vec![root.to_str().unwrap().into()], 0, &[]);
    let track_for = |name: &str| {
        catalog
            .tracks
            .iter()
            .find(|track| Path::new(&catalog.file(track.file_id).unwrap().path) == root.join(name))
            .unwrap()
            .id
    };
    let tracks = vec![
        track_for(" Leading.flac"),
        track_for("#Hash.flac"),
        track_for(" Leading.flac"),
    ];
    let mut plan = super::super::plan(
        &catalog,
        &tracks,
        &super::super::Recipe {
            extras: super::super::Extras::All,
            restrict_names: true,
            ..Default::default()
        },
    );
    assert_eq!(plan.prepare_playlists(&catalog, &tracks).unwrap(), 0);
    let playlists: Vec<_> = plan
        .items
        .iter()
        .filter(|item| item.contents.is_some())
        .collect();
    assert_eq!(
        playlists.len(),
        2,
        "both the source and selection playlist are planned"
    );
    for item in playlists {
        let rendered = item.contents.as_ref().unwrap();
        assert_eq!(
            crate::playlist::selection::resolve(&catalog, rendered, &root).unwrap(),
            tracks,
            "both generated and remapped playlists retain every selected occurrence"
        );
        assert_eq!(
            rendered
                .lines()
                .filter(|line| !line.starts_with('#'))
                .collect::<Vec<_>>(),
            vec!["./ Leading.flac", "./#Hash.flac", "./ Leading.flac"]
        );
    }
    assert_eq!(
        std::fs::read_to_string(source_playlist).unwrap(),
        source_text
    );
    for (name, bytes) in originals {
        assert_eq!(std::fs::read(root.join(name)).unwrap(), bytes);
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_drive_like_unix_filename_is_resolved_relative_to_its_playlist() {
    for (entry, output) in [
        ("C:Interlude.flac", "C_Interlude.flac"),
        ("1:/01.flac", "1_/01.flac"),
        ("@:/02.flac", "@_/02.flac"),
        (r"1:\03.flac", "1__03.flac"),
    ] {
        let mapping = BTreeMap::from([(
            path_key(&format!("/music/Album/{entry}")),
            PathBuf::from(format!("Album/{output}")),
        )]);
        let (rendered, removed) = remap(
            &format!("{entry}\n{entry}\n"),
            Some(Path::new("/music/Album/list.m3u")),
            Path::new("Album/list.m3u"),
            &mapping,
        )
        .unwrap();
        assert_eq!(rendered, format!("{output}\n{output}\n"), "{entry}");
        assert_eq!(removed, 0, "{entry}");
    }
}

#[test]
fn adapted_control_characters_in_names_and_titles_have_valid_selection_entries() {
    let mut file = crate::model::ScannedFile {
        path: "/music/Album/First\nSecond\u{7f}Third.flac".into(),
        size: 100,
        mtime: 0,
        tags: crate::tags::RawTags::default(),
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    };
    file.tags.insert("title", "First\nSecond\rTitle");
    let catalog = crate::model::build(vec![file], vec!["/music".into()], 0, &[]);
    let tracks: Vec<_> = catalog.tracks.iter().map(|track| track.id).collect();
    let mut plan = super::super::plan(
        &catalog,
        &tracks,
        &super::super::Recipe {
            extras: super::super::Extras::None,
            restrict_names: true,
            ..Default::default()
        },
    );
    plan.prepare_playlists(&catalog, &tracks).unwrap();
    let rendered = plan.items.last().unwrap().contents.as_ref().unwrap();
    assert!(rendered.contains("First Second Title\n"));
    assert_eq!(
        rendered
            .lines()
            .filter(|line| !line.starts_with('#'))
            .collect::<Vec<_>>(),
        vec!["Album/First_Second_Third.flac"]
    );

    let mut raw = super::super::plan(
        &catalog,
        &tracks,
        &super::super::Recipe {
            extras: super::super::Extras::None,
            restrict_names: false,
            ..Default::default()
        },
    );
    let directory = crate::store_lock::test_support::Directory::new("copy-playlist-bad-output");
    let companion = directory.path().join("sidecar.m3u8");
    let original = "#EXTM3U\nunselected.flac\n";
    std::fs::write(&companion, original).unwrap();
    raw.items.push(Item {
        image_member: None,
        sacd: None,
        source: companion.clone(),
        relative: PathBuf::from("sidecar.m3u8"),
        size: original.len() as u64,
        kind: ItemKind::Other,
        convert: None,
        contents: None,
    });
    let before = raw.clone();
    let error = raw.prepare_playlists(&catalog, &tracks).unwrap_err();
    assert!(error.contains("cannot be represented in M3U"), "{error}");
    assert_eq!(raw, before);
    assert_eq!(std::fs::read_to_string(companion).unwrap(), original);
}

#[test]
fn copied_companions_drop_unselected_audio_without_creating_another_playlist() {
    let directory = crate::store_lock::test_support::Directory::new("copy_omitted_companion");
    let audio = directory.path().join("01.flac");
    let playlist = directory.path().join("Album.m3u");
    let original = "#EXTM3U\n01.flac\n02.flac\n";
    std::fs::write(&playlist, original).unwrap();
    let mut plan = Plan {
        items: vec![
            Item {
                image_member: None,
                sacd: None,
                source: audio,
                relative: PathBuf::from("Album/01.flac"),
                size: 10,
                kind: ItemKind::Audio,
                convert: None,
                contents: None,
            },
            Item {
                image_member: None,
                sacd: None,
                source: playlist.clone(),
                relative: PathBuf::from("Album/Album.m3u"),
                size: original.len() as u64,
                kind: ItemKind::Other,
                convert: None,
                contents: None,
            },
        ],
        ..Default::default()
    };
    assert_eq!(plan.remap_playlists().unwrap(), 1);
    assert_eq!(plan.items.len(), 2);
    let text = plan.items[1].contents.as_deref().unwrap();
    assert!(text.contains("01.flac"));
    assert!(!text.contains("02.flac"));
    assert_eq!(std::fs::read_to_string(playlist).unwrap(), original);
}
