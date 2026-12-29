use super::*;
use crate::sources::{ArtistFacts, Confidence, Facts, MUSICBRAINZ, Membership, Side, SourceRecord};
use crate::{
    model::{self, ScannedFile},
    tags::RawTags,
    user::UserData,
};

fn library() -> Catalog {
    let rows = [
        ("North", "First", "Rock; Post Rock"),
        ("East", "Other", "Post Rock"),
        ("South", "Night", "Rock"),
        ("West", "Sun", "Post Rock"),
        ("East", "New", "Post Rock"),
    ];
    with_albums(&rows)
}

fn with_albums(rows: &[(&str, &str, &str)]) -> Catalog {
    let files = rows
        .iter()
        .enumerate()
        .map(|(index, (artist, album, genre))| {
            let mut tags = RawTags::default();
            for (k, v) in [
                ("artist", *artist),
                ("album", *album),
                ("title", *album),
                ("genre", *genre),
            ] {
                tags.insert(k, v)
            }
            if *album == "First" || *album == "Other" {
                tags.insert("producer", "A Producer");
            }
            ScannedFile {
                path: format!("/library/{album}/{index:02}.flac"),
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
    model::build(files, vec!["/library".into()], 1, &[])
}

#[test]
fn discovery_does_not_restore_hidden_genres_from_the_album_summary() {
    let c = with_albums(&[
        ("North", "A", "Folk"),
        ("East", "B", "Folk"),
        ("East", "B", "Jazz"),
    ]);
    let mut data = UserData::default();
    let rows = read(&c, &Sources::default(), &data);
    let album = c.release(rows.similar[0].release_id).unwrap();
    assert_eq!(album.track_ids.len(), 2);
    let track = EntityRef::of(&c, EntityKind::Track, album.track_ids[0]).unwrap();
    data.entry("alice", &track, 1).album_hidden = true;
    assert!(read(&c, &Sources::default(), &data).similar.is_empty());
}

#[test]
fn discovery_respects_explicit_manual_credits_bound_to_a_local_artist() {
    let c = library();
    let mut sources = Sources::default();
    let album = c.releases.iter().find(|r| r.title == "Sun").unwrap();
    let edition = EntityRef::of(&c, EntityKind::Release, album.id).unwrap();
    crate::credit_edit::add(
        &c,
        &mut sources,
        &edition.to_token(),
        "A Producer",
        "",
        "producer",
        None,
    )
    .unwrap();
    let rows = read(&c, &sources, &UserData::default());
    assert!(
        rows.linked
            .iter()
            .any(|r| r.name == "West" && r.reasons[0].kind == "producer")
    );
}

#[test]
fn discovery_preserves_artists_with_literal_only_names() {
    let c = with_albums(&[("North", "First", "Folk"), ("!!!", "Dance", "Folk")]);
    let rows = read(&c, &Sources::default(), &UserData::default());
    assert_eq!(
        rows.similar.first().map(|row| row.name.as_str()),
        Some("!!!")
    );
}

fn artist(c: &Catalog, name: &str) -> Id {
    c.artists.iter().find(|a| a.name == name).unwrap().id
}
fn read(c: &Catalog, s: &Sources, data: &UserData) -> Discovery {
    discover(
        c,
        s,
        &AlbumSelection::new(data, "alice"),
        artist(c, "North"),
        Path::new("/no-audio-cache"),
        8,
    )
}

#[test]
fn discovery_prefers_the_credited_album_and_applies_private_omissions_before_ranking() {
    let c = library();
    let mut data = UserData::default();
    let rows = read(&c, &Sources::default(), &data);
    assert_eq!(rows.linked.len(), 1);
    let card = &rows.linked[0];
    assert_eq!(card.name, "East");
    assert_eq!(card.title, "Other");
    assert_eq!(card.reasons[0].kind, "producer");
    assert_eq!(card.album_count, 2);
    assert!(
        rows.similar
            .iter()
            .all(|row| row.name != "East" && row.name != "North")
    );
    let track = c.releases[card.release_id as usize].track_ids[0];
    let reference = EntityRef::of(&c, EntityKind::Track, track).unwrap();
    data.entry("bob", &reference, 1).album_hidden = true;
    assert_eq!(read(&c, &Sources::default(), &data).linked.len(), 1);
    data.entry("alice", &reference, 1).album_hidden = true;
    let visible = read(&c, &Sources::default(), &data);
    assert!(visible.linked.is_empty());
    assert!(
        visible
            .similar
            .iter()
            .any(|r| r.name == "East" && r.album_count == 1 && r.title == "New")
    );
}

#[test]
fn discovery_links_shared_external_people_by_identity_and_deduplicates_roles() {
    let mut c = library();
    let mut s = Sources::default();
    for (name, person) in [
        ("North", "abcdef01"),
        ("West", "ABCDEF01"),
        ("South", "abcdef02"),
    ] {
        let id = artist(&c, name);
        let mbid = format!("{id:08x}-1111-4111-8111-111111111111");
        c.artists[id as usize].mbid = Some(mbid.clone());
        let member = Membership {
            mbid: format!("{person}-1111-4111-8111-111111111111"),
            name: "Sam".into(),
            kind: "member of band".into(),
            side: Side::Player,
            credited_as: None,
            began: None,
            ended: None,
            over: None,
            attributes: vec![],
            relation_id: None,
            role_id: None,
            direction: None,
        };
        s.set(SourceRecord {
            key: c.artists[id as usize].key.clone(),
            source: MUSICBRAINZ.into(),
            source_id: Some(mbid),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                members: vec![member.clone(), member],
                ..Default::default()
            }),
        });
    }
    let rows = read(&c, &s, &UserData::default());
    let card = &rows.linked[0];
    assert_eq!(card.name, "West");
    assert_eq!(card.reasons.len(), 1);
    assert_eq!(card.reasons[0].detail, "Sam");
    assert!(!rows.linked.iter().any(|r| r.name == "South"));
    assert!(!rows.similar.iter().any(|r| r.name == "West"));
}

#[test]
fn discovery_favours_specific_genres_and_does_not_invent_links_from_dates() {
    let mut c = library();
    let s = Sources::default();
    let data = UserData::default();
    assert_eq!(read(&c, &s, &data).similar[0].name, "West");
    c.genre_links.clear();
    for r in &mut c.releases {
        r.year = Some(2001);
    }
    assert!(read(&c, &s, &data).similar.is_empty());
    assert!(
        discover(
            &c,
            &s,
            &AlbumSelection::new(&data, "alice"),
            artist(&c, "North"),
            Path::new("."),
            0
        )
        .linked
        .is_empty()
    );
}

#[test]
fn discovery_ignores_placeholder_contributors_and_repeated_explanations() {
    let mut c = library();
    let id = artist(&c, "A Producer");
    c.artists[id as usize].name = "[Not Applicable]".into();
    assert!(
        read(&c, &Sources::default(), &UserData::default())
            .linked
            .is_empty()
    );
    let mut rank = Rank::default();
    rank.reason("performer", "Alex", 4.);
    rank.reason("performer", "ALEX", 4.);
    assert_eq!(rank.reasons.len(), 1);
    assert_eq!(rank.score, 4.);
}

#[test]
fn discovery_prefers_an_album_over_a_newer_single_when_no_credit_selects_the_edition() {
    let mut c = library();
    for r in &mut c.releases {
        let kind = if r.title == "New" { "single" } else { "album" };
        r.year = Some(if r.title == "New" { 2024 } else { 2001 });
        let file = c.tracks[r.track_ids[0] as usize].file_id;
        c.files[file as usize]
            .tags
            .insert("releasetype".into(), vec![kind.into()]);
    }
    let data = UserData::default();
    let rows = discover(
        &c,
        &Sources::default(),
        &AlbumSelection::new(&data, "alice"),
        artist(&c, "West"),
        Path::new("/no-audio-cache"),
        8,
    );
    assert_eq!(
        rows.similar
            .iter()
            .find(|r| r.name == "East")
            .unwrap()
            .title,
        "Other"
    );
}

#[test]
fn discovery_sound_needs_two_current_sources_with_a_reliable_pulse() {
    use crate::audio_features::{self, InputIdentity, Record};
    use crate::user::PlaybackSource;
    let root = std::env::temp_dir().join(format!("aede-discovery-sound-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let mut c = library();
    let mut profile = Profile::default();
    profile.albums.insert(0, vec![0, 1]);
    let mut extractor = aede_moods::Extractor::new(1).unwrap();
    extractor.push(&vec![0.; 4096], || Ok(())).unwrap();
    let mut features = extractor.finish().unwrap();
    features.centroid_hz.mean = 1200.;
    features.rolloff_hz.mean = 2400.;
    features.tempo_bpm = Some(120.);
    features.periodicity = Some(0.9);
    for id in 0..2 {
        let file = &mut c.files[c.tracks[id].file_id as usize];
        let path = root.join(format!("{id}.flac"));
        std::fs::write(&path, [0u8]).unwrap();
        let stamp = PlaybackSource::from_metadata(&path.metadata().unwrap()).unwrap();
        file.path = path.to_string_lossy().into_owned();
        file.size = stamp.size;
        file.mtime = stamp.mtime;
        let nanos = stamp.mtime_ns.unwrap();
        c.file_mtime_subseconds.insert(file.path.clone(), nanos);
        let input = InputIdentity {
            path: file.path.clone(),
            size: file.size,
            modified: file.mtime,
            nanos,
        };
        audio_features::save(
            &root,
            &Record {
                input,
                features: features.clone(),
            },
        )
        .unwrap();
    }
    let sample = sound::sample(&c, &profile, &root).unwrap();
    assert!(sample.near(&sample));
    std::fs::write(root.join("1.flac"), [0u8, 1]).unwrap();
    assert!(sound::sample(&c, &profile, &root).is_none());
    std::fs::remove_dir_all(root).unwrap();
}
