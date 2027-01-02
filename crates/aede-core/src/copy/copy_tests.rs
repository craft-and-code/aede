//! Tests for [`super`], split out of `mod.rs`.
//!
//! Declared there with `#[path]`, so this is still that module's own
//! child and still reaches its private items through `use super::*`.
//! Only the length of a file changed.

use super::*;
use crate::model::{self, ScannedFile};
use crate::tags::RawTags;

#[test]
fn a_copied_empty_sidecar_skips_on_resume_without_accepting_stale_empty_audio() {
    let temp = crate::store_lock::test_support::Directory::new("empty-copy-resume");
    let source = temp.path().join("empty.log");
    let target = temp.path().join("copy.log");
    std::fs::write(&source, b"").unwrap();
    assert_eq!(
        copy_one(&source, &target, 0, true, false).unwrap(),
        Wrote::Copied
    );
    assert_eq!(
        copy_one(&source, &target, 0, true, false).unwrap(),
        Wrote::Skipped
    );

    for verify_existing in [false, true] {
        assert_eq!(
            copy_one_checked(&source, &target, 0, false, false, verify_existing).unwrap(),
            Wrote::Skipped
        );
        for resume_target in [&target, &temp.path().join("pending.log")] {
            let error =
                copy_one_checked(&source, resume_target, 128, false, false, verify_existing)
                    .unwrap_err();
            assert!(error.contains("run aede scan"), "{error}");
        }
    }
    assert!(std::fs::read(&target).unwrap().is_empty());
    assert!(!temp.path().join("pending.log").exists());
}

fn file(path: &str, album: &str) -> ScannedFile {
    let mut tags = RawTags::default();
    for (key, value) in [
        ("title", "T"),
        ("artist", "A"),
        ("albumartist", "A"),
        ("album", album),
        ("date", "1990"),
    ] {
        tags.insert(key, value);
    }
    tags.properties.codec = "flac".into();
    tags.properties.bit_depth = Some(16);
    tags.properties.duration_ms = Some(1000);
    ScannedFile {
        path: path.into(),
        size: 1000,
        mtime: 0,
        tags,
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    }
}

fn catalog_of(paths: &[(&str, &str)], roots: &[&str]) -> Catalog {
    model::build(
        paths.iter().map(|(p, a)| file(p, a)).collect(),
        roots.iter().map(|r| (*r).to_string()).collect(),
        0,
        &[],
    )
}

fn all_tracks(catalog: &Catalog) -> Vec<Id> {
    catalog.tracks.iter().map(|t| t.id).collect()
}

#[test]
fn m0_audit_image_export_directories_stay_distinct_across_watched_roots() {
    let roots = [
        ["/root-a", "/root-b"],
        ["/root-a", "/longer-root-b"],
        [r"C:\root-a", r"C:\root-b"],
        [r"\\?\C:\root-a", r"\\?\C:\root-b"],
        [r"\\nas-a\music", r"\\nas-b\music"],
        [r"\\?\UNC\nas-a\music", r"\\?\UNC\nas-b\music"],
    ];
    let mut failures = Vec::new();
    for roots in roots {
        for packed in [false, true] {
            let mut scanned = Vec::new();
            for (index, root) in roots.into_iter().enumerate() {
                let separator = if root.starts_with('/') { '/' } else { '\\' };
                let members: Vec<_> = (1..=2)
                    .map(|number| {
                        let mut member = file(
                            &format!(
                                "{root}{separator}disc.iso.files{separator}Album{separator}{number:02}.flac"
                            ),
                            &format!("Edition {index}"),
                        );
                        member.tags.properties.container = "flac".into();
                        member.tags.properties.sample_rate = Some(44_100);
                        member.tags.properties.channels = Some(2);
                        member.tags.properties.lossless = true;
                        member
                    })
                    .collect();
                if packed {
                    let mut image = file(&format!("{root}{separator}disc.iso"), "unused");
                    image.size = 4096;
                    image.tags = RawTags {
                        properties: crate::tags::AudioProperties {
                            container: "iso".into(),
                            codec: "data-image".into(),
                            ..Default::default()
                        },
                        data_image: Some(crate::data_image::Metadata {
                            filesystem: "iso9660".into(),
                            entries: members
                                .into_iter()
                                .enumerate()
                                .map(|(index, member)| crate::data_image::Entry {
                                    chapter: None,
                                    path: format!("Album/{:02}.flac", index + 1),
                                    size: member.size,
                                    tags: member.tags,
                                    cue: None,
                                })
                                .collect(),
                        }),
                        ..Default::default()
                    };
                    scanned.push(image);
                } else {
                    scanned.extend(members);
                }
            }
            let catalog = model::build(
                scanned.clone(),
                roots.into_iter().map(String::from).collect(),
                7,
                &[],
            );
            // Every image has complete, valid cached selections; the planner
            // sees the same catalogue after a portable storage roundtrip.
            let catalog = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
            scanned.reverse();
            let permuted = model::build(
                scanned,
                roots.into_iter().map(String::from).collect(),
                7,
                &[],
            );
            let tracks = all_tracks(&catalog);
            let expected_keys: BTreeSet<_> = catalog
                .tracks
                .iter()
                .map(|track| track.source_key(&catalog.files[track.file_id as usize].path))
                .collect();
            for restrict_names in [false, true] {
                let recipe = Recipe {
                    extras: Extras::None,
                    restrict_names,
                    ..Default::default()
                };
                let planned = plan(&catalog, &tracks, &recipe);
                assert_eq!(planned, plan(&permuted, &all_tracks(&permuted), &recipe));
                assert!(planned.rejected.is_empty());
                assert!(planned.rootless.is_empty());
                assert_eq!(planned.items.len(), 4);
                assert_eq!(
                    planned
                        .items
                        .iter()
                        .filter_map(Item::source_key)
                        .collect::<BTreeSet<_>>(),
                    expected_keys,
                    "placement never changes a selected source's public identity"
                );
                let mut directories = BTreeMap::<String, BTreeSet<PathBuf>>::new();
                for item in &planned.items {
                    let source = item.source.to_str().unwrap();
                    let group = if packed { source } else { text::folder(source) };
                    directories
                        .entry(group.into())
                        .or_default()
                        .insert(item.relative.parent().unwrap().to_path_buf());
                }
                assert_eq!(directories.len(), 2);
                assert!(
                    directories.values().all(|parents| parents.len() == 1),
                    "members of one source directory stay grouped: {directories:?}"
                );
                let distinct: BTreeSet<_> = directories.values().flatten().collect();
                if distinct.len() != 2 {
                    failures.push(format!(
                        "roots={roots:?}, packed={packed}, safe={restrict_names}: {directories:?}"
                    ));
                }
            }
        }
    }
    // A real directory named like the virtual image export is a separate
    // source. Only Artist is shared; the image and ordinary album must not mix.
    for root in [
        "/music",
        r"C:\Music",
        r"\\?\C:\Music",
        r"\\nas\music",
        r"\\?\UNC\nas\music",
    ] {
        let separator = if root.starts_with('/') { '/' } else { '\\' };
        let mut scanned: Vec<_> = (1..=2)
            .map(|number| {
                let mut member = file(
                    &format!(
                        "{root}{separator}Artist{separator}disc.iso.files{separator}Album{separator}{number:02}.flac"
                    ),
                    "Ordinary edition",
                );
                member.tags.properties.container = "flac".into();
                member.tags.properties.sample_rate = Some(44_100);
                member.tags.properties.channels = Some(2);
                member.tags.properties.lossless = true;
                member
            })
            .collect();
        let entries = scanned
            .iter()
            .enumerate()
            .map(|(index, member)| {
                let mut tags = member.tags.clone();
                tags.fields.remove("album");
                tags.insert("album", "Image edition");
                crate::data_image::Entry {
                    chapter: None,
                    path: format!("Album/{:02}.flac", index + 1),
                    size: member.size,
                    tags,
                    cue: None,
                }
            })
            .collect();
        let mut image = file(
            &format!("{root}{separator}Artist{separator}disc.iso"),
            "unused",
        );
        image.size = 4096;
        image.tags = RawTags {
            properties: crate::tags::AudioProperties {
                container: "iso".into(),
                codec: "data-image".into(),
                ..Default::default()
            },
            data_image: Some(crate::data_image::Metadata {
                filesystem: "iso9660".into(),
                entries,
            }),
            ..Default::default()
        };
        scanned.push(image);
        let catalog = model::build(scanned, vec![root.into()], 7, &[]);
        let catalog = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
        let planned = plan(
            &catalog,
            &all_tracks(&catalog),
            &Recipe {
                extras: Extras::None,
                ..Default::default()
            },
        );
        assert!(planned.rejected.is_empty());
        assert!(planned.rootless.is_empty());
        assert_eq!(planned.items.len(), 4);
        assert!(
            planned
                .items
                .iter()
                .all(|item| item.relative.starts_with("Artist"))
        );
        let mut directories = BTreeMap::<bool, BTreeSet<PathBuf>>::new();
        for item in &planned.items {
            directories
                .entry(item.image_member.is_some())
                .or_default()
                .insert(item.relative.parent().unwrap().to_path_buf());
        }
        assert_eq!(directories.len(), 2);
        assert!(directories.values().all(|parents| parents.len() == 1));
        if directories
            .values()
            .flatten()
            .collect::<BTreeSet<_>>()
            .len()
            != 2
        {
            failures.push(format!("mixed sources, root={root:?}: {directories:?}"));
        }
    }
    assert!(
        failures.is_empty(),
        "different source directories must not merge their albums: {failures:#?}"
    );
}

