//! Tests for [`super`], split out of `mod.rs`.
//!
//! Declared there with `#[path]`, so this is still that module's own
//! child and still reaches its private items through `use super::*`.
//! Only the length of a file changed.

use super::*;
use crate::model::{self, ScannedFile};
use crate::tags::RawTags;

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
        staged_output_path(file, "Artist/01.flac", Some(transcode::Target::Mp3)),
        PathBuf::from("Artist/01.mp3")
    );
    assert_eq!(
        staged_output_path(file, "Artist/01.flac", Some(transcode::Target::Aac)),
        PathBuf::from("Artist/01.m4a")
    );
    assert_eq!(
        staged_output_path(file, "Artist/01.flac", None),
        PathBuf::from("Artist/01.flac")
    );
    file.properties.lossless = false;
    file.properties.codec = "aac".into();
    file.properties.container = "mp4".into();
    assert_eq!(
        staged_output_path(file, "Artist/01.m4a", Some(transcode::Target::Mp3)),
        PathBuf::from("Artist/01.m4a")
    );
    file.properties.lossless = true;
    file.properties.codec = "alac".into();
    assert_eq!(
        staged_output_path(file, "Artist/01.m4a", Some(transcode::Target::Aac)),
        PathBuf::from("Artist/01.m4a")
    );
    let long = format!("{}.ape", "a".repeat(251));
    let projected = staged_output_path(file, &long, Some(transcode::Target::Flac));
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
