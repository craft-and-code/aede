//! Statistics page their subsidiary lists and include every persistent store.

use aede_core::model::{self, ScannedFile};
use aede_core::{conclusions, json, store, tags, text};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct Library(PathBuf);

impl Library {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "aede-stats-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let files = ["Alpha", "Beta", "Gamma"]
            .into_iter()
            .enumerate()
            .map(|(i, artist)| {
                let mut tags = tags::RawTags::default();
                tags.insert("artist", artist);
                tags.insert("albumartist", artist);
                tags.insert("album", artist);
                tags.insert("title", artist);
                tags.insert("producer", artist);
                tags.insert("genre", ["Ambient", "Jazz", "Rock"][i]);
                if i == 0 {
                    tags.insert("composer", artist);
                }
                tags.properties.codec = ["flac", "mp3", "wav"][i].into();
                ScannedFile {
                    path: format!("/music/{artist}/track.flac"),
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
        let catalog = model::build(files, vec!["/music".into()], 1, &[]);
        store::save(&catalog, &store::catalog_path(&dir)).unwrap();
        Self(dir)
    }

    fn run(&self, extra: &[&str]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_aede"))
            .arg("stats")
            .arg("--data")
            .arg(&self.0)
            .args(extra)
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", output);
        String::from_utf8(output.stdout).unwrap()
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn pagination_applies_to_human_and_json_lists_without_changing_totals() {
    let library = Library::new();
    let out = library.run(&["--limit=1", "--offset=1", "--json"]);
    let report = json::parse(&out).unwrap();
    assert_eq!(report.get("tracks").and_then(|v| v.as_u64()), Some(3));
    let artists = report
        .get("top")
        .unwrap()
        .get("artists")
        .unwrap()
        .as_arr()
        .unwrap();
    assert_eq!(artists.len(), 1);
    assert_eq!(
        artists[0].get("name").and_then(|v| v.as_str()),
        Some("Beta")
    );
    for (key, name) in [("writers", "Beta"), ("genres", "Jazz")] {
        let rows = report
            .get("top")
            .unwrap()
            .get(key)
            .unwrap()
            .as_arr()
            .unwrap();
        assert_eq!(rows.len(), 1, "{key}: {out}");
        assert_eq!(rows[0].field_str("name").as_deref(), Some(name));
        assert_eq!(rows[0].field_u64("tracks"), Some(1));
    }
    let formats = report.get("by_codec").unwrap().as_arr().unwrap();
    assert_eq!(formats.len(), 1);
    assert_eq!(
        formats[0].get("label").and_then(|v| v.as_str()),
        Some("MP3")
    );
    let roles = report.get("roles").unwrap().as_arr().unwrap();
    assert_eq!(roles.len(), 1);
    assert_eq!(
        roles[0].get("role").and_then(|v| v.as_str()),
        Some("composer")
    );

    let human = library.run(&["--limit=1", "--offset=1"]);
    let ranking = human.split("Most present performers").nth(1).unwrap();
    assert!(ranking.contains("Beta"), "{human}");
    assert!(
        !ranking.contains("Alpha") && !ranking.contains("Gamma"),
        "{human}"
    );

    let all = json::parse(&library.run(&["--all", "--json"])).unwrap();
    assert_eq!(
        all.get("top")
            .unwrap()
            .get("artists")
            .unwrap()
            .as_arr()
            .unwrap()
            .len(),
        3
    );
    let beyond = json::parse(&library.run(&["--offset=100", "--json"])).unwrap();
    for key in ["artists", "writers", "genres"] {
        let rows = beyond
            .get("top")
            .unwrap()
            .get(key)
            .unwrap()
            .as_arr()
            .unwrap();
        assert!(rows.is_empty(), "{key}: {rows:?}");
    }
}

#[test]
fn json_statistics_preserve_exact_bytes_and_duration() {
    let library = Library::new();
    let mut catalog = store::load(&store::catalog_path(&library.0))
        .unwrap()
        .unwrap();

    for backend in [store::CATALOG_FILE, store::sqlite::FILE] {
        let path = library.0.join(backend);
        for (measures, total) in [([(1 << 53), 1, 0], (1 << 53) + 1), ([3 << 61; 3], u64::MAX)] {
            for (file, measure) in catalog.files.iter_mut().zip(measures) {
                file.size = measure;
                file.properties.codec = "flac".into();
                file.properties.sample_rate = Some(44_100);
            }
            for (track, measure) in catalog.tracks.iter_mut().zip(measures) {
                track.duration_ms = Some(measure);
            }
            store::save_catalog_only(&catalog, &path).unwrap();
            assert_eq!(store::catalog_path(&library.0), path);
            let output = library.run(&["--json", "--all"]);
            // Parse the integer literals directly so an f64-based reader cannot mask lost precision.
            let numbers = |field: &str| {
                let key = format!("\"{field}\": ");
                output
                    .lines()
                    .filter_map(|line| line.trim().strip_prefix(&key))
                    .map(|literal| {
                        literal
                            .trim_end_matches(',')
                            .parse::<u64>()
                            .unwrap_or_else(|_| {
                                panic!("invalid unsigned {field} in the report: {literal}")
                            })
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(numbers("duration_ms"), [total], "{backend}");
            assert_eq!(numbers("bytes"), [total; 5], "{backend}: {output}");
        }
    }
}

#[test]
fn data_weight_includes_the_conclusions_store() {
    let library = Library::new();
    let mut saved = conclusions::to_json(&conclusions::Conclusions::default());
    // Unknown optional fields are valid; make this file visibly outweigh the catalog.
    saved.set("future_evidence", "x".repeat(20_000).into());
    let path = conclusions::conclusions_path(&library.0);
    std::fs::write(&path, saved.to_string_pretty()).unwrap();
    let bytes = std::fs::metadata(store::catalog_path(&library.0))
        .unwrap()
        .len()
        + std::fs::metadata(path).unwrap().len();
    let output = library.run(&[]);
    assert!(output.contains(&text::format_size(bytes)), "{output}");
}

#[test]
fn album_summaries_saturate_extreme_measures_and_preserve_ordinary_totals() {
    let library = Library::new();
    let files = [
        ("Extreme", 1u64 << 63, 1u64 << 63),
        ("Extreme", 1u64 << 63, 1u64 << 63),
        ("Ordinary", 500, 11),
        ("Ordinary", 700, 13),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (album, duration, size))| {
        let mut tags = tags::RawTags::default();
        tags.insert("artist", "Artist");
        tags.insert("albumartist", "Artist");
        tags.insert("album", album);
        tags.insert("title", format!("Track {index}"));
        tags.properties.duration_ms = Some(duration);
        ScannedFile {
            path: format!("/music/{album}/{index}.flac"),
            size,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }
    })
    .collect();
    let catalog = model::build(files, vec!["/music".into()], 1, &[]);
    store::save(&catalog, &store::catalog_path(&library.0)).unwrap();
    let paths = [
        store::catalog_path(&library.0),
        conclusions::conclusions_path(&library.0),
        aede_core::user::user_path(&library.0),
        aede_core::sources::sources_path(&library.0),
    ];
    let snapshot = || {
        paths
            .iter()
            .map(|path| path.exists().then(|| std::fs::read(path).unwrap()))
            .collect::<Vec<_>>()
    };
    let before = snapshot();
    for (album, duration, size) in [("Extreme", u64::MAX, u64::MAX), ("Ordinary", 1200, 24)] {
        let result = Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(["album", album, "--data"])
            .arg(&library.0)
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        let output = String::from_utf8(result.stdout).unwrap();
        let expected = format!(
            "2 tracks · {} · {}",
            text::format_duration(duration),
            text::format_size(size)
        );
        assert!(output.contains(&expected), "{output}");
        assert_eq!(snapshot(), before, "album read changed persistent stores");
    }
}

#[test]
fn labels_sort_track_and_album_counts_independently_with_stable_pages() {
    let library = Library::new();
    let mut files = Vec::new();
    for (album, label, count) in [
        ("Alpha Many", "Alpha Label", 3),
        ("Beta First", "Beta Label", 1),
        ("Beta Second", "Beta Label", 1),
        ("Gamma Pair", "Gamma Label", 2),
    ] {
        for index in 0..count {
            let mut tags = tags::RawTags::default();
            tags.insert("artist", "Artist");
            tags.insert("albumartist", "Artist");
            tags.insert("album", album);
            tags.insert("label", label);
            tags.insert("title", format!("Track {index}"));
            files.push(ScannedFile {
                path: format!("/music/{album}/{index}.flac"),
                size: 1,
                mtime: 1,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            });
        }
    }
    let catalog = model::build(files, vec!["/music".into()], 1, &[]);
    store::save(&catalog, &store::catalog_path(&library.0)).unwrap();
    let paths = [
        store::catalog_path(&library.0),
        conclusions::conclusions_path(&library.0),
        aede_core::user::user_path(&library.0),
        aede_core::sources::sources_path(&library.0),
    ];
    let snapshot = || {
        paths
            .iter()
            .map(|path| path.exists().then(|| std::fs::read(path).unwrap()))
            .collect::<Vec<_>>()
    };
    let before = snapshot();
    let run = |options: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(["labels", "--data"])
            .arg(&library.0)
            .args(options)
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert_eq!(
            snapshot(),
            before,
            "label listing changed persistent stores"
        );
        String::from_utf8(result.stdout).unwrap()
    };
    for (sort, expected) in [
        ("tracks", ["Beta Label", "Gamma Label", "Alpha Label"]),
        ("tracks-", ["Alpha Label", "Beta Label", "Gamma Label"]),
        ("albums", ["Alpha Label", "Gamma Label", "Beta Label"]),
        ("albums-", ["Beta Label", "Alpha Label", "Gamma Label"]),
    ] {
        let output = run(&["--json", &format!("--sort={sort}")]);
        let report = json::parse(&output).unwrap();
        let rows = report.as_arr().unwrap();
        let names: Vec<_> = rows
            .iter()
            .map(|row| row.get("label").and_then(|label| label.as_str()).unwrap())
            .collect();
        assert_eq!(names, expected, "--sort={sort}");
        for row in rows {
            let label = row.get("label").and_then(|label| label.as_str()).unwrap();
            let (tracks, albums) = match label {
                "Alpha Label" => (3, 1),
                "Beta Label" => (2, 2),
                "Gamma Label" => (2, 1),
                _ => panic!("unexpected label {label}"),
            };
            assert_eq!(
                row.get("tracks").and_then(|value| value.as_u64()),
                Some(tracks)
            );
            assert_eq!(
                row.get("albums").and_then(|value| value.as_u64()),
                Some(albums)
            );
        }
    }
    let page = run(&["--sort=tracks", "--offset=1", "--limit=1", "--json"]);
    let report = json::parse(&page).unwrap();
    let rows = report.as_arr().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].get("label").and_then(|label| label.as_str()),
        Some("Gamma Label")
    );
    let human = run(&["--sort=tracks", "--offset=1", "--limit=1"]);
    assert!(human.contains("Gamma Label"), "{human}");
    assert!(
        !human.contains("Alpha Label") && !human.contains("Beta Label"),
        "{human}"
    );
    let gamma = human
        .lines()
        .find(|line| line.contains("Gamma Label"))
        .unwrap();
    assert_eq!(gamma.matches('█').count(), 10, "{human}");
}

#[test]
fn sourced_country_exports_keep_sorted_windows_and_numeric_totals() {
    use aede_core::model::EntityKind;
    use aede_core::sources::{ArtistFacts, Confidence, Facts, SourceRecord, Sources};
    use aede_core::user::EntityRef;

    let library = Library::new();
    let catalog_path = store::catalog_path(&library.0);
    let mut catalog = store::load(&catalog_path).unwrap().unwrap();
    for (file, size) in catalog.files.iter_mut().zip([20, 30, 10]) {
        file.size = size;
    }
    for (track, duration) in catalog.tracks.iter_mut().zip([1000, 2000, 10000]) {
        track.duration_ms = Some(duration);
    }
    store::save(&catalog, &catalog_path).unwrap();
    let mut held = Sources::default();
    for artist in &catalog.artists {
        let (area, code) = if artist.name == "Gamma" {
            ("United Kingdom", "GB")
        } else {
            ("France", "FR")
        };
        held.set(SourceRecord {
            key: EntityRef::of(&catalog, EntityKind::Artist, artist.id)
                .unwrap()
                .key,
            source: aede_core::sources::MUSICBRAINZ.into(),
            source_id: None,
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                area: Some(area.into()),
                country_code: Some(code.into()),
                ..Default::default()
            }),
        });
    }
    aede_core::sources::save(&held, &aede_core::sources::sources_path(&library.0)).unwrap();
    let snapshots = || {
        [
            "catalog.json",
            "conclusions.json",
            "sources.json",
            "user.json",
        ]
        .map(|name| std::fs::read(library.0.join(name)).ok())
    };
    let before = snapshots();
    let run = |extra: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(["countries", "--data"])
            .arg(&library.0)
            .args(extra)
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        assert_eq!(snapshots(), before, "changed stores for {extra:?}");
        output
    };
    let text = |extra: &[&str]| {
        let output = run(extra);
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let names = |report: &json::Json| {
        report
            .as_arr()
            .unwrap()
            .iter()
            .map(|row| row.field_str("country").unwrap())
            .collect::<Vec<_>>()
    };
    let page = json::parse(&text(&["--json", "--sort=name", "--offset=1", "--limit=1"])).unwrap();
    assert_eq!(names(&page), ["United Kingdom"]);
    let row = &page.as_arr().unwrap()[0];
    for (key, value) in [
        ("artists", 1),
        ("tracks", 1),
        ("duration_ms", 10000),
        ("size_bytes", 10),
    ] {
        assert_eq!(row.field_u64(key), Some(value));
    }
    assert_eq!(row.field_str("iso_code").as_deref(), Some("gb"));
    assert_eq!(row.field_str("initials").as_deref(), Some("uk"));
    let header = "country,iso_code,initials,artists,tracks,duration_ms,size_bytes\r\n";
    assert_eq!(
        text(&["--csv", "--sort=name", "--offset=1", "--limit=1"]),
        format!("{header}United Kingdom,gb,uk,1,1,10000,10\r\n")
    );
    let human = text(&["--sort=name", "--offset=1", "--limit=1"]);
    assert!(human.contains("United Kingdom"));
    assert!(!human.contains("France"));
    let human = text(&["--sort=name-", "--limit=1"]);
    let uk = human
        .lines()
        .find(|line| line.contains("United Kingdom") && line.contains('█'))
        .unwrap();
    assert_eq!(uk.matches('█').count(), 10, "{human}");
    for (sort, expected) in [
        ("name", ["France", "United Kingdom"]),
        ("name-", ["United Kingdom", "France"]),
        ("albums", ["United Kingdom", "France"]),
        ("albums-", ["France", "United Kingdom"]),
        ("tracks", ["United Kingdom", "France"]),
        ("tracks-", ["France", "United Kingdom"]),
        ("duration", ["France", "United Kingdom"]),
        ("duration-", ["United Kingdom", "France"]),
        ("size", ["United Kingdom", "France"]),
        ("size-", ["France", "United Kingdom"]),
    ] {
        let option = format!("--sort={sort}");
        let all = json::parse(&text(&["--json", &option, "--all"])).unwrap();
        assert_eq!(names(&all), expected, "{sort}");
        let tail = json::parse(&text(&["--json", &option, "--all", "--offset=1"])).unwrap();
        assert_eq!(names(&tail), expected[1..], "{sort}");
    }
    let empty = json::parse(&text(&["--json", "--offset=99"])).unwrap();
    assert!(empty.as_arr().unwrap().is_empty());
    assert_eq!(text(&["--csv", "--offset=99"]), header);
    for format in ["--json", "--csv"] {
        let path = library.0.join(format!("country-page-{format}.txt"));
        let notice = text(&[
            format,
            "--sort=name",
            "--offset=1",
            "--limit=1",
            "--output",
            path.to_str().unwrap(),
        ]);
        assert!(notice.contains("written to"), "{notice}");
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("United Kingdom") && !saved.contains("France"));
        for window in ["--limit=0", "--offset=-1"] {
            let output = run(&[format, window, "--output", path.to_str().unwrap()]);
            assert!(!output.status.success());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
        }
    }
}