#[test]
fn verified_copy_accepts_files_copied_with_read_only_permissions() {
    let dir = std::env::temp_dir().join(format!("aede_copy_read_only_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.flac");
    let destination = dir.join("copy.flac");
    std::fs::write(&source, b"read only audio").unwrap();
    let original_permissions = std::fs::metadata(&source).unwrap().permissions();
    let mut permissions = original_permissions.clone();
    permissions.set_readonly(true);
    std::fs::set_permissions(&source, permissions).unwrap();

    assert!(matches!(
        copy_one(&source, &destination, 15, true, false),
        Ok(Wrote::Copied)
    ));
    assert_eq!(std::fs::read(&destination).unwrap(), b"read only audio");
    assert!(
        std::fs::metadata(&destination)
            .unwrap()
            .permissions()
            .readonly()
    );

    for path in [&source, &destination] {
        std::fs::set_permissions(path, original_permissions.clone()).unwrap();
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn windows_copy_plans_keep_the_tree_and_refuse_destinations_inside_the_library() {
    for root in [
        r"C:\Music",
        r"\\?\C:\Music",
        r"\\nas\music",
        r"\\?\UNC\nas\music",
    ] {
        let path = format!("{root}\\Artist\\Album\\01.flac");
        let catalog = catalog_of(&[(&path, "Album")], &[root]);
        let plan = plan(
            &catalog,
            &all_tracks(&catalog),
            &Recipe {
                extras: Extras::None,
                ..Default::default()
            },
        );
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].source, PathBuf::from(&path));
        assert_eq!(
            plan.items[0].relative,
            PathBuf::from("Artist").join("Album").join("01.flac")
        );
        assert!(inside_a_watched_root(&catalog, Path::new(&format!("{root}\\backup"))).is_some());
        assert!(inside_a_watched_root(&catalog, Path::new(&format!("{root}-backup"))).is_none());
    }
}

#[test]
fn the_tree_is_kept_relative_to_the_root_that_holds_it() {
    // The whole promise of the command: what sat under the watched folder
    // arrives under the destination in the same shape.
    let catalog = catalog_of(
        &[
            ("/m/Ozzy/1980 Blizzard/01.flac", "Blizzard"),
            ("/m/Danzig/1994 Danzig 4/02.flac", "Danzig 4"),
        ],
        &["/m"],
    );
    let plan = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            ..Default::default()
        },
    );
    let places: Vec<PathBuf> = plan.items.iter().map(|i| i.relative.clone()).collect();
    assert_eq!(
        places,
        vec![
            PathBuf::from("Danzig/1994 Danzig 4/02.flac"),
            PathBuf::from("Ozzy/1980 Blizzard/01.flac"),
        ]
    );
    assert_eq!(plan.total_bytes(), 2000);
    assert!(plan.renamed.is_empty(), "nothing needed adapting");
}

#[test]
fn the_deepest_watched_root_decides_the_tree() {
    // Watching a folder and something inside it is legal. Taking the
    // shorter root would carry the intermediate folders into a destination
    // the user asked precisely to be rid of.
    let catalog = catalog_of(&[("/m/live/set/01.flac", "Set")], &["/m", "/m/live"]);
    let plan = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            ..Default::default()
        },
    );
    assert_eq!(plan.items[0].relative, Path::new("set/01.flac"));
}

#[test]
fn a_file_under_no_root_is_reported_and_not_invented_a_place_for() {
    // It has no tree to keep. Dropping it in at the top would silently mix
    // it in with the folders that do have one.
    let mut catalog = catalog_of(&[("/m/a/01.flac", "A")], &["/m"]);
    catalog.roots = vec!["/elsewhere".into()];
    let plan = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            ..Default::default()
        },
    );
    assert!(plan.items.is_empty());
    assert_eq!(plan.rootless, vec![PathBuf::from("/m/a/01.flac")]);
}

#[test]
fn copying_extras_skips_unwatched_audio_without_opening_its_old_folder() {
    let temp = crate::store_lock::test_support::Directory::new("unwatched-copy-companions");
    let watched = temp.path().join("watched");
    let missing = temp.path().join("old-volume").join("02.flac");
    let audio = watched.join("01.flac");
    let picture = watched.join("cover.png");
    std::fs::create_dir(&watched).unwrap();
    std::fs::write(&audio, b"audio").unwrap();
    std::fs::write(&picture, b"cover").unwrap();
    let catalog = catalog_of(
        &[
            (audio.to_str().unwrap(), "Watched album"),
            (missing.to_str().unwrap(), "Old album"),
        ],
        &[watched.to_str().unwrap()],
    );
    let mut tracks = all_tracks(&catalog);
    tracks.extend(all_tracks(&catalog));

    for extras in [Extras::Images, Extras::All] {
        let plan = plan(
            &catalog,
            &tracks,
            &Recipe {
                extras,
                ..Default::default()
            },
        );
        assert!(plan.rejected.is_empty(), "{:?}", plan.rejected);
        assert_eq!(plan.rootless, std::slice::from_ref(&missing));
        assert_eq!(plan.items.len(), 2);
        assert!(plan.items.iter().any(|item| item.source == audio));
        assert!(plan.items.iter().any(|item| item.source == picture));
    }
}

