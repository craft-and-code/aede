use super::*;
use crate::model::{self, ScannedFile};
use crate::tags::RawTags;

// A verbose test constructor reads better than a dedicated struct for six
// fields.
#[allow(clippy::too_many_arguments)]
fn track(
    path: &str,
    artist: &str,
    album: &str,
    year: &str,
    codec: &str,
    lossless: bool,
    bits: u16,
    rate: u32,
) -> ScannedFile {
    let mut tags = RawTags::default();
    tags.insert("title", path.rsplit('/').next().unwrap_or("x"));
    tags.insert("artist", artist);
    tags.insert("album", album);
    tags.insert("albumartist", artist);
    tags.insert("date", year);
    tags.insert("genre", "Jazz");
    tags.properties.codec = codec.into();
    tags.properties.lossless = lossless;
    tags.properties.bit_depth = Some(bits);
    tags.properties.sample_rate = Some(rate);
    tags.properties.duration_ms = Some(300_000);
    if !lossless {
        tags.properties.bitrate_kbps = Some(320);
    }
    ScannedFile {
        path: path.into(),
        size: 10_000_000,
        mtime: 0,
        tags,
        folder_cover: None,
        sidecar: None,
        integrity: None,
        fingerprint: None,
    }
}

fn catalog() -> Catalog {
    model::build(
        vec![
            track(
                "/m/a/Blue/01.flac",
                "Alpha",
                "Blue",
                "1975",
                "flac",
                true,
                16,
                44_100,
            ),
            track(
                "/m/a/Blue/02.flac",
                "Alpha",
                "Blue",
                "1975",
                "flac",
                true,
                16,
                44_100,
            ),
            track(
                "/m/b/Red/01.flac",
                "Beta",
                "Red",
                "1988",
                "flac",
                true,
                24,
                96_000,
            ),
            track(
                "/m/c/Green/01.mp3",
                "Gamma",
                "Green",
                "2003",
                "mp3",
                false,
                0,
                44_100,
            ),
        ],
        vec!["/m".into()],
        0,
        &[],
    )
}

#[test]
fn label_ranking_counts_each_edition_once_even_with_repeated_catalogue_links() {
    let mut catalog = catalog();
    catalog.labels = ["First", "Second", "Unlinked"]
        .into_iter()
        .enumerate()
        .map(|(id, name)| model::Label {
            id: id as Id,
            name: name.to_owned(),
            key: crate::text::normalize(name),
            ..Default::default()
        })
        .collect();
    catalog.releases[0].label_ids = vec![0, 1, 0, 0];
    catalog.releases[1].label_ids = vec![1];
    let catalog = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
    assert_eq!(catalog.releases[0].label_ids, [0, 1, 0, 0]);
    assert_eq!(top_labels(&catalog, 10), [(1, 2), (0, 1), (2, 0)]);
}

