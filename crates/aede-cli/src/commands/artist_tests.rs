use super::*;

fn person(mbid: &str, name: &str) -> SourcedContributor {
    SourcedContributor {
        mbid: mbid.into(),
        name: name.into(),
        names: vec![name.into()],
        recording_ids: vec![0],
        release_ids: vec![],
        work_mbids: vec![],
    }
}

#[test]
fn a_source_exact_name_beats_an_unrelated_local_partial_name() {
    let catalog = Catalog {
        artists: vec![Artist {
            id: 0,
            name: "Teo Macero Ensemble".into(),
            key: text::normalize("Teo Macero Ensemble"),
            ..Default::default()
        }],
        ..Default::default()
    };
    let sourced = [person("teo-id", "Teo Macero")];
    assert!(matches!(
        resolve_artist(&catalog, &aede_core::credit_artists::CreditArtists::new(&catalog, &Default::default()), &sourced, "Teo Macero").unwrap(),
        ArtistPage::Sourced(found) if found.mbid == "teo-id"
    ));
}

#[test]
fn two_same_named_source_identities_require_an_identifier() {
    let catalog = Catalog::default();
    let sourced = [
        person("first-id", "Alex Smith"),
        person("second-id", "Alex Smith"),
    ];
    let error = match resolve_artist(
        &catalog,
        &aede_core::credit_artists::CreditArtists::new(&catalog, &Default::default()),
        &sourced,
        "Alex Smith",
    ) {
        Ok(_) => panic!("same names must be ambiguous"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("first-id"));
    assert!(error.contains("second-id"));
    assert!(matches!(
        resolve_artist(&catalog, &aede_core::credit_artists::CreditArtists::new(&catalog, &Default::default()), &sourced, "second-id").unwrap(),
        ArtistPage::Sourced(found) if found.mbid == "second-id"
    ));
}

#[test]
fn an_existing_local_name_keeps_its_page_when_a_source_names_a_possible_match() {
    let catalog = Catalog {
        artists: vec![Artist {
            id: 0,
            name: "Andrew Watt".into(),
            key: text::normalize("Andrew Watt"),
            ..Default::default()
        }],
        ..Default::default()
    };
    let sourced = [person("source-watt", "Andrew Watt")];
    assert!(matches!(
        resolve_artist(&catalog, &aede_core::credit_artists::CreditArtists::new(&catalog, &Default::default()), &sourced, "Andrew Watt").unwrap(),
        ArtistPage::Local(found) if found.id == 0
    ));
    assert!(matches!(
        resolve_artist(&catalog, &aede_core::credit_artists::CreditArtists::new(&catalog, &Default::default()), &sourced, "source-watt").unwrap(),
        ArtistPage::Sourced(found) if found.mbid == "source-watt"
    ));
}

#[test]
fn m1_audit_named_manual_credits_reach_the_same_local_artist_in_role_pages() {
    use aede_core::model::{AudioFile, Recording, Release, Track};
    use aede_core::user::{EntityRef, LOCAL_USER, UserData};

    let mut admitted = Vec::new();
    for mbid in [None, Some("11111111-1111-4111-8111-111111111111")] {
        for kind in [EntityKind::Recording, EntityKind::Release] {
            let catalog = Catalog {
                artists: vec![Artist {
                    id: 0,
                    name: "Example Musician".into(),
                    key: text::normalize("Example Musician"),
                    mbid: mbid.map(str::to_string),
                    ..Default::default()
                }],
                files: vec![AudioFile {
                    path: "/music/example.flac".into(),
                    ..Default::default()
                }],
                tracks: vec![Track {
                    title: "Example Song".into(),
                    release_id: Some(0),
                    ..Default::default()
                }],
                recordings: vec![Recording {
                    title: "Example Song".into(),
                    track_ids: vec![0],
                    ..Default::default()
                }],
                releases: vec![Release {
                    title: "Example Album".into(),
                    folder: "/music".into(),
                    album_artist_id: Some(0),
                    track_ids: vec![0],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let mut held = aede_core::sources::Sources::default();
            let scope = EntityRef::of(&catalog, kind, 0).unwrap().to_token();
            let id = aede_core::credit_edit::add(
                &catalog,
                &mut held,
                &scope,
                "Example Musician",
                "",
                "producer",
                None,
            )
            .unwrap();
            let edge =
                aede_core::graph::select(&aede_core::graph::edges(&catalog, &held), &id).unwrap();
            assert_eq!(edge.reference.source.resolve(&catalog), Some(0));
            let user = UserData::default();
            let context =
                aede_core::query::Context::new(&catalog, &user, LOCAL_USER).with_sources(&held);
            assert_eq!(
                aede_core::query::run(
                    &aede_core::query::parse("producer:\"Example Musician\"").unwrap(),
                    &context,
                ),
                [0]
            );
            let args = Args::parse(
                ["artist", "Example Musician", "--role=producer", "--json"].map(str::to_string),
            );
            admitted.push(print_tracks_in_role(&catalog, &held, 0, "producer", &args).is_ok());
            aede_core::credit_edit::exclude(&catalog, &mut held, &id, true).unwrap();
            assert!(
                print_tracks_in_role(&catalog, &held, 0, "producer", &args).is_err(),
                "an excluded {kind:?} credit cannot provide a role selection"
            );
        }
    }
    assert_eq!(
        admitted, [true; 4],
        "role pages must honor the graph's named local endpoint"
    );
}

#[test]
fn m1_audit_local_artist_uuid_selectors_preserve_casing_and_refuse_homonyms() {
    let lower = "abcdefab-cdef-4abc-8def-abcdefabcdef";
    let upper = lower.to_ascii_uppercase();
    let mut catalog = Catalog {
        artists: vec![Artist {
            name: "Example Musician".into(),
            key: "example musician".into(),
            mbid: Some(upper.clone()),
            ..Default::default()
        }],
        ..Default::default()
    };
    for selector in [lower, &upper] {
        assert!(
            matches!(resolve_artist(&catalog, &aede_core::credit_artists::CreditArtists::new(&catalog, &Default::default()), &[], selector).unwrap(), ArtistPage::Local(artist) if artist.id == 0)
        );
    }
    catalog.artists.push(Artist {
        id: 1,
        name: "Another Musician".into(),
        key: "another musician".into(),
        mbid: Some(lower.into()),
        ..Default::default()
    });
    for selector in [lower, &upper] {
        assert!(
            resolve_artist(
                &catalog,
                &aede_core::credit_artists::CreditArtists::new(&catalog, &Default::default()),
                &[],
                selector
            )
            .is_err(),
            "an ambiguous UUID cannot pick a local row"
        );
    }
    catalog.artists.truncate(1);
    catalog.artists[0].mbid = Some("LEGACY-ID".into());
    assert!(
        resolve_artist(
            &catalog,
            &aede_core::credit_artists::CreditArtists::new(&catalog, &Default::default()),
            &[],
            "legacy-id"
        )
        .is_err()
    );
    assert!(
        matches!(resolve_artist(&catalog, &aede_core::credit_artists::CreditArtists::new(&catalog, &Default::default()), &[], "LEGACY-ID").unwrap(), ArtistPage::Local(artist) if artist.id == 0)
    );
}

#[test]
fn m1_audit_artist_role_pages_follow_only_trusted_verified_artist_redirects() {
    use aede_core::sources::{
        ArtistFacts, Confidence, Facts, ReviewDecision, SourceRecord, SourceReview, Sources,
    };
    use aede_core::user::EntityRef;
    let alias = "11111111-1111-4111-8111-111111111111";
    let canonical = "22222222-2222-4222-8222-222222222222";
    let catalog = Catalog {
        artists: vec![Artist {
            name: "Example Producer".into(),
            key: "example producer".into(),
            mbid: Some(alias.into()),
            ..Default::default()
        }],
        files: vec![aede_core::model::AudioFile {
            path: "/music/example.flac".into(),
            ..Default::default()
        }],
        tracks: vec![aede_core::model::Track::default()],
        recordings: vec![aede_core::model::Recording {
            track_ids: vec![0],
            ..Default::default()
        }],
        ..Default::default()
    };
    let scope = EntityRef::of(&catalog, EntityKind::Recording, 0)
        .unwrap()
        .to_token();
    for (mode, confidence, decision, trusted) in [
        ("exact", Confidence::Identified, None, true),
        (
            "accepted",
            Confidence::Matched(90),
            Some(ReviewDecision::Accepted),
            true,
        ),
        ("pending", Confidence::Matched(90), None, false),
        (
            "rejected",
            Confidence::Identified,
            Some(ReviewDecision::Rejected),
            false,
        ),
    ] {
        let mut held = Sources::default();
        aede_core::credit_edit::add(
            &catalog,
            &mut held,
            &scope,
            "Example Producer",
            canonical,
            "producer",
            None,
        )
        .unwrap();
        let identity = SourceRecord {
            key: "example producer".into(),
            source: aede_core::sources::MUSICBRAINZ.into(),
            source_id: Some(canonical.into()),
            fetched_at: 2,
            confidence,
            facts: Facts::Artist(ArtistFacts {
                lookup_mbid: Some(alias.into()),
                relationships_complete: true,
                ..Default::default()
            }),
        };
        held.set(identity.clone());
        if let Some(decision) = decision {
            held.set_review(SourceReview {
                entity: identity.entity(),
                source: identity.source.clone(),
                source_id: identity.source_id.clone(),
                decision,
                reviewed_at: 3,
            });
        }
        let args = Args::parse(
            ["artist", "Example Producer", "--role=producer", "--json"].map(str::to_string),
        );
        let artists = aede_core::credit_artists::CreditArtists::new(&catalog, &held);
        let people = contributors::sourced(&catalog, &held);
        let selected = resolve_artist(&catalog, &artists, &people, canonical).unwrap();
        assert!(
            match selected {
                ArtistPage::Local(artist) => trusted && artist.id == 0,
                ArtistPage::Sourced(artist) =>
                    !trusted && aede_core::musicbrainz::same_id(&artist.mbid, canonical),
            },
            "explicit identity follows the same trusted destination: {mode}"
        );
        assert_eq!(
            print_tracks_in_role(&catalog, &held, 0, "producer", &args).is_ok(),
            trusted,
            "{mode}"
        );
    }
}