#[test]
fn one_file_reached_by_two_tracks_is_copied_once() {
    let catalog = catalog_of(&[("/m/a/01.flac", "A")], &["/m"]);
    let id = catalog.tracks[0].id;
    let plan = plan(
        &catalog,
        &[id, id, id],
        &Recipe {
            extras: Extras::None,
            ..Default::default()
        },
    );
    assert_eq!(plan.items.len(), 1);
}

#[test]
fn a_restricted_destination_renames_and_says_so() {
    // The punctuation a music library is full of and a card refuses. Every
    // change is reported: a copy whose names quietly differ from the
    // library cannot be compared against it afterwards.
    let catalog = catalog_of(
        &[(
            "/m/Pixies/Surfer Rosa/Where Is My Mind?.flac",
            "Surfer Rosa",
        )],
        &["/m"],
    );
    let plan = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            restrict_names: true,
            ..Default::default()
        },
    );
    assert_eq!(
        plan.items[0].relative,
        Path::new("Pixies/Surfer Rosa/Where Is My Mind_.flac")
    );
    assert_eq!(plan.renamed.len(), 1, "and it is reported");

    // Left alone when the destination takes them.
    let unrestricted = super::plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            ..Default::default()
        },
    );
    assert_eq!(
        unrestricted.items[0].relative,
        Path::new("Pixies/Surfer Rosa/Where Is My Mind?.flac")
    );
    assert!(unrestricted.renamed.is_empty());
}

#[test]
fn two_names_that_adapt_to_one_do_not_become_one_file() {
    // "1: Live" and "1? Live" both become "1_ Live". Writing the second
    // over the first would lose a track and report a complete copy.
    let catalog = catalog_of(
        &[("/m/a/1: Live.flac", "A"), ("/m/a/1? Live.flac", "A")],
        &["/m"],
    );
    let plan = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            restrict_names: true,
            ..Default::default()
        },
    );
    let places: BTreeSet<PathBuf> = plan.items.iter().map(|i| i.relative.clone()).collect();
    assert_eq!(places.len(), 2, "two files, two destinations: {places:?}");
}

#[test]
fn the_same_file_name_in_two_albums_is_not_renamed() {
    // Uniqueness is per folder. Forcing it across the tree would rename
    // half a library, where every album legitimately opens with an `01`.
    let catalog = catalog_of(&[("/m/a/01.flac", "A"), ("/m/b/01.flac", "B")], &["/m"]);
    let plan = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            restrict_names: true,
            ..Default::default()
        },
    );
    assert!(plan.renamed.is_empty(), "{:?}", plan.renamed);
    assert_eq!(plan.items.len(), 2);
}

#[test]
fn a_destination_inside_a_watched_root_is_refused() {
    // The next scan would read the copies as new files, the catalog would
    // double, and doctor would report every album as its own duplicate.
    let catalog = catalog_of(&[("/m/a/01.flac", "A")], &["/m"]);
    assert_eq!(
        inside_a_watched_root(&catalog, Path::new("/m/backup")).as_deref(),
        Some("/m")
    );
    // And the other way round: a destination that would swallow the root.
    assert_eq!(
        inside_a_watched_root(&catalog, Path::new("/")).as_deref(),
        Some("/m")
    );
    assert_eq!(
        inside_a_watched_root(&catalog, Path::new("/Volumes/USB")),
        None
    );
}

/// A catalog holding one file of a given codec, lossless or not.
fn catalog_of_codec(path: &str, codec: &str, lossless: bool) -> Catalog {
    let mut f = file(path, "A");
    f.tags.properties.codec = codec.into();
    f.tags.properties.lossless = lossless;
    f.tags.properties.duration_ms = Some(240_000);
    model::build(vec![f], vec!["/m".into()], 0, &[])
}

fn converted_to(catalog: &Catalog, target: transcode::Target) -> Option<transcode::Target> {
    let plan = plan(
        catalog,
        &all_tracks(catalog),
        &Recipe {
            extras: Extras::None,
            convert: Some(target),
            ..Default::default()
        },
    );
    plan.items[0].convert
}

#[test]
fn legacy_flac_image_members_use_their_own_extension_for_copy_planning() {
    let entries = [
        ("Album/01.FLAC", ""),
        ("Album/02.flac", "ogg"),
        ("Album/03.oga", ""),
        ("Album/04.flac", "flac"),
        ("Album/05?.flac", "flac"),
    ]
    .map(|(path, container)| {
        let mut tags = file(path, "Album").tags;
        tags.properties.container = container.into();
        tags.properties.lossless = true;
        crate::data_image::Entry {
            chapter: None,
            path: path.into(),
            size: 1000,
            tags,
            cue: None,
        }
    });
    let mut image = file("/m/disc.iso", "Image");
    image.tags.properties.container = "iso".into();
    image.tags.properties.codec = "data-image".into();
    image.tags.data_image = Some(crate::data_image::Metadata {
        filesystem: "iso9660".into(),
        entries: entries.into(),
    });
    let catalog = model::build(vec![image], vec!["/m".into()], 0, &[]);
    let catalog = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
    let planned = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            convert: Some(Target::Flac),
            restrict_names: true,
            ..Default::default()
        },
    );
    assert!(planned.rejected.is_empty());
    let results: Vec<_> = planned
        .items
        .iter()
        .map(|item| {
            (
                item.image_member.as_ref().unwrap().path.as_str(),
                item.convert,
                item.relative
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .unwrap(),
            )
        })
        .collect();
    assert_eq!(
        results,
        [
            ("Album/01.FLAC", None, "FLAC"),
            ("Album/02.flac", Some(Target::Flac), "flac"),
            ("Album/03.oga", Some(Target::Flac), "flac"),
            ("Album/04.flac", None, "flac"),
            ("Album/05?.flac", None, "flac"),
        ]
    );
    assert_eq!(
        planned.renamed,
        [
            Renamed {
                from: "disc.iso.files/Album/03.oga".into(),
                to: "disc.iso.files/Album/03.flac".into(),
            },
            Renamed {
                from: "disc.iso.files/Album/05?.flac".into(),
                to: "disc.iso.files/Album/05_.flac".into(),
            },
        ]
    );
}

#[test]
fn only_a_lossless_source_is_ever_encoded() {
    use transcode::Target;
    // The rule, and the three cases it settles at once.
    let flac = catalog_of_codec("/m/a/01.flac", "flac", true);
    assert_eq!(converted_to(&flac, Target::Mp3), Some(Target::Mp3));

    // Already lossy, lossy asked for: a second pass over a first one is
    // audible, and the file was already small, which was the point.
    let mp3 = catalog_of_codec("/m/a/01.mp3", "mp3", false);
    assert_eq!(
        converted_to(&mp3, Target::Opus),
        None,
        "copied as it stands"
    );

    // Already lossy, lossless asked for: the result would be larger than
    // the source and no better — lossless in name only. Producing it
    // deliberately would be absurd.
    assert_eq!(converted_to(&mp3, Target::Flac), None);

    // Already in the target format: nothing to do.
    let already = catalog_of_codec("/m/a/01.mp3", "mp3", false);
    assert_eq!(converted_to(&already, Target::Mp3), None);
    let flac_to_flac = catalog_of_codec("/m/a/01.flac", "flac", true);
    assert_eq!(converted_to(&flac_to_flac, Target::Flac), None);

    // Lossless to lossless, different format: the reason to convert a WAV
    // rip at all.
    let wav = catalog_of_codec("/m/a/01.wav", "pcm", true);
    assert_eq!(converted_to(&wav, Target::Flac), Some(Target::Flac));
}