#[test]
fn m2_storage_bytes_audit_decade_totals_count_shared_physical_sources_once() {
    let entries = [
        ("Album A/01.flac", "Album A", "1991", 1000, 111),
        ("Album A/02.flac", "Album A", "1991", 2000, 222),
        ("Album B/01.flac", "Album B", "1992", 3000, 333),
    ]
    .into_iter()
    .map(|(path, album, year, duration, size)| {
        let mut member = track(path, "Ensemble", album, year, "flac", true, 16, 44_100);
        member.tags.properties.duration_ms = Some(duration);
        crate::data_image::Entry {
            path: path.into(),
            size,
            tags: member.tags,
            cue: None,
            chapter: None,
        }
    })
    .collect();
    let mut image = track("/music/shared.iso", "Ensemble", "", "", "", false, 0, 0);
    image.size = 2000;
    image.tags = RawTags {
        data_image: Some(crate::data_image::Metadata {
            filesystem: "iso9660".into(),
            entries,
        }),
        ..Default::default()
    };
    image.tags.insert("artist", "Ensemble");
    image.tags.properties.container = "iso".into();
    let mut ordinary = track(
        "/music/standalone.flac",
        "Ensemble",
        "",
        "",
        "flac",
        true,
        16,
        44_100,
    );
    ordinary.size = 1000;
    ordinary.tags.fields.remove("album");
    ordinary.tags.fields.remove("date");
    ordinary.tags.properties.duration_ms = Some(4000);
    let mut catalog = model::build(vec![image, ordinary], vec!["/music".into()], 7, &[]);
    // These are normalized catalogue facts; member-date derivation has its own regression.
    for release in &mut catalog.releases {
        let year = match release.title.as_str() {
            "Album A" => 1991,
            "Album B" => 1992,
            other => panic!("unexpected fixture album: {other}"),
        };
        release.year = Some(year);
        release.date = Some(year.to_string());
    }
    // Use the ordinary persistence boundary: shared member selections and
    // their inverse recording/release links must survive a valid round trip.
    let catalog = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
    let stats = compute(&catalog);
    assert_eq!(
        (
            stats.files,
            stats.tracks,
            stats.releases,
            stats.total_duration_ms,
            stats.total_bytes
        ),
        (2, 4, 2, 10_000, 3000)
    );
    // The image spans two albums in the same decade: deduplicating only
    // inside each album would still count its physical bytes twice here.
    assert_eq!(
        stats.by_decade,
        vec![Bucket {
            label: "1990".into(),
            count: 2,
            bytes: 2000
        }]
    );
}

#[test]
fn year_coverage_counts_tracks_with_a_usable_date_of_their_own() {
    let make = |path, album, date| track(path, "Artist", album, date, "flac", true, 16, 44_100);
    let mut dated_album_track = make("/m/Album/01.flac", "Album", "1991");
    dated_album_track.tags.insert("originaldate", "unknown");
    let files = vec![
        dated_album_track,
        make("/m/Album/02.flac", "Album", ""),
        make("/m/Album/03.flac", "Album", "unknown"),
        make("/m/single.flac", "", "2000"),
    ];
    let catalog = model::build(files, vec!["/m".into()], 0, &[]);
    assert_eq!(catalog.releases.len(), 1);
    assert_eq!(catalog.releases[0].year, Some(1991));
    let stats = compute(&catalog);
    assert_eq!(stats.orphan_tracks, 1);
    assert_eq!(stats.year_ratio, 0.5);
}

#[test]
fn basic_counts() {
    let s = compute(&catalog());
    assert_eq!(s.files, 4);
    assert_eq!(s.tracks, 4);
    assert_eq!(s.releases, 3);
    assert_eq!(s.artists, 3);
    assert_eq!(s.album_artists, 3);
    assert_eq!(s.genres, 1);
    assert_eq!(s.total_duration_ms, 1_200_000);
    assert_eq!(s.total_bytes, 40_000_000);
    assert_eq!(s.orphan_tracks, 0);
}

#[test]
fn root_totals_include_catalogued_files_without_track_placements() {
    let root = "/library/Music";
    let mut placed = track(
        "/library/Music/album/01.flac",
        "Ensemble",
        "Album",
        "2000",
        "flac",
        true,
        16,
        44_100,
    );
    placed.size = 50;
    placed.tags.properties.duration_ms = Some(1000);
    let mut catalog = model::build(vec![placed], vec![root.into()], 0, &[]);
    for (id, path, size) in [
        (1, "/library/Music/retained.iso", 100),
        (2, "/library/Music-Old/unwatched.iso", 200),
    ] {
        catalog.files.push(model::AudioFile {
            id,
            path: path.into(),
            size,
            ..Default::default()
        });
    }
    let catalog = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
    assert_eq!(catalog.total_size(), 350);
    assert_eq!(
        root_totals(&catalog, Some(root)),
        SourceTotals {
            files: 2,
            tracks: 1,
            duration_ms: 1000,
            bytes: 150
        }
    );
    assert_eq!(
        root_totals(&catalog, None),
        SourceTotals {
            files: 1,
            tracks: 0,
            duration_ms: 0,
            bytes: 200
        }
    );
}

