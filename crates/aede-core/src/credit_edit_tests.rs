use super::*;
use crate::model::{AudioFile, Catalog, Recording, Track};

fn correction_fixture() -> (Catalog, String) {
    let catalog = Catalog {
        files: vec![AudioFile {
            path: "/music/track.flac".into(),
            ..Default::default()
        }],
        tracks: vec![Track {
            id: 0,
            recording_id: 0,
            file_id: 0,
            ..Default::default()
        }],
        recordings: vec![Recording {
            id: 0,
            track_ids: vec![0],
            ..Default::default()
        }],
        ..Default::default()
    };
    let scope = EntityRef::of(&catalog, EntityKind::Recording, 0)
        .unwrap()
        .to_token();
    (catalog, scope)
}

#[test]
fn artist_identifiers_accept_artist_urls_without_accepting_other_entity_urls() {
    let (catalog, scope) = correction_fixture();
    let mut held = sources::Sources::default();
    let id = "92bb085a-2924-4479-b627-181a1835d2f5";
    add(
        &catalog,
        &mut held,
        &scope,
        "Musician",
        &format!(" https://musicbrainz.org/artist/{}/ ", id.to_uppercase()),
        "producer",
        None,
    )
    .unwrap();
    assert_eq!(held.credit_links(&catalog)[0].credit.artist_mbid, id);
    let before = held.clone();
    for invalid in [
        "R. Rhoads",
        "92bb085a",
        "https://musicbrainz.org/recording/92bb085a-2924-4479-b627-181a1835d2f5",
        "https://musicbrainz.org.evil/artist/92bb085a-2924-4479-b627-181a1835d2f5",
    ] {
        assert!(
            add(
                &catalog,
                &mut held,
                &scope,
                "Another musician",
                invalid,
                "producer",
                None
            )
            .is_err(),
            "{invalid}"
        );
        assert_eq!(held, before);
    }
}

#[test]
fn permanent_removal_erases_only_the_exact_manual_assertion_and_its_exclusion() {
    let (catalog, scope) = correction_fixture();
    let mut held = sources::Sources::default();
    let id = add(
        &catalog, &mut held, &scope, "Musician", "", "producer", None,
    )
    .unwrap();
    let kept = add(
        &catalog,
        &mut held,
        &scope,
        "Other musician",
        "",
        "instrument",
        Some("Guitar"),
    )
    .unwrap();
    // An imported claim can reuse a relation ID on a different musical scope.
    if let Facts::Track(facts) = &mut held.records[0].facts {
        facts.works.push(WorkLink {
            mbid: "22222222-2222-4222-8222-222222222222".into(),
            title: "Composition".into(),
            credits: vec![facts.credits[0].clone()],
            ..Default::default()
        });
    }
    let mut provider = held.records[0].clone();
    provider.source = "musicbrainz".into();
    held.records.push(provider.clone());
    let external = graph::edges(&catalog, &held)
        .into_iter()
        .find(|e| {
            e.reference.provenance == "musicbrainz" && e.reference.kind.starts_with("credit:")
        })
        .unwrap();
    assert!(remove(&catalog, &mut held, &external.reference.id()).is_err());
    exclude(&catalog, &mut held, &id, true).unwrap();
    remove(&catalog, &mut held, &id).unwrap();
    assert!(held.credit_exclusions.is_empty());
    assert!(exclude(&catalog, &mut held, &id, false).is_err());
    let edges = graph::edges(&catalog, &held);
    assert!(edges.iter().any(|e| e.reference.id() == kept));
    assert!(
        edges
            .iter()
            .any(|e| e.reference.provenance == "manual"
                && e.reference.target.kind == EntityKind::Work)
    );
    assert_eq!(held.records[1], provider);
    add(
        &catalog, &mut held, &scope, "Musician", "", "producer", None,
    )
    .unwrap();
}

#[test]
fn edition_removal_preserves_its_other_credit_and_recording_credits() {
    let (mut catalog, recording) = correction_fixture();
    catalog.releases.push(crate::model::Release {
        id: 0,
        ..Default::default()
    });
    let edition = EntityRef::of(&catalog, EntityKind::Release, 0)
        .unwrap()
        .to_token();
    let mut held = sources::Sources::default();
    let track_credit = add(&catalog, &mut held, &recording, "Singer", "", "vocal", None).unwrap();
    let removed = add(
        &catalog, &mut held, &edition, "Producer", "", "producer", None,
    )
    .unwrap();
    let retained = add(
        &catalog,
        &mut held,
        &edition,
        "Photographer",
        "",
        "photography",
        None,
    )
    .unwrap();
    remove(&catalog, &mut held, &removed).unwrap();
    let edges = graph::edges(&catalog, &held);
    assert!(edges.iter().any(|edge| edge.reference.id() == track_credit));
    assert!(edges.iter().any(|edge| edge.reference.id() == retained));
    assert!(!edges.iter().any(|edge| edge.reference.id() == removed));
    assert_eq!(held.edition_credit_links(&catalog).len(), 1);
    assert_eq!(held.credit_links(&catalog).len(), 1);
}

#[test]
fn virtual_track_credits_keep_exact_members_and_refuse_duplicates_after_identification() {
    for sacd in [false, true] {
        let mut catalog = Catalog {
            files: vec![AudioFile {
                path: "/music/disc.iso".into(),
                ..Default::default()
            }],
            tracks: (0..2)
                .map(|id| Track {
                    id,
                    recording_id: id,
                    file_id: 0,
                    image_member: (!sacd).then(|| format!("audio/{id}.flac")),
                    sacd: sacd.then_some(crate::sacd::Selection {
                        area: 0,
                        track: id as u8,
                        first_frame: id * 750,
                        frames: 750,
                    }),
                    ..Default::default()
                })
                .collect(),
            recordings: (0..2)
                .map(|id| Recording {
                    id,
                    track_ids: vec![id],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let local = EntityRef::of(&catalog, EntityKind::Recording, 0)
            .unwrap()
            .to_token();
        let mut held = sources::Sources::default();
        add(
            &catalog,
            &mut held,
            &local,
            "Example Musician",
            "",
            "producer",
            None,
        )
        .unwrap();
        let links = held.credit_links(&catalog);
        assert_eq!(links.len(), 1, "virtual credit disappeared for SACD={sacd}");
        assert_eq!(links[0].recording_id, 0);
        if let Facts::Track(facts) = &mut held.records[0].facts {
            facts.works.push(WorkLink {
                mbid: "22222222-2222-4222-8222-222222222222".into(),
                title: "Composition".into(),
                ..Default::default()
            });
        }
        assert_eq!(held.work_links(&catalog)[0].recording_id, 0);
        catalog.recordings[0].mbid = Some("11111111-1111-4111-8111-111111111111".into());
        let identified = EntityRef::of(&catalog, EntityKind::Recording, 0)
            .unwrap()
            .to_token();
        let before = sources::to_json(&held).to_string_compact();
        assert!(
            add(
                &catalog,
                &mut held,
                &identified,
                "Example Musician",
                "",
                "producer",
                None
            )
            .unwrap_err()
            .contains("already present")
        );
        assert_eq!(sources::to_json(&held).to_string_compact(), before);
    }
}