#[test]
fn a_converted_file_carries_the_new_extension() {
    use transcode::Target;
    let catalog = catalog_of_codec("/m/a/01 Crazy Train.flac", "flac", true);
    let plan = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            convert: Some(Target::Mp3),
            ..Default::default()
        },
    );
    assert_eq!(plan.items[0].relative, Path::new("a/01 Crazy Train.mp3"));
    assert_eq!(plan.converted(), 1);
    assert!(plan.size_is_estimated(), "an encoder's output is a guess");
}

#[test]
fn a_lossy_conversion_with_unknown_duration_budgets_the_source_size() {
    let mut catalog = catalog_of_codec("/m/a/01.flac", "flac", true);
    let source = &mut catalog.files[0];
    source.size = 12_345;
    for duration in [None, Some(0), Some(1000)] {
        catalog.files[0].properties.duration_ms = duration;
        let plan = plan(
            &catalog,
            &all_tracks(&catalog),
            &Recipe {
                extras: Extras::None,
                convert: Some(Target::Opus),
                quality: Some(transcode::Quality::Bitrate(128)),
                ..Default::default()
            },
        );
        assert!(plan.rejected.is_empty());
        assert_eq!(plan.converted(), 1);
        assert_eq!(
            plan.total_bytes(),
            if duration == Some(1000) {
                16_000
            } else {
                12_345
            }
        );
    }
}

#[test]
fn dsd_conversion_estimates_use_source_size_when_duration_is_missing() {
    use aede_audio::dsd::ListeningRate;

    let mut catalog = catalog_of_codec("/m/a/01.dsf", "dsd", true);
    let source = &mut catalog.files[0];
    source.size = 50_000_000;
    source.properties.bit_depth = Some(1);
    source.properties.duration_ms = None;
    source.properties.channels = Some(0);
    let tracks = all_tracks(&catalog);
    for (convert, rate, min_pcm_bytes) in [
        (Target::Wav, ListeningRate::Hz88200, 100_000_000),
        (Target::Wav, ListeningRate::Hz352800, 150_000_000),
        (Target::Flac, ListeningRate::Hz352800, 150_000_000),
    ] {
        let recipe = Recipe {
            extras: Extras::None,
            convert: Some(convert),
            dsd_pcm_rate: rate,
            ..Default::default()
        };
        let planned = plan(&catalog, &tracks, &recipe);
        assert!(planned.rejected.is_empty());
        assert_eq!(planned.converted(), 1);
        assert!(
            planned.total_bytes() >= min_pcm_bytes,
            "{convert:?} {rate:?}"
        );
        let mut known_duration = catalog.clone();
        known_duration.files[0].properties.duration_ms = Some(1000);
        let planned = plan(&known_duration, &tracks, &recipe);
        assert!(planned.rejected.is_empty());
        assert!(planned.total_bytes() > 100_000, "{convert:?}");
    }
}

#[test]
fn wave_plan_accounts_for_output_pcm_width_rate_and_channels() {
    for (codec, depth, width) in [("flac", 20, 3u64), ("pcm_float", 32, 4), ("fl64", 64, 8)] {
        let mut catalog = catalog_of_codec("/m/a/01.flac", codec, true);
        let source = &mut catalog.files[0];
        source.size = 1000;
        source.properties.duration_ms = Some(1000);
        source.properties.sample_rate = Some(48_000);
        source.properties.channels = Some(2);
        source.properties.bit_depth = Some(depth);
        let plan = plan(
            &catalog,
            &all_tracks(&catalog),
            &Recipe {
                extras: Extras::None,
                convert: Some(Target::Wav),
                ..Default::default()
            },
        );
        let data_bytes = 48_000 * 2 * width;
        assert!(plan.rejected.is_empty());
        assert_eq!(plan.converted(), 1);
        assert!(
            plan.total_bytes() > data_bytes,
            "{codec}: WAV also needs a header"
        );
        assert!(
            plan.total_bytes() < data_bytes + 2048,
            "{codec}: estimate the chosen width"
        );
    }
}

#[test]
fn wave_plan_uses_the_source_bitrate_if_the_duration_is_unknown() {
    let mut catalog = catalog_of_codec("/m/a/01.flac", "flac", true);
    let source = &mut catalog.files[0];
    source.size = 1_000_000;
    source.properties.duration_ms = None;
    source.properties.sample_rate = Some(48_000);
    source.properties.channels = Some(2);
    source.properties.bit_depth = Some(24);
    let tracks = all_tracks(&catalog);
    let recipe = Recipe {
        extras: Extras::None,
        convert: Some(Target::Wav),
        ..Default::default()
    };
    for (bitrate, expected) in [
        (Some(320), 7_200_332),
        (Some(4_000), 2_000_000),
        (Some(0), 2_000_000),
        (None, 2_000_000),
    ] {
        catalog.files[0].properties.bitrate_kbps = bitrate;
        let output = plan(&catalog, &tracks, &recipe);
        assert!(output.rejected.is_empty());
        assert_eq!(output.converted(), 1);
        assert_eq!(output.total_bytes(), expected, "source bitrate {bitrate:?}");
    }
}

#[test]
fn sacd_titles_with_slashes_remain_single_output_filenames() {
    let mut image = file("/m/Artist/Album.iso", "Album");
    image.tags.properties.codec = "dsd".into();
    image.tags.properties.lossless = true;
    image.tags.properties.bit_depth = Some(1);
    image.tags.properties.channels = Some(2);
    image.tags.sacd = Some(crate::sacd::Metadata {
        tracks: vec![crate::sacd::Entry {
            selection: crate::sacd::Selection {
                area: 0,
                track: 0,
                first_frame: 0,
                frames: 75,
            },
            number: 1,
            title: Some("Suite / Coda".into()),
        }],
    });
    let catalog = model::build(vec![image], vec!["/m".into()], 0, &[]);
    let tracks = all_tracks(&catalog);
    for restrict_names in [false, true] {
        for (convert, extension) in [(None, "dff"), (Some(Target::Wav), "wav")] {
            let mut planned = plan(
                &catalog,
                &tracks,
                &Recipe {
                    extras: Extras::None,
                    restrict_names,
                    convert,
                    ..Default::default()
                },
            );
            assert!(planned.rejected.is_empty());
            let output = format!("Artist/Album - 01 - Suite _ Coda.{extension}");
            assert_eq!(planned.items.len(), 1);
            assert_eq!(planned.items[0].relative, Path::new(&output));
            planned.prepare_playlists(&catalog, &tracks).unwrap();
            let playlist = planned.items.last().unwrap().contents.as_deref().unwrap();
            assert_eq!(
                crate::playlist::entry_lines(playlist).next(),
                Some((2, output.as_str()))
            );
        }
    }
    assert_eq!(catalog.tracks[0].title, "Suite / Coda");
}

