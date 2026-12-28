use super::*;
use crate::test_support::{encoded, json_response, request, sample_state};
use aede_core::model::{IntegrityRecord, ScannedFile};
use aede_core::tags::RawTags;

#[test]
fn m2_storage_bytes_audit_shared_image_sources_are_counted_once_per_http_group() {
    use crate::accounts_test_support::http;
    use crate::test_support::{start_server, test_runtime};
    use aede_core::data_image;

    let runtime = test_runtime();
    let fixture = Fixture::new();
    let asset =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/data-images/bridge.iso");
    let asset_bytes = std::fs::read(&asset).unwrap();
    let inspected = data_image::inspect(&asset).unwrap();
    let template = inspected
        .entries
        .iter()
        .find(|entry| !entry.is_cue())
        .unwrap();
    let entries = [1000, 2000, 3000]
        .into_iter()
        .enumerate()
        .map(|(index, duration)| {
            let mut entry = template.clone();
            entry.path = format!("0{}.flac", index + 1);
            entry.size = 100;
            entry.tags = RawTags::default();
            entry.tags.insert("title", format!("Tune {}", index + 1));
            entry.tags.insert("artist", "Ensemble");
            entry.tags.insert("albumartist", "Ensemble");
            entry
                .tags
                .insert("album", if index < 2 { "Album A" } else { "Album B" });
            entry
                .tags
                .insert("date", if index < 2 { "1991" } else { "1992" });
            if index < 2 {
                entry.tags.insert("tracknumber", (index + 1).to_string());
                entry.tags.insert("tracktotal", "3");
            }
            entry.tags.properties.codec = "flac".into();
            entry.tags.properties.lossless = true;
            entry.tags.properties.duration_ms = Some(duration);
            entry
        })
        .collect();
    // Container tags do not invent an album, date or fourth member.
    let mut image_tags = RawTags::default();
    image_tags.insert("artist", "Ensemble");
    image_tags.properties.container = "iso".into();
    image_tags.data_image = Some(data_image::Metadata {
        filesystem: inspected.filesystem.clone(),
        entries,
    });
    let mut loose_tags = RawTags::default();
    loose_tags.insert("artist", "Ensemble");
    loose_tags.insert("title", "Loose track");
    loose_tags.properties.codec = "flac".into();
    loose_tags.properties.lossless = true;
    loose_tags.properties.duration_ms = Some(4000);
    let watched = fixture.dir.join("library");
    let mut catalog = aede_core::model::build(
        vec![
            ScannedFile {
                path: watched.join("album.iso").to_string_lossy().into_owned(),
                size: 2000,
                mtime: 1,
                tags: image_tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            },
            ScannedFile {
                path: fixture
                    .dir
                    .join("outside/loose.flac")
                    .to_string_lossy()
                    .into_owned(),
                size: 1000,
                mtime: 1,
                tags: loose_tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            },
        ],
        vec![watched.to_string_lossy().into_owned()],
        42,
        &[],
    );
    // Keep aggregation independent of member-date derivation.
    for release in &mut catalog.releases {
        let year = match release.title.as_str() {
            "Album A" => 1991,
            "Album B" => 1992,
            other => panic!("unexpected fixture album: {other}"),
        };
        release.year = Some(year);
        release.date = Some(year.to_string());
    }
    assert_eq!(
        (
            catalog.files.len(),
            catalog.tracks.len(),
            catalog.releases.len()
        ),
        (2, 4, 2)
    );
    assert_eq!(
        catalog
            .tracks
            .iter()
            .filter(|track| track.release_id.is_none())
            .count(),
        1
    );
    let raw = store::to_json(&catalog);
    let catalog = store::from_json(&raw).unwrap();
    assert_eq!(
        store::to_json(&catalog),
        raw,
        "the metadata fixture is a strict persistent graph"
    );
    let artist = catalog
        .artists
        .iter()
        .find(|artist| artist.name == "Ensemble")
        .unwrap();
    assert_eq!(catalog.artists.len(), 1);
    let mut evidence = sources::Sources::default();
    evidence.set(sources::SourceRecord {
        key: EntityRef::of(&catalog, EntityKind::Artist, artist.id)
            .unwrap()
            .key,
        source: sources::MUSICBRAINZ.into(),
        source_id: None,
        fetched_at: 1,
        confidence: sources::Confidence::Identified,
        facts: sources::Facts::Artist(sources::ArtistFacts {
            area: Some("France".into()),
            country_code: Some("FR".into()),
            ..Default::default()
        }),
    });
    let state = fixture.state.clone();
    let path = store::catalog_path(&fixture.dir);
    let source_path = sources::sources_path(&fixture.dir);
    {
        let _writer = StoreLock::acquire(&fixture.dir).unwrap();
        store::save_catalog_only(&catalog, &path).unwrap();
        sources::save(&evidence, &source_path).unwrap();
    }
    *state.catalog.blocking_write() = Some(catalog);
    let mut publication = crate::runtime::storage_stamp(&path);
    *state.loaded_stamp.blocking_write() = publication;
    let (address, server) = runtime.block_on(start_server(state.clone()));
    let read = |route: &str| {
        let (status, page, _) = http(address, "GET", route, None, "");
        assert_eq!(status, 200, "{route}: {page}");
        page
    };
    let mut baseline = None;
    let mut differences = Vec::new();
    for sqlite in [false, true] {
        if sqlite {
            {
                let _writer = StoreLock::acquire(&fixture.dir).unwrap();
                assert!(store::sqlite::migrate(&fixture.dir).unwrap());
            }
            runtime.block_on(crate::runtime::refresh_catalog(
                &path,
                &state,
                &mut publication,
                &mut None,
            ));
            assert!(publication.is_some_and(|stamp| stamp.sqlite));
            assert!(state.catalog.blocking_read().is_none());
            assert_eq!(*state.sqlite_scan.blocking_read(), Some(42));
        }
        let active_path = store::catalog_path(&fixture.dir);
        let bytes = std::fs::read(&active_path).unwrap();
        let source_bytes = std::fs::read(&source_path).unwrap();
        let roots = read("/api/v1/roots");
        let years = read("/api/v1/years");
        let countries = read("/api/v1/countries");
        let stats = read("/api/v1/stats");
        let diagnosis = read("/api/v1/doctor");
        let incomplete = diagnosis["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|issue| {
                issue["type"] == "incomplete_album"
                    && issue["detail"]
                        .as_str()
                        .is_some_and(|detail| detail.starts_with("\"Album A\""))
            })
            .expect("the first album has two tracks in the image and announces three");
        assert_eq!(incomplete["file_count"], 1, "sqlite={sqlite}: {incomplete}");
        assert_eq!(incomplete["files_truncated"], false);
        assert_eq!(incomplete["subjects"][0]["kind"], "release");
        assert_eq!(incomplete["subjects"][0]["name"], "Album A");
        assert!(
            incomplete["subjects"][0]["reference"]
                .as_str()
                .is_some_and(|reference| reference.starts_with("release:"))
        );
        assert_eq!(
            incomplete["facts"],
            serde_json::json!({"disc":"1","missing_tracks":"3"})
        );
        let files = incomplete["files"].as_array().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(
            Path::new(files[0].as_str().unwrap()),
            watched.join("album.iso")
        );
        assert_eq!(roots["total"], 2);
        assert_eq!(roots["totals"]["tracks"], 4);
        assert_eq!(roots["totals"]["duration_ms"], 10000);
        assert_eq!(roots["items"][0]["status"], "watched");
        assert_eq!(roots["items"][0]["tracks"], 3);
        assert_eq!(roots["items"][0]["duration_ms"], 6000);
        assert_eq!(roots["items"][1]["status"], "unwatched");
        assert_eq!(roots["items"][1]["tracks"], 1);
        assert_eq!(roots["items"][1]["duration_ms"], 4000);
        assert_eq!(years["total"], 2);
        assert_eq!(years["albums_total"], 2);
        assert_eq!(years["albums_without_year"], 0);
        assert_eq!(years["tracks_without_dated_album"], 1);
        assert_eq!(countries["total"], 1);
        assert_eq!(countries["items"][0]["name"], "France");
        assert_eq!(countries["items"][0]["artists"], 1);
        assert_eq!(countries["items"][0]["tracks"], 4);
        assert_eq!(countries["items"][0]["duration_ms"], 10000);
        assert_eq!(stats["tracks"], 4);
        assert_eq!(stats["albums"], 2);
        assert_eq!(stats["duration_ms"], 10000);
        assert_eq!(stats["tracks_without_album"], 1);
        assert_eq!(stats["bytes"], 3000);
        let actual = serde_json::json!({
            "roots_total":roots["totals"]["bytes"],
            "roots_rows":roots["items"].as_array().unwrap().iter().map(|row|row["bytes"].clone()).collect::<Vec<_>>(),
            "years":years["items"],
            "country_bytes":countries["items"][0]["bytes"],
            "decades":stats["by_decade"]["items"],
        });
        let expected = serde_json::json!({
            "roots_total":3000, "roots_rows":[2000,1000],
            "years":[
                {"year":1991,"albums":1,"tracks":2,"duration_ms":3000,"bytes":2000},
                {"year":1992,"albums":1,"tracks":1,"duration_ms":3000,"bytes":2000}
            ],
            "country_bytes":3000,
            "decades":[{"label":"1990","count":2,"bytes":2000}],
        });
        if actual != expected {
            differences.push(format!(
                "sqlite={sqlite}: expected {expected}, got {actual}"
            ));
        }
        if let Some(baseline) = &baseline {
            assert_eq!(
                &actual, baseline,
                "JSON and SQLite use the same physical groups"
            );
        } else {
            baseline = Some(actual);
        }
        assert_eq!(
            read("/api/v1/roots?offset=1&limit=1")["items"][0],
            roots["items"][1]
        );
        assert_eq!(
            read("/api/v1/years?offset=1&limit=1")["items"][0],
            years["items"][1]
        );
        for (route, page) in [
            ("/api/v1/roots", roots),
            ("/api/v1/years", years),
            ("/api/v1/countries", countries),
            ("/api/v1/stats", stats),
        ] {
            assert_eq!(
                read(route),
                page,
                "stable repeated view, sqlite={sqlite}, {route}"
            );
            let (status, body, _) = http(address, "HEAD", route, None, "");
            assert_eq!(status, 200, "sqlite={sqlite}, {route}");
            assert!(body.is_null());
        }
        assert_eq!(std::fs::read(&active_path).unwrap(), bytes);
        assert_eq!(std::fs::read(&source_path).unwrap(), source_bytes);
    }
    server.abort();
    assert_eq!(std::fs::read(asset).unwrap(), asset_bytes);
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

