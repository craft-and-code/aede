//! HTTP compatibility matrices over the existing owner-private catalogue projection.

use super::*;
use crate::accounts_test_support::Fixture;
use crate::subsonic::test_support::{json_request, key, request};

const AT: u64 = 1_700_000_000;

fn album_fixture() -> (Fixture, Catalog) {
    let fixture = Fixture::new();
    let music = fixture.0.data_dir.join("music");
    let mut files = Vec::new();
    for (album, count) in [("Alpha", 2), ("Bravo", 1), ("Charlie", 1), ("Legacy", 1)] {
        for part in 0..count {
            let mut tags = aede_core::tags::RawTags::default();
            tags.insert("artist", "Example Ensemble");
            tags.insert("albumartist", "Example Ensemble");
            tags.insert("album", album);
            tags.insert("title", format!("{album} part {part}"));
            tags.insert("tracknumber", (part + 1).to_string());
            files.push(aede_core::model::ScannedFile {
                path: music
                    .join(album)
                    .join(format!("{part}.flac"))
                    .to_str()
                    .unwrap()
                    .into(),
                size: 42,
                mtime: 0,
                tags,
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            });
        }
    }
    let mut catalog =
        aede_core::model::build(files, vec![music.to_str().unwrap().into()], AT + 1000, &[]);
    for album in &catalog.releases {
        for (part, &id) in album.track_ids.iter().enumerate() {
            let added = match album.title.as_str() {
                "Alpha" => Some(AT + 100 + part as u64 * 20),
                "Bravo" | "Charlie" => Some(AT + 300),
                _ => None,
            };
            if let Some(added) = added {
                let path = catalog
                    .file(catalog.track(id).unwrap().file_id)
                    .unwrap()
                    .path
                    .clone();
                catalog.file_added_at.insert(path, added);
            }
        }
    }
    let path = store::catalog_path(&fixture.0.data_dir);
    store::save_catalog_only(&catalog, &path).unwrap();
    let loaded = store::load(&path).unwrap().unwrap();
    assert_eq!(loaded.releases.len(), 4);
    assert_eq!(loaded.tracks.len(), 5);
    assert_eq!(
        loaded.release_added_at(release(&loaded, "Alpha").id),
        Some(AT + 100)
    );
    assert_eq!(loaded.release_added_at(release(&loaded, "Legacy").id), None);
    *fixture.0.catalog.blocking_write() = Some(loaded.clone());
    (fixture, loaded)
}

fn release<'a>(catalog: &'a Catalog, title: &str) -> &'a aede_core::model::Release {
    catalog
        .releases
        .iter()
        .find(|row| row.title == title)
        .unwrap()
}

fn album_reference(catalog: &Catalog, title: &str) -> EntityRef {
    EntityRef::of(catalog, EntityKind::Release, release(catalog, title).id).unwrap()
}

fn add_count(
    data: &mut UserData,
    catalog: &Catalog,
    owner: &str,
    album: &str,
    part: usize,
    count: u32,
    at: u64,
) {
    data.counts.push(user::PlayCount {
        owner: owner.into(),
        track: EntityRef::of(
            catalog,
            EntityKind::Track,
            release(catalog, album).track_ids[part],
        )
        .unwrap(),
        count,
        last_played: AT + at,
        ..Default::default()
    });
}

fn snapshot(fixture: &Fixture) -> Vec<Vec<u8>> {
    [
        user::user_path(&fixture.0.data_dir),
        store::catalog_path(&fixture.0.data_dir),
    ]
    .iter()
    .map(|path| std::fs::read(path).unwrap())
    .collect()
}

fn albums(body: &Value) -> Option<Vec<String>> {
    body["subsonic-response"]["albumList2"]["album"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|row| row["name"].as_str().unwrap().into())
                .collect()
        })
}