#[test]
fn sacd_plan_refuses_wav_beyond_the_riff_container_limit() {
    use aede_audio::dsd::ListeningRate;

    let mut image = file("/m/Album.iso", "Album");
    image.tags.properties.codec = "dsd".into();
    image.tags.properties.channels = Some(6);
    let selection = crate::sacd::Selection {
        area: 0,
        track: 0,
        first_frame: 0,
        frames: 190_000,
    };
    image.tags.sacd = Some(crate::sacd::Metadata {
        tracks: vec![crate::sacd::Entry {
            selection,
            number: 1,
            title: None,
        }],
    });
    let catalog = model::build(vec![image], vec!["/m".into()], 0, &[]);
    let tracks = all_tracks(&catalog);
    for (target, rate, rejected) in [
        (Target::Wav, ListeningRate::Hz88200, false),
        (Target::Wav, ListeningRate::Hz176400, true),
        (Target::Flac, ListeningRate::Hz176400, false),
    ] {
        let planned = plan(
            &catalog,
            &tracks,
            &Recipe {
                extras: Extras::None,
                convert: Some(target),
                dsd_pcm_rate: rate,
                ..Default::default()
            },
        );
        if rejected {
            assert!(planned.items.is_empty());
            assert_eq!(planned.rejected.len(), 1);
            assert!(planned.rejected[0].reason.contains("RIFF 4 GiB"));
        } else {
            assert!(planned.rejected.is_empty());
            assert_eq!(planned.items.len(), 1);
            assert_eq!(planned.items[0].convert, Some(target));
        }
    }
}

#[test]
fn a_sidecar_that_grew_after_empty_planning_is_not_written_or_replaced() {
    let temp = crate::store_lock::test_support::Directory::new("growing-copy-sidecar");
    let source = temp.path().join("source.log");
    let pending = temp.path().join("pending.log");
    let existing = temp.path().join("existing.log");
    std::fs::write(&source, b"").unwrap();
    let planned_size = std::fs::metadata(&source).unwrap().len();
    std::fs::write(&source, b"new report content").unwrap();
    std::fs::write(&existing, b"previous copy").unwrap();
    for (target, replace) in [(&pending, false), (&existing, true)] {
        let result = copy_one(&source, target, planned_size, true, replace).unwrap_err();
        assert!(result.contains("source size changed from 0"), "{result}");
    }
    assert!(!pending.exists());
    assert_eq!(std::fs::read(existing).unwrap(), b"previous copy");
    assert_eq!(std::fs::read(source).unwrap(), b"new report content");
}

#[test]
fn wave_plan_refuses_unsupported_source_precision_before_conversion() {
    for (path, container, codec, depth, rejected, converted) in [
        ("/m/a/alpha.aiff", "aiff", "pcm", 40, true, 0),
        ("/m/a/alpha.aiff", "aiff", "pcm_float", 24, true, 0),
        ("/m/a/alpha.aiff", "aiff", "pcm", 24, false, 1),
        ("/m/a/alpha.aiff", "aiff", "pcm_float", 64, false, 1),
        ("/m/a/alpha.dsf", "dsf", "dsd", 1, false, 1),
        ("/m/a/alpha.wav", "wav", "pcm", 40, false, 0),
    ] {
        let mut catalog = catalog_of_codec(path, codec, true);
        let properties = &mut catalog.files[0].properties;
        properties.container = container.into();
        properties.bit_depth = Some(depth);
        let plan = plan(
            &catalog,
            &all_tracks(&catalog),
            &Recipe {
                extras: Extras::None,
                convert: Some(Target::Wav),
                ..Default::default()
            },
        );
        assert_eq!(plan.rejected.len(), usize::from(rejected), "{path} {depth}");
        assert_eq!(plan.converted(), converted, "{path} {depth}");
        assert_eq!(plan.items.len(), usize::from(!rejected), "{path} {depth}");
        if rejected {
            assert!(plan.rejected[0].reason.contains("unsupported"));
        }
    }
}

#[test]
fn two_sources_landing_on_one_name_do_not_become_one_file() {
    use transcode::Target;
    // `01.flac` and `01.wav` both want to be `01.mp3`. Writing the second
    // over the first would lose a track and report a complete copy — which
    // is why the extension changes before the name is placed.
    let mut a = file("/m/a/01.flac", "A");
    a.tags.properties.lossless = true;
    a.tags.properties.duration_ms = Some(1000);
    let mut b = file("/m/a/01.wav", "A");
    b.tags.properties.codec = "pcm".into();
    b.tags.properties.lossless = true;
    b.tags.properties.duration_ms = Some(1000);
    let catalog = model::build(vec![a, b], vec!["/m".into()], 0, &[]);
    let plan = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            convert: Some(Target::Mp3),
            ..Default::default()
        },
    );
    let places: BTreeSet<PathBuf> = plan.items.iter().map(|i| i.relative.clone()).collect();
    assert_eq!(places.len(), 2, "two sources, two destinations: {places:?}");
}

#[test]
fn a_title_whose_own_dot_is_not_an_extension_keeps_it() {
    use transcode::Target;
    // `Path::set_extension` takes everything after the first dot on some
    // platforms and would turn this into `Vol.mp3`.
    assert_eq!(
        with_extension("a/Vol. 2 - Live.flac", "mp3"),
        "a/Vol. 2 - Live.mp3"
    );
    assert_eq!(with_extension("no folder.flac", "opus"), "no folder.opus");
    assert_eq!(
        with_extension("a/no extension", "mp3"),
        "a/no extension.mp3"
    );
    let _ = Target::Mp3;
}

#[test]
fn a_cover_and_an_extended_tag_lost_to_wav_are_both_counted() {
    use transcode::Target;
    // The source carries an embedded cover and a composer tag, neither of
    // which a `--compress wav` file can hold — the first because ffmpeg
    // refuses to mux a picture into a WAV at all, the second because the
    // format's legacy INFO chunk has no field for it.
    let mut f = file("/m/a/01.flac", "A");
    f.tags.properties.lossless = true;
    f.tags.properties.duration_ms = Some(1000);
    f.tags.has_embedded_art = true;
    f.tags.insert("composer", "Miles Davis");
    let catalog = model::build(vec![f], vec!["/m".into()], 0, &[]);
    let wav_plan = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            convert: Some(Target::Wav),
            ..Default::default()
        },
    );
    assert_eq!(wav_plan.covers_the_target_cannot_hold, 1);
    assert_eq!(wav_plan.tags_the_target_cannot_hold, 1);

    // The same file converted to MP3 loses neither: MP3 carries the cover and
    // its tag format takes an arbitrary key.
    let mp3_plan = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            convert: Some(Target::Mp3),
            ..Default::default()
        },
    );
    assert_eq!(mp3_plan.covers_the_target_cannot_hold, 0);
    assert_eq!(mp3_plan.tags_the_target_cannot_hold, 0);

    // A plain copy encodes nothing, so neither count applies to it either.
    let uncoverted = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            ..Default::default()
        },
    );
    assert_eq!(uncoverted.covers_the_target_cannot_hold, 0);
    assert_eq!(uncoverted.tags_the_target_cannot_hold, 0);
}

#[test]
fn a_word_that_names_no_extras_is_refused_rather_than_guessed_at() {
    assert_eq!(Extras::parse("cover"), Some(Extras::Cover));
    assert_eq!(Extras::parse("COVERS"), Some(Extras::Cover));
    assert_eq!(Extras::parse("none"), Some(Extras::None));
    assert_eq!(Extras::parse("everything"), None);
}