#[test]
fn album_artist_count_includes_co_credits_and_catalogue_fallbacks() {
    let mut shared = track(
        "/m/shared/01.flac",
        "Primary",
        "Shared",
        "2000",
        "flac",
        true,
        16,
        44_100,
    );
    shared.tags.insert("albumartists", "Primary");
    shared.tags.insert("albumartists", "Co-artist");
    let mut fallback = track(
        "/m/solo/01.flac",
        "Fallback",
        "Solo",
        "2001",
        "flac",
        true,
        16,
        44_100,
    );
    fallback.tags.fields.remove("albumartist");
    let catalogue = model::build(vec![shared, fallback], vec!["/m".into()], 0, &[]);
    let catalogue = crate::store::from_json(&crate::store::to_json(&catalogue)).unwrap();
    assert_eq!(catalogue.releases.len(), 2);
    assert_eq!(catalogue.artists_in_role("album").len(), 2);
    assert_eq!(compute(&catalogue).album_artists, 3);
}

#[test]
fn writers_ranking_counts_writing_and_production_roles_once_per_track() {
    let make = |path, album| track(path, "Performer", album, "2000", "flac", true, 16, 44_100);
    let mut recorded = make("/m/album/01.flac", "Album");
    for (role, artist) in [
        ("composer", "Writer"),
        ("lyricist", "Writer"),
        ("arranger", "Arranger"),
        ("producer", "Producer"),
        ("executive_producer", "Producer"),
        ("co_producer", "Co-producer"),
        ("albumproducer", "Producer"),
        ("albumproducer", "Edition producer"),
        ("albumarranger", "Arranger"),
        ("engineer", "Engineer"),
        ("albumengineer", "Edition engineer"),
        ("mixer", "Mixer"),
    ] {
        recorded.tags.insert(role, artist);
    }
    let catalogue = model::build(
        vec![
            recorded,
            make("/m/album/02.flac", "Album"),
            make("/m/other/01.flac", "Other Album"),
        ],
        vec!["/m".into()],
        0,
        &[],
    );
    let credits: BTreeMap<_, _> = top_writers(&catalogue, usize::MAX)
        .into_iter()
        .map(|(id, count)| (catalogue.artist(id).unwrap().name.as_str(), count))
        .collect();
    assert_eq!(
        credits,
        BTreeMap::from([
            ("Arranger", 2),
            ("Co-producer", 1),
            ("Edition producer", 2),
            ("Producer", 2),
            ("Writer", 1)
        ])
    );
    assert_eq!(catalogue.artists_in_role("engineer").len(), 2);
}

#[test]
fn rankings_and_role_navigation_include_local_recording_and_work_credits() {
    let recording = "11111111-1111-4111-8111-111111111111";
    let files = ["Original", "Reissue", "Other"]
        .into_iter()
        .enumerate()
        .map(|(index, album)| {
            let mut item = track(
                &format!("/m/{album}/01.flac"),
                "Ensemble",
                album,
                "2000",
                "flac",
                true,
                16,
                44_100,
            );
            if index < 2 {
                item.tags.insert("musicbrainz_recordingid", recording);
            }
            item
        })
        .collect();
    let mut catalog = model::build(files, vec!["/m".into()], 0, &[]);
    let shared = catalog.find_recordings(recording)[0].id;
    let shared_tracks = catalog.tracks_of_recording(shared);
    assert_eq!(shared_tracks.len(), 2);
    let recordings = catalog
        .recordings
        .iter_mut()
        .map(|row| {
            row.work_ids.push(0);
            row.id
        })
        .collect();
    catalog.works.push(model::Work {
        mbid: "work-reference".into(),
        recording_ids: recordings,
        ..Default::default()
    });
    let guest = catalog.artists.len() as Id;
    catalog.artists.push(model::Artist {
        id: guest,
        name: "Guest".into(),
        key: "guest".into(),
        ..Default::default()
    });
    for (kind, id, role) in [
        (EntityKind::Recording, shared, "performer"),
        (EntityKind::Recording, shared, "co_producer"),
        (EntityKind::Work, 0, "composer"),
        (EntityKind::Track, shared_tracks[0], "composer"),
    ] {
        catalog.credits.push(model::Credit {
            artist_id: guest,
            entity_kind: kind,
            entity_id: id,
            role: role.into(),
            credited_as: None,
            attributes: vec![],
            began: None,
            ended: None,
            order: None,
            source: "tags".into(),
            source_id: None,
        });
    }
    let catalog = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
    assert!(top_artists(&catalog, 10).contains(&(guest, 2)));
    assert_eq!(top_writers(&catalog, 10), [(guest, 3)]);
    assert_eq!(
        catalog.tracks_of_artist_in_role(guest, "performer"),
        shared_tracks
    );
    assert_eq!(
        catalog.tracks_of_artist_in_role(guest, "composer"),
        [0, 1, 2]
    );
}

