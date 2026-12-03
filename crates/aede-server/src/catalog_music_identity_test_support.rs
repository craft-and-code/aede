//! Shared catalogue/source evidence for read-only identity projection regressions.
use super::*;
use aede_core::model::builder::{ScannedFile, build};
use aede_core::sources::{
    ArtistFacts, CreditLink, Membership, ReleaseFacts, SourceRecord, TrackFacts, WorkLink,
};
use aede_core::tags::RawTags;

pub(super) const PERSON: &str = "abcdefab-cdef-4abc-8def-abcdefabcdef";
pub(super) const WORK: &str = "fedcba98-7654-4321-8abc-fedcba987654";
const BAND: &str = "11111111-1111-4111-8111-111111111111";
const EDITION: &str = "44444444-4444-4444-8444-444444444444";

pub(super) fn library() -> Catalog {
    let files = [
        "22222222-2222-4222-8222-222222222222",
        "33333333-3333-4333-8333-333333333333",
    ]
    .into_iter()
    .enumerate()
    .map(|(index, recording)| {
        let mut tags = RawTags::default();
        for (key, value) in [
            ("artist", "Band"),
            ("albumartist", "Band"),
            ("album", "Album"),
            ("musicbrainz_artistid", BAND),
            ("musicbrainz_albumartistid", BAND),
            ("musicbrainz_albumid", EDITION),
            ("musicbrainz_recordingid", recording),
        ] {
            tags.insert(key, value);
        }
        tags.insert("title", format!("Track {}", index + 1));
        ScannedFile {
            path: format!("/music/Band/Album/{}.flac", index + 1),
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
    build(files, vec!["/music".into()], 1, &[])
}

/// A pre-normalization cache: distinct local rows retain their own recordings.
pub(super) fn legacy_work_catalog(one: &str, two: &str) -> Catalog {
    let mut catalog = library();
    catalog.works = [one, two]
        .into_iter()
        .enumerate()
        .map(|(index, mbid)| aede_core::model::Work {
            id: index as Id,
            mbid: mbid.into(),
            title: format!("Local word {}", index + 1),
            key: format!("local word {}", index + 1),
            recording_ids: vec![catalog.tracks[index].recording_id],
        })
        .collect();
    for (index, track) in catalog.tracks.iter().enumerate() {
        catalog.recordings[track.recording_id as usize].work_ids = vec![index as Id];
    }
    catalog
}

fn credit(person: &str, role: &str) -> CreditLink {
    CreditLink {
        relation_id: None,
        role_id: None,
        role: role.into(),
        direction: None,
        artist_mbid: person.into(),
        artist_name: "Source Person".into(),
        credited_as: None,
        attributes: vec![],
        began: None,
        ended: None,
        over: None,
        order: None,
    }
}

pub(super) fn contributions(catalog: &Catalog, people: [&str; 2], works: [&str; 2]) -> Sources {
    let mut held = Sources::default();
    for (index, track) in catalog.tracks.iter().enumerate() {
        let recording = catalog
            .recording(track.recording_id)
            .unwrap()
            .mbid
            .clone()
            .unwrap();
        held.set(SourceRecord {
            key: EntityRef::of(catalog, EntityKind::Track, track.id)
                .unwrap()
                .key,
            source: sources::MUSICBRAINZ.into(),
            source_id: Some(recording.clone()),
            fetched_at: index as u64 + 1,
            confidence: Confidence::Identified,
            facts: Facts::Track(TrackFacts {
                recording: Some(recording.clone()),
                relationships_for: Some(recording),
                relationships_complete: true,
                credits: vec![credit(people[index], ["producer", "engineer"][index])],
                works: vec![WorkLink {
                    mbid: works[index].into(),
                    title: "One Composition".into(),
                    credits: vec![credit(people[index], "composer")],
                    ..Default::default()
                }],
                ..Default::default()
            }),
        });
    }
    held.set(SourceRecord {
        key: EntityRef::of(catalog, EntityKind::Release, 0).unwrap().key,
        source: sources::MUSICBRAINZ.into(),
        source_id: Some(EDITION.into()),
        fetched_at: 3,
        confidence: Confidence::Identified,
        facts: Facts::Release(ReleaseFacts {
            edition_mbid: Some(EDITION.into()),
            relationships_complete: true,
            credits: vec![credit(people[1], "arranger")],
            ..Default::default()
        }),
    });
    held
}

pub(super) fn membership(catalog: &Catalog, person: &str) -> Sources {
    Sources {
        records: vec![SourceRecord {
            key: EntityRef::of(catalog, EntityKind::Artist, 0).unwrap().key,
            source: sources::MUSICBRAINZ.into(),
            source_id: Some(BAND.into()),
            fetched_at: 1,
            confidence: Confidence::Identified,
            facts: Facts::Artist(ArtistFacts {
                members: vec![Membership {
                    relation_id: None,
                    role_id: None,
                    direction: None,
                    mbid: person.into(),
                    name: "Source Person".into(),
                    credited_as: None,
                    side: sources::Side::Player,
                    kind: "member of band".into(),
                    attributes: vec![],
                    began: None,
                    ended: None,
                    over: Some(false),
                }],
                ..Default::default()
            }),
        }],
        ..Default::default()
    }
}