struct Fixture {
    dir: PathBuf,
    state: ApiState,
}

impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "aede_inspection_{}_{}_{}",
            std::process::id(),
            std::thread::current()
                .name()
                .unwrap_or("test")
                .replace(':', "_"),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let mut state = sample_state();
        state.data_dir = dir.clone();
        let catalog = test_catalog();
        store::save(&catalog, &store::catalog_path(&dir)).unwrap();
        state.catalog = Arc::new(RwLock::new(Some(catalog)));
        Self { dir, state }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).unwrap();
    }
}

fn test_catalog() -> Catalog {
    let scanned = |path: &str, fields: &[(&str, &str)]| {
        let mut tags = RawTags::default();
        for (name, value) in fields {
            tags.insert(name, *value);
        }
        tags.properties.codec = "flac".into();
        tags.properties.lossless = true;
        tags.properties.duration_ms = Some(1000);
        ScannedFile {
            path: path.into(),
            size: 42,
            mtime: 1,
            tags,
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }
    };
    let mut catalog = aede_core::model::build(
        vec![
            scanned(
                "/music/root/01.flac",
                &[
                    ("title", "Écho"),
                    ("artist", "Écho"),
                    ("album", "The Echo Sessions"),
                    ("albumartist", "Écho"),
                    ("genre", "Jazz"),
                    ("date", "2000"),
                    ("composer", "Writer"),
                    ("comment", "First pressing"),
                    ("comment", "Echo vinyl rip"),
                    ("comment", "Alternative Echo notes"),
                ],
            ),
            scanned(
                "/music/root/02.flac",
                &[
                    ("title", "Echoes"),
                    ("artist", "Other"),
                    ("album", "Ocean"),
                    ("genre", "Rock"),
                    ("date", "2001"),
                ],
            ),
            scanned("/music/rooted/03 missing.flac", &[]),
        ],
        vec!["/music/root".into()],
        42,
        &[],
    );
    catalog.excluded.push("/music/root/private".into());
    catalog
}