#[test]
fn breakdown_by_codec() {
    let s = compute(&catalog());
    assert_eq!(s.by_codec[0].label, "FLAC");
    assert_eq!(s.by_codec[0].count, 3);
    assert_eq!(s.by_codec[1].label, "MP3");
    assert_eq!(s.by_codec[1].count, 1);
}

#[test]
fn quality_classes() {
    let s = compute(&catalog());
    let hires = s
        .by_quality
        .iter()
        .find(|b| b.label.contains("Hi-res"))
        .unwrap();
    assert_eq!(hires.count, 1);
    let lossless = s
        .by_quality
        .iter()
        .find(|b| b.label.contains("CD"))
        .unwrap();
    assert_eq!(lossless.count, 2);
}

#[test]
fn cd_quality_requires_both_a_known_rate_and_a_known_bit_depth() {
    use crate::tags::AudioProperties;

    for (sample_rate, bit_depth, expected) in [
        (Some(44_100), None, QualityTier::Unknown),
        (Some(44_100), Some(0), QualityTier::Unknown),
        (None, Some(16), QualityTier::Unknown),
        (Some(0), Some(16), QualityTier::Unknown),
        (Some(44_100), Some(16), QualityTier::Lossless),
        (Some(96_000), None, QualityTier::HiRes),
        (None, Some(24), QualityTier::HiRes),
    ] {
        let properties = AudioProperties {
            codec: "flac".into(),
            lossless: true,
            sample_rate,
            bit_depth,
            ..Default::default()
        };
        assert_eq!(quality_tier(&properties), expected, "{properties:?}");
        assert_eq!(properties.known_losslessness(), Some(true));
    }
}

#[test]
fn sample_rate_labels_distinguish_every_stored_hertz() {
    let mut catalog = catalog();
    for (file, rate) in catalog
        .files
        .iter_mut()
        .zip([22_050, 22_049, 44_100, 48_000])
    {
        file.properties.sample_rate = Some(rate);
    }
    let stats = compute(&catalog);
    let labels: Vec<_> = stats
        .by_sample_rate
        .iter()
        .map(|bucket| (bucket.label.as_str(), bucket.count))
        .collect();
    assert_eq!(
        labels,
        [
            ("22.049 kHz", 1),
            ("22.05 kHz", 1),
            ("44.1 kHz", 1),
            ("48 kHz", 1)
        ]
    );
}

#[test]
fn breakdown_by_decade() {
    let s = compute(&catalog());
    let labels: Vec<&str> = s.by_decade.iter().map(|b| b.label.as_str()).collect();
    assert_eq!(labels, ["1970", "1980", "2000"]);
}