#[test]
fn copy_extras_respect_catalogue_exclusions_and_keep_neighboring_folders() {
    let temp = crate::store_lock::test_support::Directory::new("excluded-companions");
    let root = temp.path().canonicalize().unwrap();
    let album = root.join("Album");
    let excluded = album.join("private");
    let public = album.join("private-edition");
    for folder in [&excluded, &public] {
        std::fs::create_dir_all(folder).unwrap();
        for file in ["art.png", "rip.log"] {
            std::fs::write(folder.join(file), b"fixture").unwrap();
        }
    }
    let audio = album.join("01.flac");
    std::fs::write(&audio, b"audio").unwrap();
    let mut catalog = catalog_of(
        &[(audio.to_str().unwrap(), "Album")],
        &[root.to_str().unwrap()],
    );
    catalog.excluded.push(excluded.to_str().unwrap().into());

    let selection = all_tracks(&catalog);
    for (extras, expected) in [
        (Extras::Images, vec!["art.png"]),
        (Extras::All, vec!["art.png", "rip.log"]),
    ] {
        let plan = plan(
            &catalog,
            &selection,
            &Recipe {
                extras,
                ..Default::default()
            },
        );
        assert!(plan.rejected.is_empty());
        let sources: Vec<_> = plan
            .items
            .iter()
            .filter(|item| item.kind == ItemKind::Other)
            .map(|item| item.source.clone())
            .collect();
        assert_eq!(
            sources,
            expected
                .into_iter()
                .map(|name| public.join(name))
                .collect::<Vec<_>>()
        );
    }

    for (folder, expected) in [(&excluded, false), (&public, true)] {
        let cover = folder.join("art.png");
        catalog.releases[0].cover_path = Some(cover.to_str().unwrap().into());
        let result = plan(&catalog, &selection, &Recipe::default());
        assert!(result.rejected.is_empty());
        assert!(result.items.iter().any(|item| item.source == audio));
        assert_eq!(
            result.items.iter().any(|item| item.source == cover),
            expected,
            "{}",
            cover.display()
        );
    }
}

#[test]
fn local_and_streamed_plans_refuse_missing_or_nonregular_catalogued_covers() {
    let temp = crate::store_lock::test_support::Directory::new("cover-source-size");
    let root = temp.path();
    let album = root.join("Album");
    std::fs::create_dir(&album).unwrap();
    let audio = album.join("track.flac");
    let cover = album.join("cover.png");
    std::fs::write(&audio, b"audio").unwrap();
    let mut catalog = catalog_of(
        &[(audio.to_str().unwrap(), "Album")],
        &[root.to_str().unwrap()],
    );
    catalog.releases[0].cover_path = Some(cover.to_str().unwrap().into());
    let selection = all_tracks(&catalog);
    let recipe = Recipe::default();
    let plans = || {
        [
            plan(&catalog, &selection, &recipe),
            plan_streamed_originals(&catalog, &selection, &recipe, &[]),
        ]
    };

    for exists_as_directory in [false, true] {
        if exists_as_directory {
            std::fs::create_dir(&cover).unwrap();
        }
        for result in plans() {
            assert_eq!(result.rejected.len(), 1, "{result:?}");
            assert_eq!(result.rejected[0].source, cover);
            assert_eq!(result.items.len(), 1, "{result:?}");
            assert_eq!(result.items[0].source, audio);
        }
    }

    std::fs::remove_dir(&cover).unwrap();
    std::fs::write(&cover, b"").unwrap();
    for result in plans() {
        assert!(result.rejected.is_empty(), "{result:?}");
        let item = result
            .items
            .iter()
            .find(|item| item.source == cover)
            .unwrap();
        assert_eq!(item.kind, ItemKind::Cover);
        assert_eq!(item.size, 0);
    }
}

#[test]
fn individually_excluded_companions_are_omitted_from_local_and_streamed_plans() {
    let temp = crate::store_lock::test_support::Directory::new("excluded-companion-files");
    let root = temp.path().canonicalize().unwrap();
    let album = root.join("Album");
    let extras_dir = album.join("Booklet");
    std::fs::create_dir_all(&extras_dir).unwrap();
    let audio = album.join("01.flac");
    let cover = album.join("cover.png");
    let private = extras_dir.join("private.pdf");
    let kept = extras_dir.join("companion.png");
    for path in [&audio, &cover, &private, &kept] {
        std::fs::write(path, b"fixture").unwrap();
    }
    let mut catalog = catalog_of(
        &[(audio.to_str().unwrap(), "Album")],
        &[root.to_str().unwrap()],
    );
    catalog.excluded = [&cover, &private]
        .into_iter()
        .map(|path| path.to_str().unwrap().into())
        .collect();
    let tracks = all_tracks(&catalog);
    for extras in [Extras::Images, Extras::All] {
        let recipe = Recipe {
            extras,
            ..Default::default()
        };
        for result in [
            plan(&catalog, &tracks, &recipe),
            plan_streamed_originals(&catalog, &tracks, &recipe, &catalog.excluded),
        ] {
            assert!(result.rejected.is_empty());
            let sources: BTreeSet<_> = result.items.into_iter().map(|item| item.source).collect();
            assert_eq!(sources, BTreeSet::from([audio.clone(), kept.clone()]));
        }
    }
}

#[test]
#[cfg(unix)]
fn copy_extras_respect_a_physical_exclusion_under_a_followed_album_alias() {
    let temp = crate::store_lock::test_support::Directory::new("excluded-alias-companions");
    let root = temp.path().canonicalize().unwrap();
    let album = root.join("Album");
    let excluded = album.join("private");
    std::fs::create_dir_all(&excluded).unwrap();
    std::fs::write(excluded.join("cover.png"), b"private").unwrap();
    std::fs::write(album.join("cover.png"), b"public").unwrap();
    std::fs::write(album.join("01.flac"), b"audio").unwrap();
    let alias = root.join("Album alias");
    std::os::unix::fs::symlink(&album, &alias).unwrap();
    let mut catalog = catalog_of(
        &[(alias.join("01.flac").to_str().unwrap(), "Album")],
        &[root.to_str().unwrap()],
    );
    catalog.excluded.push(excluded.to_str().unwrap().into());

    let plan = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::Images,
            ..Default::default()
        },
    );
    assert!(plan.rejected.is_empty());
    let sources: Vec<_> = plan
        .items
        .iter()
        .filter(|item| item.kind == ItemKind::Other)
        .map(|item| item.source.clone())
        .collect();
    assert_eq!(sources, [alias.join("cover.png")]);
}

#[test]
#[cfg(unix)]
fn the_default_cover_omits_a_link_into_an_excluded_folder() {
    let temp = crate::store_lock::test_support::Directory::new("excluded-linked-cover");
    let root = temp.path().canonicalize().unwrap();
    let album = root.join("Album");
    let private = root.join("Private");
    std::fs::create_dir(&album).unwrap();
    std::fs::create_dir(&private).unwrap();
    let audio = album.join("01.flac");
    let cover = album.join("cover.png");
    let target = private.join("art.png");
    std::fs::write(&audio, b"audio").unwrap();
    std::fs::write(&target, b"private art").unwrap();
    std::os::unix::fs::symlink(&target, &cover).unwrap();
    let mut catalog = catalog_of(
        &[(audio.to_str().unwrap(), "Album")],
        &[root.to_str().unwrap()],
    );
    catalog.excluded.push(private.to_str().unwrap().into());
    catalog.releases[0].cover_path = Some(cover.to_str().unwrap().into());

    let result = plan(&catalog, &all_tracks(&catalog), &Recipe::default());
    assert!(result.rejected.is_empty());
    assert_eq!(result.items.len(), 1);
    assert_eq!(result.items[0].source, audio);
}