fn with_server(test: impl FnOnce(SocketAddr, &Fixture)) {
    let fixture = Fixture::new();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let app = routes().with_state(fixture.state.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        test(address, &fixture);
        server.abort();
        let _ = server.await;
    });
}

fn error_response(address: SocketAddr, path: &str, status: u16, code: &str) {
    let response = request(address, path);
    assert!(
        response.starts_with(&format!("HTTP/1.1 {status}")),
        "{response}"
    );
    let body: serde_json::Value =
        serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["error"]["code"], code, "{body}");
}

#[test]
fn inspection_statistics_roots_and_roles_are_structured_and_paginated() {
    with_server(|address, fixture| {
        let stats = json_response(address, "/api/v1/stats?limit=1");
        assert_eq!(stats["files"], 3);
        assert_eq!(stats["tracks"], 3);
        assert_eq!(stats["bytes"], 126);
        assert_eq!(stats["duration_ms"], 3000);
        assert_eq!(stats["by_codec"]["items"][0]["label"], "FLAC");
        assert_eq!(stats["by_codec"]["items"][0]["count"], 3);
        assert_eq!(stats["by_codec"]["limit"], 1);
        assert!(stats["roles"]["total"].as_u64().unwrap() >= 3);
        assert_eq!(stats["roles"]["items"].as_array().unwrap().len(), 1);
        fixture.state.parental.invalidate();
        let next = json_response(address, "/api/v1/stats?limit=1&offset=1");
        assert_eq!(next["scanned_at"], stats["scanned_at"]);
        assert_ne!(next["catalog_revision"], stats["catalog_revision"]);
        let roots = json_response(address, "/api/v1/roots?limit=1");
        assert_eq!(roots["total"], 3);
        assert_eq!(roots["items"][0]["path"], "/music/root");
        assert_eq!(roots["items"][0]["tracks"], 2);
        assert_eq!(roots["totals"]["tracks"], 3);
        assert_eq!(roots["totals"]["bytes"], 126);
        let excluded = json_response(address, "/api/v1/roots?limit=1&offset=1");
        assert_eq!(excluded["items"][0]["status"], "excluded");
        let unwatched = json_response(address, "/api/v1/roots?offset=2");
        assert_eq!(unwatched["items"][0]["status"], "unwatched");
        assert!(unwatched["items"][0]["path"].is_null());
        assert_eq!(
            unwatched["items"][0]["tracks"], 1,
            "rooted is not below root"
        );
        let roles = json_response(address, "/api/v1/roles?limit=1&offset=1");
        assert_eq!(roles["items"].as_array().unwrap().len(), 1);
        assert_eq!(roles["items"][0]["role"], "composer");
        assert_eq!(roles["items"][0]["artists"], 1);
        assert_eq!(roles["items"][0]["credits"], 1);
    });
}

#[test]
fn inspection_statistics_revision_covers_updated_country_buckets() {
    with_server(|address, fixture| {
        let path = sources::sources_path(&fixture.dir);
        let mut held = sources::Sources::default();
        let place = |held: &mut sources::Sources, artist: &str, area: &str| {
            held.set(sources::SourceRecord {
                key: text::normalize(artist),
                source: sources::MUSICBRAINZ.into(),
                source_id: None,
                fetched_at: 1,
                confidence: sources::Confidence::Identified,
                facts: sources::Facts::Artist(sources::ArtistFacts {
                    area: Some(area.into()),
                    ..Default::default()
                }),
            });
        };
        place(&mut held, "Écho", "France");
        place(&mut held, "Other", "United Kingdom");
        sources::save(&held, &path).unwrap();
        let first = json_response(address, "/api/v1/stats?limit=1");
        let cached_report = || {
            fixture
                .state
                .statistics
                .report
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .1
                .clone()
        };
        let report = cached_report();
        let second = json_response(address, "/api/v1/stats?limit=1&offset=1");
        assert!(Arc::ptr_eq(&report, &cached_report()));
        assert_eq!(first["catalog_revision"], second["catalog_revision"]);
        assert_eq!(first["by_country"]["items"][0]["label"], "France");
        assert_eq!(second["by_country"]["items"][0]["label"], "United Kingdom");
        place(&mut held, "Other", "Belgium");
        sources::save(&held, &path).unwrap();
        let changed = json_response(address, "/api/v1/stats?limit=1&offset=1");
        assert!(!Arc::ptr_eq(&report, &cached_report()));
        assert_eq!(first["scanned_at"], changed["scanned_at"]);
        assert_eq!(first["by_country"]["total"], changed["by_country"]["total"]);
        assert_eq!(changed["by_country"]["items"][0]["label"], "France");
        assert_ne!(first["catalog_revision"], changed["catalog_revision"]);
    });
}