#[test]
fn retained_decades_sort_by_year_before_undated_editions() {
    let files = ["Early", "Current", "Future", "Undated"]
        .into_iter()
        .map(|album| {
            track(
                &format!("/m/{album}/01.flac"),
                "Artist",
                album,
                "",
                "flac",
                true,
                16,
                44_100,
            )
        })
        .collect();
    let mut catalog = model::build(files, vec!["/m".into()], 0, &[]);
    for release in &mut catalog.releases {
        release.year = match release.title.as_str() {
            "Early" => Some(999),
            "Current" => Some(2001),
            "Future" => Some(10_001),
            "Undated" => None,
            title => panic!("unexpected album: {title}"),
        };
    }
    let catalog = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
    let stats = compute(&catalog);
    let decades: Vec<_> = stats
        .by_decade
        .iter()
        .map(|b| (b.label.as_str(), b.count))
        .collect();
    assert_eq!(
        decades,
        [("990", 1), ("2000", 1), ("10000", 1), ("No year", 1)]
    );
}

#[test]
fn retained_blank_codecs_and_zero_rates_do_not_describe_audio_quality() {
    let mut catalog = catalog();
    let blank = &mut catalog.files[0].properties;
    blank.codec = "  ".into();
    blank.lossless = false;
    blank.bitrate_kbps = Some(320);
    blank.sample_rate = Some(0);
    catalog.files[3].properties.bitrate_kbps = Some(0);

    let catalog = crate::store::from_json(&crate::store::to_json(&catalog)).unwrap();
    let stats = compute(&catalog);
    assert_eq!(
        stats
            .by_codec
            .iter()
            .find(|bucket| bucket.label == "unknown")
            .map(|bucket| bucket.count),
        Some(1),
    );
    assert_eq!(
        stats
            .by_quality
            .iter()
            .find(|bucket| bucket.label == "Unknown")
            .map(|bucket| bucket.count),
        Some(2),
    );
    assert_eq!(
        stats
            .by_sample_rate
            .iter()
            .map(|bucket| bucket.count)
            .sum::<usize>(),
        3
    );
    assert_eq!(stats.files, 4);
}

#[test]
fn completeness_rates() {
    let s = compute(&catalog());
    assert_eq!(s.year_ratio, 1.0);
    assert_eq!(s.genre_ratio, 1.0);
    assert_eq!(s.mbid_ratio, 0.0);
    assert_eq!(s.cover_ratio, 0.0);
}

#[test]
fn recording_id_completeness_counts_only_valid_musicbrainz_uuids() {
    let mut catalog = catalog();
    catalog.tracks[0].mbid = Some("not-a-musicbrainz-id".into());
    catalog.tracks[1].mbid = Some("  ABCDEFAB-1234-5678-9876-123456789ABC  ".into());
    catalog.tracks[2].mbid = Some(String::new());

    assert_eq!(compute(&catalog).mbid_ratio, 0.25);
}

#[test]
fn rankings() {
    let c = catalog();
    let top = top_artists(&c, 10);
    assert_eq!(top[0].1, 2, "Alpha has two tracks");
    assert_eq!(c.artist(top[0].0).unwrap().name, "Alpha");
    assert_eq!(top_genres(&c, 10)[0].1, 4);
}

#[test]
fn empty_catalog_does_not_divide_by_zero() {
    let s = compute(&Catalog::default());
    assert_eq!(s.files, 0);
    assert_eq!(s.cover_ratio, 0.0);
    assert!(s.by_codec.is_empty());
}

#[test]
fn extreme_imported_measures_saturate_without_panicking_or_wrapping() {
    let mut c = catalog();
    for file in &mut c.files {
        file.size = u64::MAX;
        file.properties.codec = "flac".into();
        file.properties.lossless = true;
        file.properties.bit_depth = Some(16);
        file.properties.sample_rate = Some(44_100);
    }
    for track in &mut c.tracks {
        track.duration_ms = Some(u64::MAX);
    }
    let s = compute(&c);
    assert_eq!(s.total_bytes, u64::MAX);
    assert_eq!(s.total_duration_ms, u64::MAX);
    assert_eq!(s.by_codec[0].bytes, u64::MAX);
    assert_eq!(s.by_quality[0].bytes, u64::MAX);
    assert_eq!(s.by_sample_rate[0].bytes, u64::MAX);
    assert_eq!(s.by_decade[0].bytes, u64::MAX);
}