#[test]
fn companion_selection_skips_hidden_files_and_directories() {
    let temp = crate::store_lock::test_support::Directory::new("hidden-companions");
    let album = temp.path().join("Album");
    for folder in [".cache", "artwork"] {
        std::fs::create_dir_all(album.join(folder)).unwrap();
    }
    for file in [
        "01.flac",
        "cover.jpg",
        ".thumb.jpg",
        ".cache/cache.jpg",
        ".cache/notes.txt",
        "artwork/page.png",
        "artwork/.thumb.jpg",
    ] {
        std::fs::write(album.join(file), b"fixture").unwrap();
    }
    for extras in [Extras::Images, Extras::All] {
        let found = beside(album.to_str().unwrap(), extras, &|_| Ok(false), false).unwrap();
        let found: Vec<_> = found.iter().map(PathBuf::from).collect();
        assert_eq!(
            found,
            [
                album.join("artwork").join("page.png"),
                album.join("cover.jpg")
            ]
        );
    }
}

#[test]
#[cfg(target_os = "linux")]
fn copy_refuses_an_unrepresentable_companion_without_aliasing_a_valid_name() {
    use std::os::unix::ffi::OsStringExt;

    let temp = crate::store_lock::test_support::Directory::new("non-utf8-companion");
    let album = temp.path().join("Album");
    std::fs::create_dir(&album).unwrap();
    let audio = album.join("01.flac");
    let invalid = album.join(std::ffi::OsString::from_vec(b"cover\xff.jpg".to_vec()));
    let valid = album.join("cover\u{fffd}.jpg");
    std::fs::write(&audio, b"audio").unwrap();
    std::fs::write(&invalid, b"first image").unwrap();
    std::fs::write(&valid, b"different image").unwrap();
    let catalog = catalog_of(
        &[(audio.to_str().unwrap(), "Album")],
        &[temp.path().to_str().unwrap()],
    );
    let tracks = all_tracks(&catalog);
    for extras in [Extras::Images, Extras::All] {
        let result = plan(
            &catalog,
            &tracks,
            &Recipe {
                extras,
                ..Default::default()
            },
        );
        assert_eq!(result.rejected.len(), 1);
        assert_eq!(result.rejected[0].source, invalid);
        assert!(result.rejected[0].reason.contains("UTF-8"));
    }

    std::fs::remove_file(invalid).unwrap();
    let result = plan(
        &catalog,
        &tracks,
        &Recipe {
            extras: Extras::Images,
            ..Default::default()
        },
    );
    assert!(result.rejected.is_empty());
    assert!(result.items.iter().any(|item| item.source == valid));
}

#[test]
fn extras_reach_one_level_into_a_subfolder_beside_the_audio() {
    // Aède writes what it draws beside a track into a subfolder of its own —
    // `spectrograms/` — rather than loose next to the audio file, and
    // `beside` used to look at the album folder's own files only: a
    // directory entry there failed `file_type().is_file()` and was skipped
    // outright, whatever `--extras` asked for. Both `Extras::Images` and
    // `Extras::All` document reaching a spectrogram; neither did.
    let dir = std::env::temp_dir().join(format!(
        "aede_copy_extras_subfolder_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let album = dir.join("Danzig").join("1994 Danzig 4");
    std::fs::create_dir_all(album.join("spectrograms")).unwrap();
    std::fs::write(album.join("02.flac"), b"fake audio").unwrap();
    std::fs::write(album.join("cover.jpg"), b"fake cover").unwrap();
    std::fs::write(album.join("spectrograms").join("02.png"), b"fake png").unwrap();
    // A subfolder inside the subfolder is one level too many, and must not
    // appear: nothing Aède writes today is shaped like that, and reaching
    // for it would be a guess.
    std::fs::create_dir_all(album.join("spectrograms").join("too-deep")).unwrap();
    std::fs::write(
        album.join("spectrograms").join("too-deep").join("x.png"),
        b"should not travel",
    )
    .unwrap();

    let audio_path = album.join("02.flac").to_string_lossy().to_string();
    let catalog = catalog_of(&[(&audio_path, "Danzig 4")], &[dir.to_str().unwrap()]);
    let plan = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::All,
            ..Default::default()
        },
    );
    let extras: Vec<PathBuf> = plan
        .items
        .iter()
        .filter(|i| i.kind == ItemKind::Other)
        .map(|i| i.relative.clone())
        .collect();
    assert!(
        extras.iter().any(|p| p.ends_with("spectrograms/02.png")),
        "the spectrogram must travel too: {extras:?}"
    );
    assert!(
        extras.iter().any(|p| p.ends_with("cover.jpg")),
        "an ordinary file beside the audio must still travel: {extras:?}"
    );
    assert!(
        !extras
            .iter()
            .any(|p| p.components().any(|c| c.as_os_str() == "too-deep")),
        "a second level down is not walked: {extras:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn distinct_adapted_album_folders_remain_distinct() {
    let catalog = catalog_of(
        &[
            ("/m/Album:Live/01.flac", "A"),
            ("/m/Album?Live/02.flac", "B"),
        ],
        &["/m"],
    );
    let result = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            restrict_names: true,
            ..Default::default()
        },
    );
    assert_ne!(
        result.items[0].relative.parent(),
        result.items[1].relative.parent()
    );
}

#[test]
fn case_variants_cannot_collide_on_a_portable_destination() {
    let catalog = catalog_of(
        &[("/m/Artist/01.flac", "A"), ("/m/artist/01.flac", "B")],
        &["/m"],
    );
    let result = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            ..Default::default()
        },
    );
    let paths: BTreeSet<String> = result
        .items
        .iter()
        .map(|item| item.relative.to_string_lossy().to_lowercase())
        .collect();
    assert_eq!(paths.len(), 2);
}