#[cfg(unix)]
#[test]
fn inspection_statistics_reloads_equal_date_and_size_source_replacements() {
    with_server(|address, fixture| {
        let path = sources::sources_path(&fixture.dir);
        let mut held = sources::Sources::default();
        held.set(sources::SourceRecord {
            key: text::normalize("Écho"),
            source: sources::MUSICBRAINZ.into(),
            source_id: None,
            fetched_at: 1,
            confidence: sources::Confidence::Identified,
            facts: sources::Facts::Artist(sources::ArtistFacts {
                area: Some("France".into()),
                ..Default::default()
            }),
        });
        sources::save(&held, &path).unwrap();
        let first = json_response(address, "/api/v1/stats");
        assert_eq!(first["by_country"]["items"][0]["label"], "France");
        let previous = std::fs::metadata(&path).unwrap();
        let original = std::fs::read_to_string(&path).unwrap();
        let replacement = original.replace("France", "Poland");
        assert_ne!(replacement, original);
        let staging = fixture.dir.join("sources-replacement.json");
        let replace = |bytes: &[u8]| {
            let _writer = StoreLock::try_acquire(&fixture.dir).unwrap();
            std::fs::write(&staging, bytes).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&staging)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(previous.modified().unwrap()))
                .unwrap();
            assert_eq!(std::fs::metadata(&staging).unwrap().len(), previous.len());
            std::fs::rename(&staging, &path).unwrap();
            assert_eq!(
                crate::runtime::stamp(&path),
                Some((previous.modified().unwrap(), previous.len()))
            );
        };
        replace(replacement.as_bytes());
        let changed = json_response(address, "/api/v1/stats");
        assert_eq!(changed["by_country"]["items"][0]["label"], "Poland");
        assert_eq!(changed["scanned_at"], first["scanned_at"]);
        assert_ne!(changed["catalog_revision"], first["catalog_revision"]);
        assert_eq!(json_response(address, "/api/v1/stats"), changed);

        replace(&vec![b'!'; original.len()]);
        error_response(address, "/api/v1/stats", 500, "sources_unavailable");
        assert_eq!(std::fs::read(&path).unwrap(), vec![b'!'; original.len()]);
        replace(original.as_bytes());
        assert_eq!(json_response(address, "/api/v1/stats"), first);
    });
}

#[test]
fn inspection_search_preserves_core_ranking_and_separate_comment_provenance() {
    with_server(|address, fixture| {
        // Public inspection must not open this file, even if it cannot parse it.
        std::fs::write(
            fixture.dir.join("user.json"),
            "SECRET private notes, not JSON",
        )
        .unwrap();
        let names = json_response(address, "/api/v1/search?q=echo");
        let catalog = test_catalog();
        let expected = catalog.search("echo", usize::MAX);
        assert_eq!(names["total"], expected.len());
        for (found, expected) in names["items"].as_array().unwrap().iter().zip(expected) {
            assert_eq!(found["name"], expected.name);
            assert_eq!(found["kind"], expected.kind.as_str());
            assert_eq!(found["found_in"], "name");
            assert_eq!(
                found["reference"],
                reference(&catalog, expected.kind, expected.id).unwrap()
            );
        }
        let comments = json_response(address, "/api/v1/search?q=echo&comments=true");
        assert_eq!(
            comments["total"].as_u64().unwrap(),
            names["total"].as_u64().unwrap() + 1
        );
        let comment = comments["items"].as_array().unwrap().last().unwrap();
        assert_eq!(comment["found_in"], "comment");
        assert_eq!(comment["context"], "Echo vinyl rip");
        let page = json_response(
            address,
            "/api/v1/search?q=echo&comments=true&limit=1&offset=1",
        );
        assert_eq!(page["items"][0], comments["items"][1]);
        assert_eq!(page["total"], comments["total"]);
        assert_eq!(
            json_response(address, "/api/v1/search?q=SECRET")["total"],
            0
        );
    });
}

#[test]
fn movement_queries_are_public_catalog_data() {
    assert!(public_query("movement:Allegro").is_ok());
}