#[test]
fn m0_audit_genre_rankings_and_completeness_include_edition_membership_once() {
    use crate::{data_image, query, user};
    let mut original = catalog();
    let mut image = original.files[0].clone();
    image.path = "/m/a/Blue/disc.iso".into();
    image.size = 20_000_000;
    image.properties = crate::tags::AudioProperties {
        codec: "data-image".into(),
        container: "iso".into(),
        ..Default::default()
    };
    image.data_image = Some(data_image::Metadata {
        filesystem: "iso9660".into(),
        entries: original.files[..2]
            .iter()
            .enumerate()
            .map(|(index, file)| data_image::Entry {
                path: format!("Album/0{}.flac", index + 1),
                size: file.size,
                tags: RawTags {
                    fields: file.tags.clone(),
                    properties: file.properties.clone(),
                    ..Default::default()
                },
                cue: None,
                chapter: None,
            })
            .collect(),
    });
    let mut cue = original.files[2].clone();
    cue.id = 1;
    cue.path = "/m/b/Red/programme.ape".into();
    cue.properties = crate::tags::AudioProperties {
        codec: "ape".into(),
        container: "ape".into(),
        sample_rate: Some(44_100),
        bit_depth: Some(16),
        channels: Some(2),
        duration_ms: Some(300_000),
        lossless: true,
        ..Default::default()
    };
    cue.data_image = Some(data_image::Metadata {
        filesystem: crate::cue::FORMAT.into(),
        entries: vec![data_image::Entry {
            chapter: None,
            path: "cue-track-01".into(),
            size: cue.size,
            tags: RawTags {
                fields: cue.tags.clone(),
                properties: cue.properties.clone(),
                ..Default::default()
            },
            cue: Some(crate::cue::Range {
                sheet: "disc.cue".into(),
                number: 1,
                start: 0,
                end: 13_230_000,
            }),
        }],
    });
    let mut ordinary = original.files[3].clone();
    ordinary.id = 2;
    original.files = vec![image, cue, ordinary];
    for (index, track) in original.tracks.iter_mut().enumerate() {
        track.file_id = if index < 2 { 0 } else { (index - 1) as Id };
        track.image_member = match index {
            0 | 1 => Some(format!("Album/0{}.flac", index + 1)),
            2 => Some("cue-track-01".into()),
            _ => None,
        };
        if index == 2 {
            track.track_no = Some(1);
        }
    }
    // These are retained graph links; raw file tags are not a second source of membership.
    for file in &mut original.files {
        file.tags.remove("genre");
        if let Some(image) = &mut file.data_image {
            for entry in &mut image.entries {
                entry.tags.fields.remove("genre");
            }
        }
    }
    for (id, name) in [(1, "Rock"), (2, "Other"), (3, "Empty")] {
        original.genres.push(model::Genre {
            id,
            name: name.into(),
            key: name.to_lowercase(),
        });
    }
    original.releases.push(model::Release {
        id: 3,
        title: "Empty edition".into(),
        key: "empty edition|0|/m/empty".into(),
        folder: "/m/empty".into(),
        album_artist_id: Some(0),
        ..Default::default()
    });
    original.works.push(model::Work {
        id: 0,
        title: "Work".into(),
        key: "work".into(),
        mbid: "retained-work".into(),
        recording_ids: vec![0],
    });
    original.recordings[0].work_ids.push(0);
    original.genre_links = vec![
        model::GenreLink {
            genre_id: 0,
            entity_kind: EntityKind::Release,
            entity_id: 0,
        },
        model::GenreLink {
            genre_id: 1,
            entity_kind: EntityKind::Track,
            entity_id: 2,
        },
        model::GenreLink {
            genre_id: 2,
            entity_kind: EntityKind::Artist,
            entity_id: 0,
        },
        model::GenreLink {
            genre_id: 2,
            entity_kind: EntityKind::Recording,
            entity_id: 0,
        },
        model::GenreLink {
            genre_id: 2,
            entity_kind: EntityKind::Work,
            entity_id: 0,
        },
        model::GenreLink {
            genre_id: 3,
            entity_kind: EntityKind::Release,
            entity_id: 3,
        },
    ];
    model::rebuild_relations(&mut original);
    let directory = crate::store_lock::test_support::Directory::new("edition_genre_statistics");
    let mut failures = Vec::new();
    for redundant_track_link in [false, true] {
        let mut current = original.clone();
        if redundant_track_link {
            current.genre_links.push(model::GenreLink {
                genre_id: 0,
                entity_kind: EntityKind::Track,
                entity_id: 0,
            });
        }
        let json = crate::store::from_json(&crate::store::to_json(&current))
            .expect("the retained edition and programme links form a valid graph");
        let folder = directory.path().join(if redundant_track_link {
            "redundant"
        } else {
            "edition_only"
        });
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join(crate::store::sqlite::FILE);
        crate::store::save_catalog_only(&current, &path).unwrap();
        let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
        for (phase, catalog) in [("built", &current), ("JSON", &json), ("SQLite", &sqlite)] {
            let data = user::UserData::default();
            let context = query::Context::new(catalog, &data, user::LOCAL_USER);
            for (genre, expected) in [
                ("Jazz", vec![0, 1]),
                ("Rock", vec![2]),
                ("Other", vec![]),
                ("Empty", vec![]),
            ] {
                assert_eq!(
                    catalog.tracks_of_genre(
                        catalog
                            .genres
                            .iter()
                            .find(|row| row.name == genre)
                            .unwrap()
                            .id
                    ),
                    expected
                );
                assert_eq!(
                    query::run(&query::parse(&format!("genre:={genre}")).unwrap(), &context),
                    expected
                );
            }
            let ranked = top_genres(catalog, usize::MAX);
            let ratio = compute(catalog).genre_ratio;
            if ranked != [(0, 2), (1, 1)] || ratio != 0.75 {
                failures.push(format!("{phase}, redundant={redundant_track_link}: ranks={ranked:?}, ratio={ratio}; expected two Jazz programmes and one Rock programme out of four"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_cover_completeness_and_diagnosis_use_each_members_artwork_presence() {
    fn source(path: &str, album: &str, embedded: bool) -> model::ScannedFile {
        let mut tags = RawTags {
            has_embedded_art: embedded,
            properties: crate::tags::AudioProperties {
                codec: "flac".into(),
                container: "flac".into(),
                sample_rate: Some(44_100),
                bit_depth: Some(16),
                channels: Some(2),
                duration_ms: Some(1000),
                lossless: true,
                ..Default::default()
            },
            ..Default::default()
        };
        for (key, value) in [
            ("title", path),
            ("artist", "Ensemble"),
            ("album", album),
            ("tracknumber", "1"),
        ] {
            tags.insert(key, value);
        }
        model::ScannedFile {
            path: path.into(),
            size: 3000,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }
    }
    let directory = crate::store_lock::test_support::Directory::new("member_cover_presence");
    let mut failures = Vec::new();
    for member_art in [false, true] {
        for container_art in [false, true] {
            let mut image = source("/music/disc.iso", "", container_art);
            image.size = 50_000;
            image.tags.properties = crate::tags::AudioProperties {
                codec: "data-image".into(),
                container: "iso".into(),
                ..Default::default()
            };
            image.tags.data_image = Some(crate::data_image::Metadata {
                filesystem: "iso9660".into(),
                entries: vec![
                    crate::data_image::Entry {
                        path: "A/01.flac".into(),
                        size: 3000,
                        tags: source("A", "Image album A", member_art).tags,
                        cue: None,
                        chapter: None,
                    },
                    crate::data_image::Entry {
                        path: "B/01.flac".into(),
                        size: 3000,
                        tags: source("B", "Image album B", false).tags,
                        cue: None,
                        chapter: None,
                    },
                ],
            });
            let mut cue = source("/music/programme.ape", "", true);
            cue.tags.properties.codec = "ape".into();
            cue.tags.properties.container = "ape".into();
            // Native CUE admission retains the physical APE picture flag in its member tags.
            let mut cue_tags = cue.tags.clone();
            cue_tags
                .fields
                .insert("album".into(), vec!["CUE album".into()]);
            cue.tags.data_image = Some(crate::data_image::Metadata {
                filesystem: crate::cue::FORMAT.into(),
                entries: vec![crate::data_image::Entry {
                    chapter: None,
                    path: "cue-track-01".into(),
                    size: cue.size,
                    tags: cue_tags,
                    cue: Some(crate::cue::Range {
                        sheet: "disc.cue".into(),
                        number: 1,
                        start: 0,
                        end: 44_100,
                    }),
                }],
            });
            let ordinary = source("/music/ordinary-art/01.flac", "Ordinary art", true);
            let mut sidecar = source("/music/folder-art/01.flac", "Folder art", false);
            sidecar.folder_cover = Some("/music/folder-art/cover.jpg".into());
            let built = model::build(
                vec![image, cue, ordinary, sidecar],
                vec!["/music".into()],
                100,
                &[],
            );
            let json = crate::store::from_json(&crate::store::to_json(&built))
                .expect("the independent member and physical artwork facts are valid");
            let folder = directory
                .path()
                .join(format!("member-{member_art}-container-{container_art}"));
            std::fs::create_dir(&folder).unwrap();
            let path = folder.join(crate::store::sqlite::FILE);
            crate::store::save_catalog_only(&built, &path).unwrap();
            let before = std::fs::read(&path).unwrap();
            let sqlite = crate::store::load_catalog_only(&path).unwrap().unwrap();
            for (phase, catalog) in [("built", &built), ("JSON", &json), ("SQLite", &sqlite)] {
                assert_eq!(
                    (
                        catalog.files.len(),
                        catalog.tracks.len(),
                        catalog.releases.len()
                    ),
                    (4, 5, 5)
                );
                let a = catalog
                    .releases
                    .iter()
                    .find(|row| row.title == "Image album A")
                    .unwrap();
                let b = catalog
                    .releases
                    .iter()
                    .find(|row| row.title == "Image album B")
                    .unwrap();
                let a_track = catalog.track(a.track_ids[0]).unwrap();
                assert_eq!(
                    catalog.file(a_track.file_id).unwrap().has_embedded_art,
                    container_art
                );
                assert_eq!(
                    catalog.file_of_track(a_track).unwrap().has_embedded_art,
                    member_art,
                    "the same selected metadata is already exposed by track detail"
                );
                let cue_track = catalog
                    .tracks
                    .iter()
                    .find(|track| {
                        catalog
                            .image_entry(track)
                            .is_some_and(crate::data_image::Entry::is_cue)
                    })
                    .unwrap();
                assert!(catalog.file(cue_track.file_id).unwrap().has_embedded_art);
                assert!(catalog.file_of_track(cue_track).unwrap().has_embedded_art);
                let expected_ratio = (3 + usize::from(member_art)) as f64 / 5.0;
                let ratio = compute(catalog).cover_ratio;
                let mut missing: Vec<_> =
                    crate::doctor::diagnose(catalog, &crate::sources::Sources::default())
                        .into_iter()
                        .filter(|issue| issue.kind == crate::doctor::IssueKind::MissingCover)
                        .flat_map(|issue| issue.files)
                        .collect();
                missing.sort();
                let mut expected = vec![b.folder.clone()];
                if !member_art {
                    expected.push(a.folder.clone());
                }
                expected.sort();
                if ratio != expected_ratio || missing != expected {
                    failures.push(format!("{phase}, member={member_art}, container={container_art}: ratio={ratio}, missing={missing:?}; expected ratio={expected_ratio}, missing={expected:?}"));
                }
            }
            assert_eq!(std::fs::read(path).unwrap(), before);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