#[cfg(unix)]
#[test]
fn a_preexisting_partial_symlink_cannot_redirect_a_copy() {
    let dir =
        std::env::temp_dir().join(format!("aede_copy_partial_symlink_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.flac");
    let victim = dir.join("victim.flac");
    let destination = dir.join("output.flac");
    std::fs::write(&source, b"new audio").unwrap();
    std::fs::write(&victim, b"original").unwrap();
    std::os::unix::fs::symlink(&victim, partial_path(&destination)).unwrap();
    assert_eq!(
        copy_one(&source, &destination, 9, true, false).unwrap(),
        Wrote::Copied
    );
    assert_eq!(std::fs::read(&victim).unwrap(), b"original");
    assert_eq!(std::fs::read(&destination).unwrap(), b"new audio");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[test]
fn an_existing_destination_symlink_is_refused_even_when_size_matches() {
    let dir = std::env::temp_dir().join(format!("aede_copy_target_symlink_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.flac");
    let victim = dir.join("victim.flac");
    let destination = dir.join("output.flac");
    std::fs::write(&source, b"new audio").unwrap();
    std::fs::write(&victim, b"unchanged").unwrap();
    std::os::unix::fs::symlink(&victim, &destination).unwrap();
    assert!(copy_one(&source, &destination, 9, false, false).is_err());
    assert_eq!(std::fs::read(&victim).unwrap(), b"unchanged");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn equal_directory_names_in_distinct_roots_remain_separate() {
    let catalog = catalog_of(
        &[
            ("/first/Album/01.flac", "A"),
            ("/second/Album/02.flac", "B"),
        ],
        &["/first", "/second"],
    );
    let result = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            ..Default::default()
        },
    );
    assert_ne!(
        result.items[0].relative.parent(),
        result.items[1].relative.parent()
    );
}

#[test]
fn replacing_a_source_with_itself_is_refused() {
    let path = std::env::temp_dir().join(format!("aede_copy_self_{}.flac", std::process::id()));
    std::fs::write(&path, b"original").unwrap();
    assert!(copy_one(&path, &path, 8, true, true).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"original");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn composed_and_decomposed_unicode_names_have_distinct_portable_outputs() {
    let catalog = catalog_of(
        &[
            ("/one/Caféteria/01.flac", "A"),
            ("/two/Cafe\u{301}teria/01.flac", "B"),
            ("/three/Album/Café.flac", "C"),
            ("/three/Album/Cafe\u{301}.flac", "C"),
        ],
        &["/one", "/two", "/three"],
    );
    let result = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            restrict_names: true,
            ..Default::default()
        },
    );
    let first = result
        .items
        .iter()
        .find(|item| item.source.to_string_lossy().starts_with("/one/"))
        .unwrap();
    let second = result
        .items
        .iter()
        .find(|item| item.source.to_string_lossy().starts_with("/two/"))
        .unwrap();
    assert_ne!(first.relative.parent(), second.relative.parent());
    let files: Vec<_> = result
        .items
        .iter()
        .filter(|item| item.relative.parent() == Some(Path::new("Album")))
        .collect();
    assert_eq!(files.len(), 2);
    assert!(
        files
            .iter()
            .any(|item| item.relative.to_string_lossy().contains("(2)"))
    );
}

#[test]
fn alac_in_m4a_is_encoded_when_aac_is_requested() {
    let catalog = catalog_of_codec("/m/Album/01.m4a", "alac", true);
    assert_eq!(
        converted_to(&catalog, transcode::Target::Aac),
        Some(transcode::Target::Aac)
    );
}

#[test]
fn flac_inside_ogg_is_encoded_to_the_native_flac_container() {
    let mut source = file("/m/Album/01.ogg", "Album");
    source.tags.properties.codec = "flac".into();
    source.tags.properties.container = "ogg".into();
    source.tags.properties.lossless = true;
    let catalog = model::build(vec![source], vec!["/m".into()], 0, &[]);
    assert_eq!(
        converted_to(&catalog, transcode::Target::Flac),
        Some(transcode::Target::Flac)
    );
}

#[test]
fn wav_aliases_are_already_in_the_requested_format() {
    let mut source = file("/m/Album/float.wave", "Album");
    source.tags.properties.codec = "pcm_float".into();
    source.tags.properties.container = "wav".into();
    source.tags.properties.lossless = true;
    source.tags.properties.bit_depth = Some(32);
    let catalog = model::build(vec![source], vec!["/m".into()], 0, &[]);
    assert_eq!(converted_to(&catalog, transcode::Target::Wav), None);
}

#[test]
fn a_float_source_cannot_be_planned_as_lossless_integer_flac() {
    let catalog = catalog_of_codec("/m/Album/01.wave", "pcm_float", true);
    let result = plan(
        &catalog,
        &all_tracks(&catalog),
        &Recipe {
            extras: Extras::None,
            convert: Some(transcode::Target::Flac),
            ..Default::default()
        },
    );
    assert!(result.items.is_empty());
    assert_eq!(result.rejected.len(), 1);
    assert!(result.rejected[0].reason.contains("floating-point PCM"));
}

#[test]
fn staged_preview_uses_the_member_filename_and_refuses_unsupported_conversions() {
    let catalog = catalog_of(&[("/music/image.iso", "Example")], &["/music"]);
    let mut member = catalog.files[0].clone();
    member.properties.codec = "flac".into();
    member.properties.lossless = true;
    assert!(member.properties.container.is_empty());
    assert_eq!(
        staged_output_path(&member, "image.iso.files/01.flac", Some(Target::Flac)).unwrap(),
        PathBuf::from("image.iso.files/01.flac")
    );

    member.properties.codec = "pcm_float".into();
    member.properties.container = "wav".into();
    member.properties.bit_depth = Some(32);
    assert!(
        staged_output_path(&member, "image.iso.files/02.wav", Some(Target::Flac))
            .unwrap_err()
            .contains("floating-point PCM")
    );
    assert_eq!(
        staged_output_path(&member, "image.iso.files/02.wav", Some(Target::Wav)).unwrap(),
        PathBuf::from("image.iso.files/02.wav")
    );
}

#[test]
fn serial_export_paths_follow_codec_rules_aliases_and_portable_name_limits() {
    assert_eq!(
        with_extension("Artist/Album/01.flac", "mp3"),
        "Artist/Album/01.mp3"
    );
    let mut catalog = catalog_of(&[("/music/01.flac", "Example")], &["/music"]);
    let file = &mut catalog.files[0];
    file.properties.lossless = true;
    file.properties.codec = "flac".into();
    file.properties.container = "flac".into();
    assert_eq!(
        staged_output_path(file, "Artist/01.flac", Some(transcode::Target::Mp3)).unwrap(),
        PathBuf::from("Artist/01.mp3")
    );
    assert_eq!(
        staged_output_path(file, "Artist/01.flac", Some(transcode::Target::Aac)).unwrap(),
        PathBuf::from("Artist/01.m4a")
    );
    assert_eq!(
        staged_output_path(file, "Artist/01.flac", None).unwrap(),
        PathBuf::from("Artist/01.flac")
    );
    file.properties.lossless = false;
    file.properties.codec = "aac".into();
    file.properties.container = "mp4".into();
    assert_eq!(
        staged_output_path(file, "Artist/01.m4a", Some(transcode::Target::Mp3)).unwrap(),
        PathBuf::from("Artist/01.m4a")
    );
    file.properties.lossless = true;
    file.properties.codec = "alac".into();
    assert_eq!(
        staged_output_path(file, "Artist/01.m4a", Some(transcode::Target::Aac)).unwrap(),
        PathBuf::from("Artist/01.m4a")
    );
    let long = format!("{}.ape", "a".repeat(251));
    let projected = staged_output_path(file, &long, Some(transcode::Target::Flac)).unwrap();
    assert!(projected.to_str().unwrap().len() <= 255);
    assert_eq!(projected.extension().unwrap(), "flac");
    // Compare with the engine's ordinary one-file scan/copy placement, including long suffix changes.
    file.path = format!("/music/{long}");
    let recipe = Recipe {
        dsd_pcm_rate: Default::default(),
        extras: Extras::None,
        restrict_names: true,
        convert: Some(transcode::Target::Flac),
        quality: None,
    };
    assert_eq!(
        plan(&catalog, &all_tracks(&catalog), &recipe).items[0].relative,
        projected
    );
}