#[tokio::test]
async fn m2_query_audit_literal_hyphens_do_not_consume_negation_budget() {
    use tower::ServiceExt;
    let fixture = Fixture::new();
    let ids: Vec<_> = (0..8)
        .map(|index| format!("0000000{index}-1111-4111-8111-111111111111"))
        .collect();
    let files = ids
        .iter()
        .enumerate()
        .map(|(index, id)| {
            let mut tags = RawTags::default();
            for (key, value) in [
                ("artist", "Example Player"),
                ("album", "Example Album"),
                ("musicbrainz_recordingid", id.as_str()),
            ] {
                tags.insert(key, value);
            }
            tags.insert("title", format!("Track {index:02}"));
            ScannedFile {
                path: format!("/music/query/{index:02}.flac"),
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
    let catalog = aede_core::model::build(files, vec!["/music".into()], 1, &[]);
    store::save_catalog_only(&catalog, &store::catalog_path(&fixture.dir)).unwrap();
    *fixture.state.catalog.write().await = Some(catalog);
    let expression = ids
        .iter()
        .map(|id| format!("recording.mbid:={id}"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let quoted = ids
        .iter()
        .map(|id| format!("recording.mbid:=\"{id}\""))
        .collect::<Vec<_>>()
        .join(" OR ");
    assert_eq!(
        query::parse(&expression).unwrap(),
        query::parse(&quoted).unwrap()
    );
    assert!(public_query(&format!("{}title:Track", "-".repeat(MAX_QUERY_PARTS - 1))).is_ok());
    assert!(public_query(&format!("{}title:Track", "-".repeat(MAX_QUERY_PARTS))).is_err());
    let negations = format!("{}title:Track", "-".repeat(MAX_QUERY_PARTS));
    let quoted_negations = format!("\"{negations}\"");
    let literal = query::Query::Term(query::Term {
        field: query::Field::Anything,
        test: query::Test::Contains(negations.clone()),
    });
    assert_eq!(public_query(&quoted_negations).unwrap(), literal);
    assert_eq!(
        public_query(&format!("\"\"{quoted_negations}")).unwrap(),
        literal
    );
    assert!(public_query(&format!("\"{}\"title:Track", "-".repeat(MAX_QUERY_PARTS))).is_err());
    assert_eq!(
        public_query("\"\"title:Track").unwrap(),
        public_query("title:Track").unwrap()
    );
    for (count, allowed) in [(31, true), (32, false)] {
        assert_eq!(
            public_query(&format!(
                "{}title:Track{}",
                "(".repeat(count),
                ")".repeat(count)
            ))
            .is_ok(),
            allowed
        );
    }
    for (count, allowed) in [(MAX_QUERY_PARTS, true), (MAX_QUERY_PARTS + 1, false)] {
        for term in ["title:Track", "artist:O'Connor"] {
            assert_eq!(public_query(&vec![term; count].join(" ")).is_ok(), allowed);
        }
    }
    let app = routes().with_state(fixture.state.clone());
    let mut baseline = None;
    let mut failures = Vec::new();
    for (spelling, expression) in [("quoted", &quoted), ("unquoted", &expression)] {
        for method in ["GET", "HEAD"] {
            let uri = format!("/api/v1/query?q={}&offset=2&limit=3", encoded(expression));
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(uri)
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status();
            let body = axum::body::to_bytes(response.into_body(), 100_000)
                .await
                .unwrap();
            if status != StatusCode::OK {
                failures.push((
                    spelling,
                    method,
                    status,
                    String::from_utf8_lossy(&body).into_owned(),
                ));
                continue;
            }
            if method == "HEAD" {
                assert!(body.is_empty());
            } else {
                let page: serde_json::Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(page["total"], 8);
                assert_eq!(page["offset"], 2);
                assert_eq!(page["limit"], 3);
                assert_eq!(
                    page["items"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|row| row["title"].as_str().unwrap())
                        .collect::<Vec<_>>(),
                    ["Track 02", "Track 03", "Track 04"]
                );
                if let Some(baseline) = &baseline {
                    assert_eq!(
                        &page, baseline,
                        "quoting a literal identifier must not change its selection"
                    );
                } else {
                    baseline = Some(page);
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "literal identifier hyphens were rejected as query operators: {failures:?}"
    );
}

#[test]
fn inspection_query_uses_public_core_semantics_and_refuses_personal_fields() {
    with_server(|address, fixture| {
        std::fs::write(
            fixture.dir.join("user.json"),
            "SECRET private notes, not JSON",
        )
        .unwrap();
        let expression = "genre:jazz year:1990..2000 composer:writer";
        let selected = json_response(
            address,
            &format!("/api/v1/query?q={}&sort=title-", encoded(expression)),
        );
        assert_eq!(selected["total"], 1);
        assert_eq!(selected["items"][0]["title"], "Écho");
        let ranked = json_response(address, "/api/v1/query?q=title:echo&sort=title-&limit=1");
        assert_eq!(ranked["total"], 2);
        assert_eq!(ranked["items"][0]["title"], "Echoes");
        for private in [
            "note:SECRET",
            "-note",
            "album.rating:4",
            "artist.loved",
            "tag:rare",
            "played:0",
            "title:echo OR (NOT artist.note:x)",
            "lyrics:train",
        ] {
            error_response(
                address,
                &format!("/api/v1/query?q={}", encoded(private)),
                400,
                "invalid_query",
            );
        }
        for sort in ["rating", "played-", "wrong"] {
            error_response(
                address,
                &format!("/api/v1/query?q=title:echo&sort={sort}"),
                400,
                "invalid_query",
            );
        }
        error_response(
            address,
            "/api/v1/query?q=genre:unknown",
            400,
            "invalid_query",
        );
    });
}

#[test]
fn doctor_shares_the_data_lock_and_leaves_the_sqlite_graph_cold() {
    use crate::accounts_test_support::http;
    use crate::test_support::{start_server, test_runtime};
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let path = store::catalog_path(&fixture.dir);
    let mut stamp = runtime::storage_stamp(&path);
    {
        let _writer = StoreLock::try_acquire(&fixture.dir).unwrap();
        assert!(store::sqlite::migrate(&fixture.dir).unwrap());
    }
    runtime.block_on(runtime::refresh_catalog(
        &path,
        &fixture.state,
        &mut stamp,
        &mut None,
    ));
    assert!(fixture.state.catalog.blocking_read().is_none());
    let (address, server) = runtime.block_on(start_server(fixture.state.clone()));
    let route = "/api/v1/doctor?limit=1";
    {
        let _reader = StoreLock::try_read(&fixture.dir).unwrap();
        for method in ["GET", "HEAD"] {
            let (status, page, _) = http(address, method, route, None, "");
            assert_eq!(status, 200, "{method}: {page}");
        }
        assert!(fixture.state.catalog.blocking_read().is_none());
    }
    let _writer = StoreLock::try_acquire(&fixture.dir).unwrap();
    error_response(address, route, 409, "store_busy");
    assert!(fixture.state.catalog.blocking_read().is_none());
    server.abort();
}

#[test]
fn statistics_revisions_distinguish_supervised_projections_with_equal_counts() {
    use crate::accounts_test_support::{Fixture, http, login};
    use crate::parental_test_support::{policy, save_policy};
    use crate::test_support::{start_server, test_runtime};
    let runtime = test_runtime();
    let fixture = Fixture::new();
    let state = &fixture.0;
    let catalog = test_catalog();
    let tracks: Vec<_> = catalog
        .tracks
        .iter()
        .map(|track| {
            EntityRef::of(&catalog, EntityKind::Track, track.id)
                .unwrap()
                .to_token()
        })
        .collect();
    store::save_catalog_only(&catalog, &store::catalog_path(&state.data_dir)).unwrap();
    *state.catalog.blocking_write() = Some(catalog);
    let (address, server) = runtime.block_on(start_server(state.clone()));
    let admin = login(address, "operator");
    let alice = login(address, "alice");
    let bob = login(address, "bob");
    for (name, track) in [("alice", &tracks[0]), ("bob", &tracks[1])] {
        let mut rules = policy(vec![]);
        rules["blocked_tracks"] = serde_json::json!([track]);
        save_policy(address, &admin, name, rules);
    }
    let read = |token, offset| {
        let route = format!("/api/v1/stats?limit=1&offset={offset}");
        let (status, page, _) = http(address, "GET", &route, Some(token), "");
        assert_eq!(status, 200, "{page}");
        page
    };
    let first = read(&alice, 0);
    let second = read(&bob, 0);
    assert_eq!(first["scanned_at"], second["scanned_at"]);
    assert_eq!(first["tracks"], tracks.len() - 1);
    assert_eq!(first["tracks"], second["tracks"]);
    assert_eq!(first["by_country"], second["by_country"]);
    assert_ne!(first["catalog_revision"], second["catalog_revision"]);
    assert_eq!(
        first["catalog_revision"],
        read(&alice, 1)["catalog_revision"]
    );
    server.abort();
}

#[test]
fn inspection_doctor_reloads_conclusions_and_reports_source_errors_without_private_data() {
    with_server(|address, fixture| {
        std::fs::write(fixture.dir.join("user.json"), "private invalid document").unwrap();
        let first = json_response(address, "/api/v1/doctor?severity=warning&limit=1");
        assert_eq!(first["unverified_files"], 3);
        assert!(first["total"].as_u64().unwrap() >= 2);
        assert_eq!(first["items"].as_array().unwrap().len(), 1);
        assert_eq!(first["items"][0]["severity"], "warning");
        assert_eq!(first["summary"]["error"], 0);
        let mut current = test_catalog();
        current.files[0].integrity = Some(IntegrityRecord {
            verdict: aede_core::audit::integrity::Verdict::Damaged {
                detail: "bad checksum".into(),
            },
            method: "flac-frame-crc".into(),
            checked_at: 7,
        });
        let conclusions = aede_core::conclusions::Conclusions::from_catalog(&current);
        aede_core::conclusions::save(
            &conclusions,
            &aede_core::conclusions::conclusions_path(&fixture.dir),
        )
        .unwrap();
        let second = json_response(address, "/api/v1/doctor?severity=error");
        assert_eq!(second["unverified_files"], 2);
        assert!(
            second["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["type"] == "damaged_audio")
        );
        assert_eq!(second["summary"]["warning"], 0);
        let guard = StoreLock::acquire(&fixture.dir).unwrap();
        error_response(address, "/api/v1/doctor", 409, "store_busy");
        drop(guard);
        std::fs::write(
            sources::sources_path(&fixture.dir),
            "broken source document",
        )
        .unwrap();
        for path in [
            "/api/v1/doctor",
            "/api/v1/stats",
            "/api/v1/query?q=title:echo",
        ] {
            error_response(address, path, 500, "sources_unavailable");
        }
        assert!(
            json_response(address, "/api/v1/search?q=echo")["total"]
                .as_u64()
                .unwrap()
                > 0
        );
    });
}

#[test]
fn a_conclusions_only_restore_updates_track_details_without_restarting_the_server() {
    use aede_core::analysis::FileAnalysis;
    use aede_core::backup::{self, Backup, Part};
    use aede_core::conclusions::{self, Conclusions};
    use tower::ServiceExt;

    let fixture = Fixture::new();
    crate::test_support::test_runtime().block_on(async {
        let path = store::catalog_path(&fixture.dir);
        let mut catalog = store::load(&path).unwrap().unwrap();
        let file = &catalog.files[0];
        catalog.analyses.push(FileAnalysis {
            path: file.path.clone(),
            source: "flaccompagnon".into(),
            source_version: 1,
            size_bytes: file.size,
            modified_unix: file.mtime,
            result_at_ns: 100,
            summary: Some("before restore".into()),
            ..Default::default()
        });
        let conclusions_path = conclusions::conclusions_path(&fixture.dir);
        {
            let _guard = StoreLock::acquire(&fixture.dir).unwrap();
            conclusions::save(&Conclusions::from_catalog(&catalog), &conclusions_path).unwrap();
        }
        let mut known = None;
        let mut failure = None;
        refresh_catalog(&path, &fixture.state, &mut known, &mut failure).await;
        let catalog_bytes = std::fs::read(&path).unwrap();
        let catalog_stamp = stamp(&path);
        assert!(catalog_stamp.is_some());
        assert_eq!(known.map(|stamp| stamp.catalog), catalog_stamp);

        catalog.analyses[0].summary = Some("after restore".into());
        catalog.analyses[0].result_at_ns = 200;
        let archive = fixture.dir.join("conclusions-backup.json");
        backup::write(
            &Backup {
                physical_photos: aede_core::backup::Part::Empty,
                integrity: Default::default(),
                made_at: 1,
                made_by: "regression-test".into(),
                catalog: Part::Empty,
                conclusions: Part::Held(Conclusions::from_catalog(&catalog)),
                user: Part::Empty,
                sources: Part::Empty,
                accounts: Part::Empty,
                parental: Part::Empty,
            },
            &archive,
        )
        .unwrap();
        let held = backup::read(&archive).unwrap();
        assert!(matches!(held.catalog, Part::Empty));

        let address: SocketAddr = "127.0.0.1:31000".parse().unwrap();
        let app = router(fixture.state.clone(), address);
        let reference = EntityRef::of(&catalog, EntityKind::Track, catalog.tracks[0].id)
            .unwrap()
            .to_token();
        let uri = format!("/api/v1/entities?ref={}", encoded(&reference));
        let mut observed = Vec::new();
        for restoring in [false, true] {
            if restoring {
                let _guard = StoreLock::acquire(&fixture.dir).unwrap();
                // Apply the same independent publication as CLI restore;
                // the archive contains no catalog to replace.
                conclusions::save(held.conclusions.held().unwrap(), &conclusions_path).unwrap();
            }
            refresh_catalog(&path, &fixture.state, &mut known, &mut failure).await;
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(&uri)
                        .header(header::HOST, address.to_string())
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body = to_bytes(response.into_body(), 100_000).await.unwrap();
            observed.push(serde_json::from_slice::<serde_json::Value>(&body).unwrap());
        }
        assert_eq!(std::fs::read(&path).unwrap(), catalog_bytes);
        assert_eq!(stamp(&path), catalog_stamp);
        assert_eq!(
            store::load(&path).unwrap().unwrap().analyses[0]
                .summary
                .as_deref(),
            Some("after restore"),
            "the restored conclusion is present on disk"
        );
        assert_eq!(observed[0]["analyses"][0]["summary"], "before restore");
        assert_eq!(
            observed[1]["analyses"][0]["summary"], "after restore",
            "the same running API must expose the restored conclusion: {}",
            observed[1]
        );
    });
}

#[test]
fn inspection_accepts_literal_symbol_searches_and_quoted_symbol_queries() {
    with_server(|address, _| {
        let query = json_response(address, "/api/v1/query?q=%22%3F%22");
        assert!(query["items"].is_array());
        let search = json_response(address, "/api/v1/search?q=%3F&comments=true");
        assert!(search["items"].is_array());
        error_response(address, "/api/v1/query?q=%20%20", 400, "invalid_query");
    });
}

#[test]
fn inspection_routes_reject_unknown_duplicate_and_unsupported_parameters() {
    with_server(|address, _| {
        for path in [
            "/api/v1/search",
            "/api/v1/search?q=",
            "/api/v1/search?q=echo&q=other",
            "/api/v1/search?q=echo&notes=true",
            "/api/v1/search?q=echo&lyrics=true",
            "/api/v1/search?q=echo&comments=yes",
            "/api/v1/search?q=echo&sort=name",
            "/api/v1/query?q=title:echo&comments=true",
            "/api/v1/doctor?severity=severe",
            "/api/v1/stats?q=echo",
            "/api/v1/roots?remove=true",
            "/api/v1/roles?sort=name",
        ] {
            error_response(address, path, 400, "invalid_query");
        }
        for path in [
            "/api/v1/search?q=echo&limit=0",
            "/api/v1/stats?offset=-1",
            "/api/v1/roots?limit=201",
        ] {
            error_response(address, path, 400, "invalid_pagination");
        }
        error_response(
            address,
            &format!("/api/v1/search?q={}", "a".repeat(MAX_TEXT_BYTES + 1)),
            400,
            "invalid_query",
        );
        error_response(
            address,
            &format!(
                "/api/v1/query?q={}title:echo",
                "-".repeat(MAX_QUERY_PARTS + 1)
            ),
            400,
            "invalid_query",
        );
    });
}

#[test]
fn inspection_get_and_head_refuse_filters_sent_in_the_body() {
    use crate::accounts_test_support::http;

    with_server(|address, _| {
        for path in [
            "/api/v1/doctor",
            "/api/v1/stats",
            "/api/v1/roots",
            "/api/v1/roles",
            "/api/v1/search?q=echo",
            "/api/v1/query?q=title:echo",
            "/api/v1/countries",
            "/api/v1/years",
        ] {
            for method in ["GET", "HEAD"] {
                let (status, reply, _) = http(address, method, path, None, r#"{"limit":1}"#);
                assert_eq!(status, 400, "{method} {path}: {reply}");
                if method == "GET" {
                    assert_eq!(reply["error"]["code"], "invalid_body");
                }
            }
        }
    });
}

#[test]
fn inspection_worker_capacity_is_rejected_without_starting_extra_work() {
    with_server(|address, fixture| {
        let permits = fixture.state.inspection_slots.try_acquire_many(2).unwrap();
        error_response(address, "/api/v1/search?q=echo", 429, "inspection_busy");
        drop(permits);
        assert!(
            json_response(address, "/api/v1/search?q=echo")["total"]
                .as_u64()
                .unwrap()
                > 0
        );
    });
}

#[test]
fn inspection_countries_keep_source_iso_codes_and_derived_initials_distinct() {
    with_server(|address, fixture| {
        let empty = json_response(address, "/api/v1/countries");
        assert_eq!(empty["total"], 0);
        assert_eq!(empty["coverage"]["artists_asked"], 0);
        assert_eq!(empty["coverage"]["artists_with_area"], 0);
        assert_eq!(
            empty["coverage"]["artists_without_area"],
            empty["coverage"]["artists_total"]
        );
        let catalog = test_catalog();
        let mut held = sources::Sources::default();
        for (name, area, code) in [
            ("Écho", Some("United Kingdom"), Some("GB")),
            ("Other", Some("County Antrim"), None),
            ("Writer", None, None),
        ] {
            let artist = catalog
                .artists
                .iter()
                .find(|artist| artist.name == name)
                .unwrap();
            held.set(sources::SourceRecord {
                key: EntityRef::of(&catalog, EntityKind::Artist, artist.id)
                    .unwrap()
                    .key,
                source: sources::MUSICBRAINZ.into(),
                source_id: None,
                fetched_at: 1,
                confidence: sources::Confidence::Identified,
                facts: sources::Facts::Artist(sources::ArtistFacts {
                    area: area.map(str::to_string),
                    country_code: code.map(str::to_string),
                    ..Default::default()
                }),
            });
        }
        // Diagnosis must use the same external evidence as the CLI, rather
        // than reporting only the missing tags from the local catalog.
        held.set(sources::SourceRecord {
            key: EntityRef::of(&catalog, EntityKind::Release, 0).unwrap().key,
            source: sources::MUSICBRAINZ.into(),
            source_id: None,
            fetched_at: 1,
            confidence: sources::Confidence::Identified,
            facts: sources::Facts::Release(sources::ReleaseFacts {
                first_released: Some("1990".into()),
                ..Default::default()
            }),
        });
        sources::save(&held, &sources::sources_path(&fixture.dir)).unwrap();
        let page = json_response(address, "/api/v1/countries?limit=1");
        assert_eq!(page["total"], 2);
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        assert_eq!(page["items"][0]["name"], "County Antrim");
        assert!(page["items"][0]["iso_code"].is_null());
        assert_eq!(page["items"][0]["derived_initials"], "ca");
        assert_eq!(page["coverage"]["artists_asked"], 3);
        assert_eq!(page["coverage"]["artists_with_area"], 2);
        assert_eq!(page["coverage"]["artists_without_area"], 1);
        assert_eq!(page["coverage"]["places_without_iso_code"], 1);
        let uk = json_response(address, "/api/v1/countries?q=UK");
        assert_eq!(uk["matched_by"], "exact");
        assert_eq!(uk["items"][0]["iso_code"], "gb");
        assert_eq!(uk["items"][0]["derived_initials"], "uk");
        assert_eq!(uk["items"][0]["tracks"], 1);
        assert_eq!(uk["items"][0]["bytes"], 42);
        assert_eq!(
            json_response(address, "/api/v1/countries?q=kingdom")["matched_by"],
            "partial"
        );
        error_response(
            address,
            "/api/v1/countries?q=Atlantis",
            400,
            "invalid_query",
        );
        let diagnosis = json_response(address, "/api/v1/doctor?limit=200");
        assert!(
            diagnosis["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["type"] == "source_disagrees")
        );
        std::fs::write(sources::sources_path(&fixture.dir), "broken").unwrap();
        error_response(address, "/api/v1/countries", 500, "sources_unavailable");
    });
}

#[test]
fn inspection_years_order_and_coverage_distinguish_undated_and_orphaned_tracks() {
    with_server(|address, _| {
        let first = json_response(address, "/api/v1/years?limit=1");
        assert_eq!(first["total"], 2);
        assert_eq!(first["items"][0]["year"], 2000);
        assert_eq!(first["items"][0]["albums"], 1);
        assert_eq!(first["items"][0]["duration_ms"], 1000);
        assert_eq!(first["albums_without_year"], 0);
        assert_eq!(first["tracks_without_dated_album"], 1);
        let second = json_response(address, "/api/v1/years?limit=1&offset=1");
        assert_eq!(second["items"][0]["year"], 2001);
        for path in [
            "/api/v1/years?sort=year",
            "/api/v1/years?q=2000",
            "/api/v1/countries?sort=name",
        ] {
            error_response(address, path, 400, "invalid_query");
        }
    });
    let mut catalog = test_catalog();
    catalog.releases[0].year = None;
    let years = year_rows(
        &catalog,
        Window {
            offset: 0,
            limit: 50,
        },
    );
    assert_eq!(years.albums_without_year, 1);
    assert_eq!(years.tracks_without_dated_album, 2);
}

#[test]
fn a_legacy_zero_year_is_unknown_in_year_and_decade_reports() {
    let mut catalog = test_catalog();
    catalog
        .releases
        .iter_mut()
        .find(|release| release.year == Some(2000))
        .unwrap()
        .year = Some(0);
    let years = year_rows(
        &catalog,
        Window {
            offset: 0,
            limit: 50,
        },
    );
    assert_eq!(years.albums_total, 2);
    assert_eq!(years.albums_without_year, 1);
    assert_eq!(years.tracks_without_dated_album, 2);
    assert_eq!(years.page.items.len(), 1);
    assert_eq!(years.page.items[0].year, 2001);

    let decades = stats::compute(&catalog).by_decade;
    assert_eq!(
        decades
            .iter()
            .map(|row| row.label.as_str())
            .collect::<Vec<_>>(),
        ["2000", "No year"]
    );
    assert_eq!(decades[1].count, 1);
    assert_eq!(decades[1].bytes, 42);
}

#[test]
fn inspection_diagnostic_file_previews_are_explicitly_bounded() {
    let mut catalog = test_catalog();
    let first = catalog.files[0].clone();
    // An identical fingerprint groups copies even when their names differ.
    let fingerprint = aede_core::fingerprint::Fingerprint {
        data: "same".into(),
        seconds: 1,
    };
    for number in 0..ISSUE_FILE_PREVIEW + 2 {
        let mut file = first.clone();
        file.id = catalog.files.len() as Id;
        file.path = format!("/copies/{number}.flac");
        file.fingerprint = Some(fingerprint.clone());
        catalog.files.push(file);
    }
    let found = diagnosis(
        &catalog,
        &sources::Sources::default(),
        None,
        Window {
            offset: 0,
            limit: 200,
        },
    );
    let same = found
        .page
        .items
        .iter()
        .find(|item| item.kind == "same_audio")
        .unwrap();
    assert_eq!(same.files.len(), ISSUE_FILE_PREVIEW);
    assert_eq!(same.file_count, ISSUE_FILE_PREVIEW + 2);
    assert!(same.files_truncated);
}