#[test]
fn m25_audit_album_lists_rank_owner_evidence_before_pages_without_rewriting_stores() {
    let runtime = crate::test_support::test_runtime();
    let (fixture, catalog) = album_fixture();
    let accounts = fixture.accounts();
    let alice = accounts.find("alice").unwrap().id.clone();
    let bob = accounts.find("bob").unwrap().id.clone();
    let mut data = UserData::default();
    for (owner, title, rating, loved, at) in [
        (&alice, "Alpha", 2, true, 200),
        (&alice, "Bravo", 5, true, 300),
        (&alice, "Charlie", 5, false, 300),
        (&bob, "Legacy", 5, true, 400),
        (&bob, "Alpha", 4, false, 500),
    ] {
        let annotation = data.entry(owner, &album_reference(&catalog, title), AT + at);
        annotation.rating = Some(rating);
        annotation.loved = loved;
    }
    for (owner, title, part, count, at) in [
        (&alice, "Alpha", 0, 20, 90),
        (&alice, "Alpha", 1, 20, 100),
        (&alice, "Bravo", 0, 30, 400),
        (&alice, "Charlie", 0, 40, 400),
        (&bob, "Bravo", 0, 90, 900),
        (&bob, "Alpha", 0, 1, 1000),
    ] {
        add_count(&mut data, &catalog, owner, title, part, count, at);
    }
    // Recent logs may have been truncated completely; all-time counters remain authoritative.
    assert!(data.plays.is_empty() && data.scrobbles.is_empty());
    user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
    let keys = [
        key(&fixture, "alice"),
        key(&fixture, "bob"),
        key(&fixture, "auditor"),
    ];
    let before = snapshot(&fixture);
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let mut failures = Vec::new();
    for (kind, expected) in [
        (
            "newest",
            [
                vec!["Bravo", "Charlie", "Alpha", "Legacy"],
                vec!["Bravo", "Charlie", "Alpha", "Legacy"],
                vec!["Bravo", "Charlie", "Alpha", "Legacy"],
            ],
        ),
        (
            "highest",
            [
                vec!["Bravo", "Charlie", "Alpha"],
                vec!["Legacy", "Alpha"],
                vec![],
            ],
        ),
        ("starred", [vec!["Bravo", "Alpha"], vec!["Legacy"], vec![]]),
        (
            "frequent",
            [
                vec!["Alpha", "Charlie", "Bravo"],
                vec!["Bravo", "Alpha"],
                vec![],
            ],
        ),
        (
            "recent",
            [
                vec!["Bravo", "Charlie", "Alpha"],
                vec!["Alpha", "Bravo"],
                vec![],
            ],
        ),
    ] {
        for (owner, token) in keys.iter().enumerate() {
            for (offset, size) in [(0, 500), (1, 1), (20, 1), (0, 0)] {
                let body = json_request(
                    address,
                    &format!(
                        "/rest/getAlbumList2.view?apiKey={token}&v=1.16.1&c=matrix&f=json&type={kind}&offset={offset}&size={size}&musicFolderId=1"
                    ),
                );
                let wanted: Vec<String> = expected[owner]
                    .iter()
                    .skip(offset)
                    .take(size)
                    .map(|name| (*name).into())
                    .collect();
                if albums(&body).as_ref() != Some(&wanted) {
                    failures.push(format!("{kind}/owner{owner}/offset{offset}/size{size}: expected {wanted:?}, got {body}"));
                }
            }
        }
    }
    assert_eq!(
        snapshot(&fixture),
        before,
        "read-only lists must retain both stores byte for byte"
    );
    server.abort();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m25_audit_album_lists_preserve_canonical_and_first_record_annotation_precedence() {
    let runtime = crate::test_support::test_runtime();
    let (fixture, catalog) = album_fixture();
    let token = key(&fixture, "alice");
    let owner = fixture.accounts().find("alice").unwrap().id.clone();
    let canonical = album_reference(&catalog, "Alpha");
    let alias = EntityRef::new(EntityKind::Release, format!("{}/CD1", canonical.key));
    assert_eq!(alias.resolve(&catalog), canonical.resolve(&catalog));
    let opaque = opaque_id(&catalog, EntityKind::Release, release(&catalog, "Alpha").id).unwrap();
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let mut failures = Vec::new();
    for (alias_first, duplicate, loved) in [
        (false, false, false),
        (true, false, false),
        (true, false, true),
        (false, true, false),
        (false, true, true),
    ] {
        let canonical_row = Annotation {
            owner: owner.clone(),
            target: canonical.clone(),
            rating: Some(4),
            loved,
            created_at: AT,
            updated_at: AT + 10,
            ..Default::default()
        };
        let retained = Annotation {
            owner: owner.clone(),
            target: if duplicate {
                canonical.clone()
            } else {
                alias.clone()
            },
            rating: Some(5),
            loved: true,
            note: Some("Retained conflicting evidence".into()),
            created_at: AT,
            updated_at: AT + 20,
            ..Default::default()
        };
        let data = UserData {
            annotations: if alias_first {
                vec![retained, canonical_row]
            } else {
                vec![canonical_row, retained]
            },
            ..Default::default()
        };
        user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
        let before = snapshot(&fixture);
        for kind in ["highest", "starred"] {
            let body = json_request(
                address,
                &format!("/rest/getAlbumList2?apiKey={token}&v=1.16.1&c=matrix&f=json&type={kind}"),
            );
            let rows = body["subsonic-response"]["albumList2"]["album"].as_array();
            let expected = if kind == "highest" || loved { 1 } else { 0 };
            if rows.is_none_or(|rows| {
                rows.len() != expected
                    || rows.iter().any(|row| {
                        row["id"] != opaque
                            || row["userRating"] != 4
                            || row["starred"].is_string() != loved
                    })
            }) {
                failures.push(format!(
                    "{kind}/alias_first={alias_first}/duplicate={duplicate}/loved={loved}: {body}"
                ));
            }
        }
        assert_eq!(snapshot(&fixture), before);
    }
    server.abort();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn m25_audit_legacy_starred_uses_child_shapes_and_keeps_owner_read_access() {
    let runtime = crate::test_support::test_runtime();
    let (fixture, catalog) = album_fixture();
    let accounts = fixture.accounts();
    let alice = accounts.find("alice").unwrap().id.clone();
    let auditor = accounts.find("auditor").unwrap().id.clone();
    let album = album_reference(&catalog, "Alpha");
    let artist = EntityRef::of(&catalog, EntityKind::Artist, 0).unwrap();
    let track_id = release(&catalog, "Alpha").track_ids[0];
    let track = EntityRef::of(&catalog, EntityKind::Track, track_id).unwrap();
    let album_id = opaque_id(&catalog, EntityKind::Release, release(&catalog, "Alpha").id).unwrap();
    let artist_id = opaque_id(&catalog, EntityKind::Artist, 0).unwrap();
    let song_id = opaque_id(&catalog, EntityKind::Track, track_id).unwrap();
    let mut data = UserData::default();
    for reference in [&album, &artist, &track] {
        data.entry(&alice, reference, AT + 10).loved = true;
    }
    data.entry(&auditor, &album, AT + 20).loved = true;
    user::save(&data, &user::user_path(&fixture.0.data_dir)).unwrap();
    let keys = [
        key(&fixture, "alice"),
        key(&fixture, "bob"),
        key(&fixture, "auditor"),
    ];
    let before = snapshot(&fixture);
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let mut failures = Vec::new();
    for (owner, token) in keys.iter().enumerate() {
        let body = json_request(
            address,
            &format!(
                "/rest/getStarred.view?apiKey={token}&v=1.16.1&c=submariner&f=json&musicFolderId=1"
            ),
        );
        let legacy = &body["subsonic-response"]["starred"];
        let expected = if owner == 1 {
            [0, 0, 0]
        } else if owner == 2 {
            [0, 1, 0]
        } else {
            [1, 1, 1]
        };
        let counts = ["artist", "album", "song"].map(|kind| legacy[kind].as_array().map(Vec::len));
        if counts != expected.map(Some) {
            failures.push(format!(
                "legacy owner{owner} expected {expected:?}, got {body}"
            ));
            continue;
        }
        if owner != 1 {
            let row = &legacy["album"][0];
            assert_eq!(row["id"], album_id);
            assert_eq!(row["title"], "Alpha");
            assert_eq!(row["isDir"], true);
            assert_eq!(row["parent"], artist_id);
        }
        if owner == 0 {
            assert_eq!(legacy["artist"][0]["id"], artist_id);
            assert_eq!(legacy["song"][0]["id"], song_id);
            assert_eq!(legacy["song"][0]["isDir"], false);
            assert_eq!(legacy["song"][0]["parent"], album_id);
        }
    }
    let form = format!("apiKey={}&v=1.16.1&c=submariner&musicFolderId=1", keys[0]);
    let (status, headers, body) = request(
        address,
        "POST",
        "/rest/getStarred.view",
        "Content-Type: application/x-www-form-urlencoded\r\n",
        &form,
    );
    assert_eq!(status, 200);
    assert!(
        headers
            .to_ascii_lowercase()
            .contains("cache-control: no-store")
    );
    let xml = String::from_utf8(body).unwrap();
    if !xml.contains("status=\"ok\"")
        || !xml.contains("<starred>")
        || !xml.contains("isDir=\"true\"")
        || !xml.contains("title=\"Alpha\"")
        || !xml.contains(&format!("parent=\"{artist_id}\""))
    {
        failures.push(format!("legacy XML Child response: {xml}"));
    }
    let (status, _, body) = request(address, "HEAD", &format!("/rest/getStarred?{form}"), "", "");
    assert_eq!(status, 405);
    assert!(body.is_empty());
    assert_eq!(
        snapshot(&fixture),
        before,
        "legacy favourites are read-only for every role and format"
    );
    server.abort();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