#[test]
fn genre_and_label_exports_honour_and_validate_track_windows_before_output() {
    let library = Library::new();
    let files = ["Alpha", "Beta", "Gamma"]
        .into_iter()
        .map(|name| {
            let mut tags = tags::RawTags::default();
            for field in ["artist", "albumartist", "album", "title"] {
                tags.insert(field, name);
            }
            tags.insert("genre", "Facet Genre");
            tags.insert("label", "Facet Label");
            ScannedFile {
                path: format!("/music/{name}/track.flac"),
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
    let catalog = model::build(files, vec!["/music".into()], 1, &[]);
    store::save(&catalog, &store::catalog_path(&library.0)).unwrap();
    let paths = [
        store::catalog_path(&library.0),
        conclusions::conclusions_path(&library.0),
        aede_core::user::user_path(&library.0),
        aede_core::sources::sources_path(&library.0),
    ];
    let snapshot = || {
        paths
            .iter()
            .map(|path| path.exists().then(|| std::fs::read(path).unwrap()))
            .collect::<Vec<_>>()
    };
    let before = snapshot();
    let output = library.0.join("existing-report");
    std::fs::write(&output, "preserve this report").unwrap();
    for command in [
        vec!["genre", "Facet Genre"],
        vec!["label", "Facet Label", "--offline"],
    ] {
        let run = |options: &[&str]| {
            let result = Command::new(env!("CARGO_BIN_EXE_aede"))
                .args(&command)
                .arg("--data")
                .arg(&library.0)
                .args(options)
                .env("NO_COLOR", "1")
                .output()
                .unwrap();
            assert_eq!(
                snapshot(),
                before,
                "facet listing changed persistent stores"
            );
            result
        };
        for format in ["--json", "--csv", "--m3u"] {
            let result = run(&[format, "--limit=1", "--offset=1"]);
            assert!(result.status.success(), "{command:?}: {result:?}");
            let text = String::from_utf8(result.stdout).unwrap();
            match format {
                "--json" => {
                    let report = json::parse(&text).unwrap();
                    let rows = report.as_arr().unwrap();
                    assert_eq!(rows.len(), 1, "{command:?} ignored the track window");
                    assert_eq!(
                        rows[0].get("title").and_then(|value| value.as_str()),
                        Some("Beta")
                    );
                }
                "--csv" => {
                    assert_eq!(text.lines().count(), 2, "{text}");
                    assert!(text.contains("/music/Beta/track.flac"), "{text}");
                }
                "--m3u" => {
                    let entries: Vec<_> =
                        text.lines().filter(|line| !line.starts_with('#')).collect();
                    assert_eq!(entries, ["/music/Beta/track.flac"]);
                }
                _ => unreachable!(),
            }
            for invalid in ["--limit=0", "--offset=invalid"] {
                let result = run(&[format, invalid, "--output", output.to_str().unwrap()]);
                assert!(!result.status.success(), "{command:?} accepted {invalid}");
                assert!(result.stdout.is_empty(), "{result:?}");
                assert_eq!(
                    std::fs::read_to_string(&output).unwrap(),
                    "preserve this report"
                );
            }
        }
        let result = run(&["--all", "--offset=1", "--json"]);
        assert!(result.status.success(), "{result:?}");
        let text = String::from_utf8(result.stdout).unwrap();
        let report = json::parse(&text).unwrap();
        let titles: Vec<_> = report
            .as_arr()
            .unwrap()
            .iter()
            .map(|row| row.get("title").and_then(|value| value.as_str()).unwrap())
            .collect();
        assert_eq!(titles, ["Beta", "Gamma"]);
        let result = run(&["--offset=99", "--json"]);
        assert!(result.status.success(), "{result:?}");
        let report = json::parse(&String::from_utf8(result.stdout).unwrap()).unwrap();
        assert!(report.as_arr().unwrap().is_empty());
        let result = run(&["--offset=99", "--m3u"]);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("nothing to put"));
        let result = run(&["--all", "--limit=1", "--json"]);
        assert!(
            !result.status.success(),
            "{command:?} accepted conflicting window options"
        );
    }
}

#[test]
fn m0_audit_navigation_and_search_use_selected_programme_metadata() {
    let source =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/data-images/bridge.iso");
    let source_before = std::fs::read(&source).unwrap();
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let library = Library::new();
        let mut metadata = aede_core::data_image::inspect(&source).unwrap();
        assert!(metadata.entries.len() >= 2);
        metadata.entries.truncate(2);
        for (index, entry) in metadata.entries.iter_mut().enumerate() {
            let codec = if index == 0 { "flac" } else { "mp3" };
            entry.path = format!("Album/0{}.{codec}", index + 1);
            entry.tags = tags::RawTags {
                properties: tags::AudioProperties {
                    codec: codec.into(),
                    container: codec.into(),
                    channels: Some(2),
                    sample_rate: Some(if index == 0 { 96000 } else { 44100 }),
                    bit_depth: (index == 0).then_some(24),
                    bitrate_kbps: (index == 1).then_some(320),
                    duration_ms: Some((index as u64 + 1) * 1000),
                    lossless: index == 0,
                },
                ..Default::default()
            };
            for (key, value) in [
                ("artist", "Ensemble"),
                ("albumartist", "Ensemble"),
                ("album", "Image album"),
                ("title", if index == 0 { "First" } else { "Second" }),
                ("date", "1991"),
                (
                    "musicbrainz_releasegroupid",
                    "11111111-1111-4111-8111-111111111111",
                ),
            ] {
                entry.tags.insert(key, value);
            }
            entry.tags.insert("tracknumber", (index + 1).to_string());
        }
        metadata.entries[0]
            .tags
            .insert("comment", "Réédition témoin");
        let mut image_tags = tags::RawTags {
            data_image: Some(metadata),
            properties: tags::AudioProperties {
                codec: "data-image".into(),
                container: "iso".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        image_tags.insert("comment", "Container-only gloss");
        let image = ScannedFile {
            path: "/music/disc.iso".into(),
            size: 20_000_000,
            mtime: 1,
            tags: image_tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        };
        let mut ordinary_tags = tags::RawTags {
            properties: tags::AudioProperties {
                codec: "pcm".into(),
                container: "wav".into(),
                channels: Some(6),
                sample_rate: Some(48000),
                bit_depth: Some(32),
                duration_ms: Some(3000),
                lossless: true,
                ..Default::default()
            },
            ..Default::default()
        };
        for (key, value) in [
            ("artist", "Ensemble"),
            ("albumartist", "Ensemble"),
            ("album", "Ordinary album"),
            ("title", "Third"),
            ("tracknumber", "1"),
            ("comment", "Standalone observation"),
        ] {
            ordinary_tags.insert(key, value);
        }
        let ordinary = ScannedFile {
            path: "/music/ordinary/01.wav".into(),
            size: 1_000_000,
            mtime: 1,
            tags: ordinary_tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        };
        let catalog = model::build(vec![image, ordinary], vec!["/music".into()], 100, &[]);
        let catalog = store::from_json(&store::to_json(&catalog))
            .expect("the selected image programmes form a strict, complete catalogue");
        assert_eq!(
            (
                catalog.files.len(),
                catalog.tracks.len(),
                catalog.releases.len()
            ),
            (2, 3, 2)
        );
        let active = library.0.join(if sqlite {
            store::sqlite::FILE
        } else {
            store::CATALOG_FILE
        });
        store::save_catalog_only(&catalog, &active).unwrap();
        let snapshots: Vec<_> = [
            store::CATALOG_FILE,
            store::sqlite::FILE,
            conclusions::CONCLUSIONS_FILE,
            "user.json",
            "sources.json",
        ]
        .into_iter()
        .map(|name| (name, std::fs::read(library.0.join(name)).ok()))
        .collect();
        let report = json::parse(&library.run(&["--json", "--all"])).unwrap();
        assert_eq!(report.field_u64("files"), Some(2));
        assert_eq!(report.field_u64("tracks"), Some(3));
        let terminal = library.run(&["--all"]);
        assert!(
            terminal
                .lines()
                .any(|line| line.split_whitespace().eq(["Audio", "files", "2"])),
            "{terminal}"
        );
        for (arguments, expected) in [
            (
                vec!["albums", "--all"],
                vec!["FLAC 24/96", "MP3 320", "PCM 32/48"],
            ),
            (
                vec!["artist", "Ensemble", "--all"],
                vec!["FLAC 24/96", "MP3 320", "PCM 32/48"],
            ),
            (
                vec!["artist", "Ensemble", "--role", "main", "--all"],
                vec!["FLAC 24/96", "MP3 320", "PCM 32/48"],
            ),
            (
                vec!["release-group", "Image album"],
                vec!["FLAC 24/96", "MP3 320"],
            ),
            (vec!["album", "Image album"], vec!["FLAC 24/96", "MP3 320"]),
            (vec!["track", "First"], vec!["FLAC 24/96"]),
        ] {
            let output = Command::new(env!("CARGO_BIN_EXE_aede"))
                .args(&arguments)
                .arg("--data")
                .arg(&library.0)
                .env("NO_COLOR", "1")
                .output()
                .unwrap();
            if !output.status.success() {
                failures.push(format!(
                    "sqlite={sqlite}, {arguments:?} failed: {}",
                    String::from_utf8_lossy(&output.stderr)
                ));
                continue;
            }
            let text = String::from_utf8(output.stdout).unwrap();
            if text.contains("DATA-IMAGE") || expected.iter().any(|label| !text.contains(label)) {
                failures.push(format!("sqlite={sqlite}, {arguments:?}: expected selected qualities {expected:?}; output:\n{text}"));
            }
        }
        for (term, expected) in [
            ("reedition temoin", Some(("First", "Réédition témoin"))),
            ("container-only gloss", None),
            (
                "standalone observation",
                Some(("Third", "Standalone observation")),
            ),
        ] {
            let result = Command::new(env!("CARGO_BIN_EXE_aede"))
                .args(["search", term, "--comments", "--json"])
                .arg("--data")
                .arg(&library.0)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "sqlite={sqlite}, {term}: {result:?}"
            );
            let text = String::from_utf8(result.stdout).unwrap();
            let json = json::parse(&text).unwrap();
            let rows = json.as_arr().unwrap();
            assert_eq!(
                rows.len(),
                usize::from(expected.is_some()),
                "{term}: {text}"
            );
            if let Some((title, comment)) = expected {
                assert_eq!(rows[0].field_str("found_in").as_deref(), Some("comment"));
                assert_eq!(rows[0].field_str("name").as_deref(), Some(title));
                assert_eq!(rows[0].field_str("context").as_deref(), Some(comment));
            }
        }
        for (name, bytes) in snapshots {
            assert_eq!(
                std::fs::read(library.0.join(name)).ok(),
                bytes,
                "read-only navigation changed {name}"
            );
        }
    }
    assert_eq!(std::fs::read(source).unwrap(), source_before);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_local_inspection_and_listings_preserve_literal_sgr_metadata() {
    fn contains_text(value: &json::Json, expected: &str) -> bool {
        match value {
            json::Json::Str(text) => text == expected,
            json::Json::Arr(rows) => rows.iter().any(|row| contains_text(row, expected)),
            json::Json::Obj(fields) => fields.values().any(|field| contains_text(field, expected)),
            _ => false,
        }
    }

    let library = Library::new();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures/track.flac");
    let original = std::fs::read(&fixture).unwrap();
    // Windows disallows C0 controls in a filename; retained metadata is portable.
    let name = if cfg!(unix) {
        "a\x1b[31mb.flac"
    } else {
        "ab.flac"
    };
    let source = library.0.join(name);
    std::fs::write(&source, &original).unwrap();
    let path = source.to_str().unwrap();
    let (artist, shown_artist) = ("A\x1b[31mB", "A\\u{1b}[31mB");
    let (album, shown_album) = ("L\x1b[31mP", "L\\u{1b}[31mP");
    let (title, shown_title) = ("T\x1b[31mS", "T\\u{1b}[31mS");
    let mut native = tags::read(&source).unwrap();
    native.fields.clear();
    for (field, value) in [
        ("artist", artist),
        ("albumartist", artist),
        ("album", album),
        ("title", title),
        ("date", "2020"),
        ("tracknumber", "1"),
    ] {
        native.insert(field, value);
    }
    let catalog = model::build(
        vec![ScannedFile {
            path: path.into(),
            size: original.len() as u64,
            mtime: 1,
            tags: native,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![library.0.to_str().unwrap().into()],
        100,
        &[],
    );
    let catalog = store::from_json(&store::to_json(&catalog)).unwrap();
    assert_eq!(catalog.artists[0].name, artist);
    assert_eq!(catalog.releases[0].title, album);
    assert_eq!(catalog.tracks[0].title, title);
    store::save(&catalog, &store::catalog_path(&library.0)).unwrap();
    let snapshots: Vec<_> = [
        store::CATALOG_FILE,
        store::sqlite::FILE,
        conclusions::CONCLUSIONS_FILE,
        "user.json",
        "sources.json",
    ]
    .into_iter()
    .map(|name| (name, std::fs::read(library.0.join(name)).ok()))
    .collect();
    let run = |arguments: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_aede"))
            .args(arguments)
            .arg("--data")
            .arg(&library.0)
            .env("NO_COLOR", "1")
            .env("AEDE_DELEGATED_DATA_DIR", &library.0)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let shown_path = path.replace('\x1b', "\\u{1b}");
    let query = format!("title:\"{title}\"");
    let shown_query = format!("title:\"{shown_title}\"");
    let mut failures = Vec::new();
    for (arguments, expected) in [
        (vec!["file", path], vec![shown_path.as_str()]),
        (
            vec!["track", title, "--all"],
            vec![shown_title, shown_album, shown_artist, shown_path.as_str()],
        ),
        (
            vec!["album", album, "--all"],
            vec![shown_album, shown_artist, shown_title],
        ),
        (vec!["albums", "--all"], vec![shown_album, shown_artist]),
        (vec!["artists", "--all"], vec![shown_artist]),
        (
            vec!["query", query.as_str(), "--all"],
            vec![shown_query.as_str(), shown_title, shown_artist, shown_album],
        ),
        (vec!["stats", "--all"], vec![shown_artist]),
    ] {
        let shown = run(&arguments);
        assert!(
            !shown.contains('\x1b'),
            "{arguments:?}: redirected output contains a terminal instruction"
        );
        for wanted in expected {
            if !shown.contains(wanted) {
                failures.push(format!(
                    "{arguments:?}: expected literal {wanted:?}, got {shown:?}"
                ));
            }
        }
    }
    let colored = Command::new(env!("CARGO_BIN_EXE_aede"))
        .args(["albums", "--all", "--data"])
        .arg(&library.0)
        .env_remove("NO_COLOR")
        .env("AEDE_DELEGATED_CHILD", "1")
        .env("AEDE_DELEGATED_STDOUT_TTY", "1")
        .env("AEDE_DELEGATED_DATA_DIR", &library.0)
        .output()
        .unwrap();
    assert!(colored.status.success(), "{colored:?}");
    let colored = String::from_utf8(colored.stdout).unwrap();
    assert!(
        colored.contains("\x1b[31m◷\x1b[0m"),
        "Aède's own unplayed marker must retain its style: {colored:?}"
    );
    if !colored.contains(shown_album) || !colored.contains(shown_artist) {
        failures.push(format!(
            "colored albums must keep external metadata literal: {colored:?}"
        ));
    }
    for (arguments, expected) in [
        (
            vec!["track", title, "--json", "--all"],
            vec![title, album, artist, path],
        ),
        (vec!["albums", "--json", "--all"], vec![album, artist]),
        (vec!["artists", "--json", "--all"], vec![artist]),
        (vec!["stats", "--json", "--all"], vec![artist]),
    ] {
        let report = json::parse(&run(&arguments)).unwrap();
        for wanted in expected {
            assert!(
                contains_text(&report, wanted),
                "{arguments:?}: original metadata {wanted:?} was changed in JSON"
            );
        }
    }
    for (arguments, expected) in [
        (vec!["albums", "--csv", "--all"], vec![album, artist]),
        (vec!["artists", "--csv", "--all"], vec![artist]),
    ] {
        let csv = run(&arguments);
        for wanted in expected {
            assert!(
                csv.contains(wanted),
                "{arguments:?}: original metadata {wanted:?} was changed in CSV"
            );
        }
    }
    for (name, before) in snapshots {
        assert_eq!(
            std::fs::read(library.0.join(name)).ok(),
            before,
            "read-only command changed {name}"
        );
    }
    assert_eq!(std::fs::read(source).unwrap(), original);
    assert_eq!(std::fs::read(fixture).unwrap(), original);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m0_audit_album_exports_and_detail_share_zero_disc_and_present_disc_counts() {
    let cases = [
        ("Zero with absent", Some("0"), None, 1usize),
        ("Zero with one", Some("0"), Some("1"), 1),
        ("Present discs one and three", Some("1"), Some("3"), 2),
    ];
    let mut failures = Vec::new();
    for sqlite in [false, true] {
        let library = Library::new();
        let files = cases
            .iter()
            .flat_map(|(album, first, second, _)| {
                [*first, *second]
                    .into_iter()
                    .enumerate()
                    .map(move |(index, disc)| {
                        let mut tags = tags::RawTags::default();
                        for (field, value) in [
                            ("artist", "Ensemble"),
                            ("albumartist", "Ensemble"),
                            ("album", *album),
                        ] {
                            tags.insert(field, value);
                        }
                        tags.insert("title", format!("Song {index}"));
                        tags.insert("tracknumber", (index + 1).to_string());
                        if let Some(disc) = disc {
                            tags.insert("discnumber", disc);
                        }
                        tags.properties.codec = "flac".into();
                        tags.properties.duration_ms = Some(1000);
                        ScannedFile {
                            path: format!("/music/{album}/{index:02}.flac"),
                            size: 10,
                            mtime: 1,
                            tags,
                            folder_cover: None,
                            sidecar: None,
                            integrity: None,
                            fingerprint: None,
                        }
                    })
            })
            .collect();
        let catalog = model::build(files, vec!["/music".into()], 1, &[]);
        let catalog_path = library.0.join(if sqlite {
            store::sqlite::FILE
        } else {
            store::CATALOG_FILE
        });
        store::save_catalog_only(&catalog, &catalog_path).unwrap();
        assert_eq!(store::catalog_path(&library.0), catalog_path);
        let loaded = store::load(&catalog_path).unwrap().unwrap();
        assert_eq!(loaded.releases.len(), 3);
        for (album, _, _, expected) in cases {
            let release = loaded
                .releases
                .iter()
                .find(|release| release.title == album)
                .unwrap();
            assert_eq!(loaded.release_disc_count(release.id), expected);
        }
        let paths = [
            catalog_path,
            library.0.join(store::CATALOG_FILE),
            conclusions::conclusions_path(&library.0),
            aede_core::user::user_path(&library.0),
            aede_core::sources::sources_path(&library.0),
        ];
        let snapshot = || {
            paths
                .iter()
                .map(|path| path.exists().then(|| std::fs::read(path).unwrap()))
                .collect::<Vec<_>>()
        };
        let before = snapshot();
        let run = |values: &[&str]| {
            let output = Command::new(env!("CARGO_BIN_EXE_aede"))
                .args(values)
                .arg("--data")
                .arg(&library.0)
                .env("NO_COLOR", "1")
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            String::from_utf8(output.stdout).unwrap()
        };
        let report = json::parse(&run(&["albums", "--all", "--json"])).unwrap();
        let rows = report.as_arr().unwrap();
        let csv = run(&["albums", "--all", "--csv"]);
        let mut lines = csv.lines();
        let header: Vec<_> = lines.next().unwrap().split(',').collect();
        let album_column = header.iter().position(|field| *field == "album").unwrap();
        let disc_column = header.iter().position(|field| *field == "discs").unwrap();
        let csv_rows: Vec<Vec<_>> = lines.map(|line| line.split(',').collect()).collect();
        for (album, _, _, expected) in cases {
            let row = rows
                .iter()
                .find(|row| row.field_str("album").as_deref() == Some(album))
                .unwrap();
            if row.field_u64("discs") != Some(expected as u64) {
                failures.push(format!(
                    "sqlite={sqlite} JSON {album}: discs={:?} expected={expected}",
                    row.get("discs")
                ));
            }
            let row = csv_rows
                .iter()
                .find(|row| row[album_column] == album)
                .unwrap();
            if row[disc_column] != expected.to_string() {
                failures.push(format!(
                    "sqlite={sqlite} CSV {album}: discs={} expected={expected}",
                    row[disc_column]
                ));
            }
            let human = run(&["album", album]);
            let summary = human
                .lines()
                .find(|line| line.contains("2 tracks ·"))
                .unwrap();
            if summary.contains("2 discs ·") != (expected == 2) || summary.contains("3 discs ·") {
                failures.push(format!("sqlite={sqlite} detail {album}: {summary}"));
            }
            assert_eq!(snapshot(), before, "album reads must preserve every store");
        }
    }
    assert!(
        failures.is_empty(),
        "album formats must count discs present, with zero normalized as unnumbered: {failures:#?}"
    );
}

#[cfg(unix)]
#[test]
fn m0_audit_check_reports_keep_source_paths_and_verdict_reasons_literal() {
    use aede_core::{audit::integrity::Verdict, model::IntegrityRecord};

    let library = Library::new();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/fixtures/track.flac");
    let bytes = std::fs::read(&fixture).unwrap();
    let present = library.0.join("program \x1b[31mred.flac");
    let missing = library.0.join("missing \x1b[31mred.flac");
    let detail = "retained CRC \x1b[32mreason";
    let mut files = Vec::new();
    for (index, path) in [&present, &missing].into_iter().enumerate() {
        std::fs::write(path, &bytes).unwrap();
        let metadata = std::fs::metadata(path).unwrap();
        let mut native = tags::read(path).unwrap();
        native.insert("title", format!("Check source {index}"));
        files.push(ScannedFile {
            path: path.to_str().unwrap().into(),
            size: metadata.len(),
            mtime: aede_core::clock::mtime_seconds(&metadata),
            tags: native,
            folder_cover: None,
            sidecar: None,
            integrity: Some(IntegrityRecord {
                verdict: if index == 0 {
                    Verdict::Damaged {
                        detail: detail.into(),
                    }
                } else {
                    Verdict::Intact
                },
                method: "flac-frame-crc".into(),
                checked_at: 123,
            }),
            fingerprint: Some(aede_core::fingerprint::Fingerprint {
                data: format!("retained-fingerprint-{index}"),
                seconds: 12,
            }),
        });
    }
    let mut catalog = model::build(files, vec![library.0.to_str().unwrap().into()], 100, &[]);
    catalog.analyses.push(aede_core::analysis::FileAnalysis {
        path: library.0.join("waiting.flac").to_str().unwrap().into(),
        source: "flaccompagnon".into(),
        integrated_lufs: Some(-16.0),
        ..Default::default()
    });
    let catalog_path = store::catalog_path(&library.0);
    store::save(&catalog, &catalog_path).unwrap();
    aede_core::user::save(
        &aede_core::user::UserData::default(),
        &aede_core::user::user_path(&library.0),
    )
    .unwrap();
    aede_core::sources::save(
        &aede_core::sources::Sources::default(),
        &aede_core::sources::sources_path(&library.0),
    )
    .unwrap();
    // The recorded file really existed; only the second source disappears.
    std::fs::remove_file(&missing).unwrap();
    let paths = [
        store::CATALOG_FILE,
        store::sqlite::FILE,
        conclusions::CONCLUSIONS_FILE,
        "user.json",
        "sources.json",
    ];
    let snapshot = || paths.map(|name| std::fs::read(library.0.join(name)).ok());
    let before = snapshot();
    let run = |arguments: &[&str], color: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aede"));
        command
            .args(arguments)
            .arg("--data")
            .arg(&library.0)
            .env("AEDE_DELEGATED_DATA_DIR", &library.0);
        if color {
            command
                .env_remove("NO_COLOR")
                .env("AEDE_DELEGATED_CHILD", "1")
                .env("AEDE_DELEGATED_STDOUT_TTY", "1");
        } else {
            command
                .env("NO_COLOR", "1")
                .env_remove("AEDE_DELEGATED_CHILD")
                .env_remove("AEDE_DELEGATED_STDOUT_TTY");
        }
        command.output().unwrap()
    };
    let shown_present = "program \\u{1b}[31mred.flac";
    let shown_missing = "missing \\u{1b}[31mred.flac";
    let shown_detail = "retained CRC \\u{1b}[32mreason";
    let mut failures = Vec::new();
    for color in [false, true] {
        let cached = run(&["check"], color);
        assert!(cached.status.success(), "{cached:?}");
        let cached = String::from_utf8(cached.stdout).unwrap();
        for expected in [
            "retained verdicts could not be reused",
            "Not verified",
            "Unreadable files",
        ] {
            assert!(
                cached.contains(expected),
                "{expected} missing from {cached:?}"
            );
        }
        if color {
            assert!(
                cached.contains("\x1b[1m"),
                "Aède's own heading must retain colour"
            );
        } else {
            assert!(
                !cached.contains('\x1b'),
                "NO_COLOR must not carry terminal instructions"
            );
        }
        for wanted in [shown_present, shown_missing, shown_detail] {
            if !cached.contains(wanted) {
                failures.push(format!(
                    "cached check color={color}: missing {wanted:?}: {cached:?}"
                ));
            }
        }
        let decoded = run(&["check", "--decode-test"], color);
        assert!(
            !decoded.status.success(),
            "the absent source must fail the complete check"
        );
        let decoded = String::from_utf8(decoded.stdout).unwrap();
        assert!(
            decoded.contains("Decoded") && decoded.contains("Failed"),
            "both real decode outcomes must be shown: {decoded:?}"
        );
        if !decoded.contains("Full decode test") {
            failures.push(format!(
                "decode check color={color}: missing the report heading"
            ));
        }
        if !color {
            assert!(!decoded.contains('\x1b'));
        }
        for wanted in [shown_present, shown_missing] {
            if !decoded.contains(wanted) {
                failures.push(format!(
                    "decode check color={color}: missing {wanted:?}: {decoded:?}"
                ));
            }
        }
        let machine = run(&["check", "--decode-test", "--json"], color);
        assert!(!machine.status.success());
        let report = json::parse(&String::from_utf8(machine.stdout).unwrap()).unwrap();
        let rows = report.get("files").unwrap().as_arr().unwrap();
        let found = |path: &std::path::Path| {
            rows.iter()
                .find(|row| row.field_str("path").as_deref() == path.to_str())
                .unwrap()
        };
        assert_eq!(found(&present).field_str("status").as_deref(), Some("ok"));
        assert_eq!(found(&missing).field_str("status").as_deref(), Some("ko"));
        assert_eq!(
            snapshot(),
            before,
            "cached/decode/JSON reads must preserve every store"
        );
        assert_eq!(std::fs::read(&present).unwrap(), bytes);
        assert!(!missing.exists());
    }
    // A real failed recheck reaches the shared failure table. The legitimate
    // verdict publications stay separate from read-only rendering assertions.
    for color in [false, true] {
        let output = run(&["check", "--full", "--threads=1"], color);
        assert!(
            output.status.success(),
            "ordinary check keeps its documented per-file error policy: {output:?}"
        );
        let shown = String::from_utf8(output.stdout).unwrap();
        assert!(
            shown.contains("Unreadable files"),
            "shared failure table was not reached: {shown:?}"
        );
        if !color {
            assert!(!shown.contains('\x1b'));
        }
        if !shown.contains(shown_missing) {
            failures.push(format!(
                "failed recheck color={color}: missing literal path: {shown:?}"
            ));
        }
        let read = store::load(&catalog_path).unwrap().unwrap();
        let current = |path: &std::path::Path| {
            read.files
                .iter()
                .find(|file| file.path == path.to_str().unwrap())
                .unwrap()
        };
        assert_eq!(
            current(&present).integrity.as_ref().unwrap().verdict,
            Verdict::Intact
        );
        assert!(
            current(&missing).integrity.is_none(),
            "failed recheck clears the old verdict"
        );
        for file in &catalog.files {
            assert_eq!(
                current(std::path::Path::new(&file.path)).fingerprint,
                file.fingerprint
            );
        }
        assert_eq!(read.analyses, catalog.analyses);
        assert_eq!(
            std::fs::read(aede_core::user::user_path(&library.0)).ok(),
            before[3]
        );
        assert_eq!(
            std::fs::read(aede_core::sources::sources_path(&library.0)).ok(),
            before[4]
        );
        assert_eq!(std::fs::read(&present).unwrap(), bytes);
        assert!(!missing.exists());
    }
    assert_eq!(std::fs::read(&fixture).unwrap(), bytes);
    assert!(
        failures.is_empty(),
        "terminal check reports must keep external text literal: {failures:#?}"
    );
}
