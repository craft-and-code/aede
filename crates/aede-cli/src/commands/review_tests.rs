use super::*;

#[test]
fn undo_removes_an_automatic_claim_from_the_interactive_window() {
    let catalogue = Catalog::default();
    let mut held = Sources::default();
    for (name, confidence) in [
        ("automatic identity", sources::Confidence::Identified),
        ("pending proposal", sources::Confidence::Matched(85)),
    ] {
        let record = SourceRecord {
            key: name.into(),
            source: sources::MUSICBRAINZ.into(),
            source_id: None,
            fetched_at: 4,
            confidence,
            facts: Facts::Artist(Default::default()),
        };
        if confidence == sources::Confidence::Identified {
            held.set_review(sources::SourceReview {
                entity: record.entity(),
                source: record.source.clone(),
                source_id: None,
                decision: ReviewDecision::Rejected,
                reviewed_at: 5,
            });
        }
        held.set(record);
    }
    let directory = std::env::temp_dir().join(format!("aede-review-undo-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = sources::sources_path(&directory);
    let items = held.review_items(&catalogue);
    let mut output = Vec::new();
    interactive_review(
        &catalogue,
        &mut held,
        &path,
        items,
        std::io::Cursor::new(b"u\np\na\n"),
        &mut output,
    )
    .unwrap();
    let saved = sources::load_all(&path).unwrap().unwrap();
    assert_eq!(saved.reviews.len(), 1);
    assert_eq!(saved.reviews[0].entity.key, "pending proposal");
    assert_eq!(saved.reviews[0].decision, ReviewDecision::Accepted);
    let displayed = String::from_utf8(output).unwrap();
    assert!(displayed.contains("1 decision removed from this review window"));
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_review_card_can_open_the_recording_retained_in_legacy_facts() {
    let catalogue = Catalog::default();
    let id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let mut held = Sources::default();
    held.set(SourceRecord {
        key: "/music/legacy.flac".into(),
        source: sources::MUSICBRAINZ.into(),
        source_id: None,
        fetched_at: 3,
        confidence: sources::Confidence::Matched(85),
        facts: Facts::Track(sources::TrackFacts {
            recording: Some(id.into()),
            ..Default::default()
        }),
    });
    let item = held.review_items(&catalogue).pop().unwrap();
    let record = record_for(&held, &item).unwrap();
    let mut output = Vec::new();
    render_card(&mut output, &catalogue, record, &item, 1, 1).unwrap();
    let rendered = String::from_utf8(output).unwrap();
    assert!(
        rendered.contains(&format!("https://musicbrainz.org/recording/{id}")),
        "{rendered}"
    );
}

#[test]
fn album_review_cards_compare_the_matching_local_musicbrainz_namespace() {
    use aede_core::{model::Release, user::EntityRef};

    let local_edition = "11111111-1111-4111-8111-111111111111";
    let local_group = "22222222-2222-4222-8222-222222222222";
    let proposed = "33333333-3333-4333-8333-333333333333";
    let catalog = Catalog {
        releases: vec![Release {
            id: 0,
            title: "Reviewed Album".into(),
            folder: "/music/reviewed".into(),
            mbid: Some(local_edition.into()),
            release_group_mbid: Some(local_group.into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    for (edition, label, expected, other) in [
        (None, "Release group ID", local_group, local_edition),
        (Some(proposed), "Edition ID", local_edition, local_group),
    ] {
        let record = SourceRecord {
            key: EntityRef::of(&catalog, EntityKind::Release, 0).unwrap().key,
            source: sources::MUSICBRAINZ.into(),
            source_id: Some(proposed.into()),
            fetched_at: 4,
            confidence: sources::Confidence::Matched(85),
            facts: Facts::Release(sources::ReleaseFacts {
                edition_mbid: edition.map(str::to_string),
                ..Default::default()
            }),
        };
        let mut held = Sources::default();
        held.set(record.clone());
        let item = held.review_items(&catalog).pop().unwrap();
        let mut output = Vec::new();
        render_card(&mut output, &catalog, &record, &item, 1, 1).unwrap();
        let rendered = String::from_utf8(output).unwrap();
        let local = rendered
            .split_once("Your library")
            .unwrap()
            .1
            .split_once("Source proposal")
            .unwrap()
            .0;
        assert!(
            local.contains(label) && local.contains(expected),
            "{rendered}"
        );
        assert!(!local.contains(other), "{rendered}");
    }
}

#[test]
fn review_cards_link_to_the_source_identity_not_a_different_musicbrainz_entity() {
    const EDITION: &str = "11111111-1111-1111-1111-111111111111";
    const GROUP: &str = "22222222-2222-2222-2222-222222222222";
    let catalog = Catalog::default();

    // Both shapes are supported lookup answers: an edition usually carries a
    // distinct group, but an answer without one retains its edition identity.
    for (group, route, identifier) in [
        (Some(GROUP), "release-group", GROUP),
        (None, "release", EDITION),
    ] {
        let mut response = aede_core::json::Json::obj();
        response.set("id", EDITION.into());
        response.set("title", "A Reviewed Album".into());
        response.set("relations", aede_core::json::Json::Arr(Vec::new()));
        if let Some(group) = group {
            let mut details = aede_core::json::Json::obj();
            details.set("id", group.into());
            details.set("title", "A Reviewed Album".into());
            response.set("release-group", details);
        }
        let candidate = aede_core::musicbrainz::release(&response).unwrap();
        assert_eq!(candidate.mbid, identifier);
        assert_eq!(candidate.facts.edition_mbid.as_deref(), Some(EDITION));
        let record = SourceRecord {
            key: "reviewed album".into(),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some(candidate.mbid),
            fetched_at: 1,
            confidence: sources::Confidence::Matched(80),
            facts: Facts::Release(candidate.facts),
        };
        let mut held = Sources::default();
        held.set(record.clone());
        let item = held.review_items(&catalog).pop().unwrap();
        let mut output = Vec::new();
        render_card(&mut output, &catalog, &record, &item, 1, 1).unwrap();
        let rendered = String::from_utf8(output).unwrap();
        let expected = format!("https://musicbrainz.org/{route}/{identifier}");
        assert!(rendered.contains(&expected), "{rendered}");
        if group.is_some() {
            assert!(!rendered.contains(&format!("https://musicbrainz.org/release/{GROUP}")));
            assert!(
                !rendered.contains(&format!("https://musicbrainz.org/release-group/{EDITION}"))
            );
        }
    }

    // The adjacent proposal cards keep the identifier's own entity type.
    for (facts, route) in [
        (Facts::Artist(Default::default()), "artist"),
        (Facts::Track(Default::default()), "recording"),
        (Facts::Label(Default::default()), "label"),
    ] {
        let record = SourceRecord {
            key: "reviewed entity".into(),
            source: sources::MUSICBRAINZ.into(),
            source_id: Some(GROUP.into()),
            fetched_at: 1,
            confidence: sources::Confidence::Matched(80),
            facts,
        };
        let mut held = Sources::default();
        held.set(record.clone());
        let item = held.review_items(&catalog).pop().unwrap();
        let mut output = Vec::new();
        render_card(&mut output, &catalog, &record, &item, 1, 1).unwrap();
        let rendered = String::from_utf8(output).unwrap();
        assert!(
            rendered.contains(&format!("https://musicbrainz.org/{route}/{GROUP}")),
            "{rendered}"
        );
    }
}

#[test]
fn acoustid_review_cards_link_to_the_recording_retained_from_the_lookup() {
    const RECORDING: &str = "11111111-1111-1111-1111-111111111111";
    const ACOUSTID_TRACK: &str = "22222222-2222-2222-2222-222222222222";
    let response = aede_core::json::parse(
        r#"{"status":"ok","results":[{
          "id":"22222222-2222-2222-2222-222222222222","score":0.97,
          "recordings":[{"id":"11111111-1111-1111-1111-111111111111",
            "title":"A Reviewed Performance","artists":[{"name":"A Reviewed Artist"}]}]
        }]}"#,
    )
    .unwrap();
    let heard = aede_core::acoustid::best(&response).unwrap();
    assert_eq!(heard.recording, RECORDING);
    assert_ne!(heard.recording, ACOUSTID_TRACK);

    // Identification retains the MusicBrainz recording, not the service's
    // outer result ID. The review must address that retained entity.
    let record = SourceRecord {
        key: "/music/reviewed/01.flac".into(),
        source: aede_core::acoustid::SOURCE.into(),
        source_id: Some(heard.recording.clone()),
        fetched_at: 1,
        confidence: sources::Confidence::Matched(97),
        facts: Facts::Track(aede_core::sources::TrackFacts {
            recording: Some(heard.recording),
            score: Some(97),
            title: heard.title,
            artists: heard.artists,
            album: heard.album,
            ..Default::default()
        }),
    };
    let no_identity = SourceRecord {
        source_id: None,
        facts: Facts::Track(Default::default()),
        ..record.clone()
    };
    let unknown_source = SourceRecord {
        source: "unrecognized-service".into(),
        ..record.clone()
    };
    let expected_url = format!("https://musicbrainz.org/recording/{RECORDING}");
    let catalog = Catalog::default();
    for (record, expected) in [
        (record, Some(expected_url)),
        (no_identity, None),
        (unknown_source, None),
    ] {
        let mut held = Sources::default();
        held.set(record.clone());
        let item = held.review_items(&catalog).pop().unwrap();
        let mut output = Vec::new();
        render_card(&mut output, &catalog, &record, &item, 1, 1).unwrap();
        let rendered = String::from_utf8(output).unwrap();
        match expected {
            Some(url) => assert!(rendered.contains(&url), "{rendered}"),
            None => assert!(!rendered.contains("https://"), "{rendered}"),
        }
        assert!(
            !rendered.contains("https://acoustid.org/track/"),
            "{rendered}"
        );
        assert!(!rendered.contains(ACOUSTID_TRACK), "{rendered}");
    }
}

#[test]
fn interactive_review_rejects_an_oversized_reply_and_keeps_only_the_previous_save() {
    let catalogue = Catalog::default();
    let mut held = Sources::default();
    for name in ["A", "B"] {
        held.set(SourceRecord {
            key: name.into(),
            source: sources::MUSICBRAINZ.into(),
            source_id: None,
            fetched_at: 4,
            confidence: sources::Confidence::Matched(85),
            facts: Facts::Artist(Default::default()),
        });
    }
    let directory = std::env::temp_dir().join(format!("aede-review-long-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = sources::sources_path(&directory);
    let cards = held.review_items(&catalogue);
    let input = format!("reject\na{}\naccept\n", " ".repeat(5000));
    let result = interactive_review(
        &catalogue,
        &mut held,
        &path,
        cards,
        input.as_bytes(),
        Vec::new(),
    );
    let saved = sources::load_all(&path).unwrap().unwrap();
    std::fs::remove_dir_all(directory).unwrap();
    assert!(result.unwrap_err().to_string().contains("too long"));
    assert_eq!(saved.reviews.len(), 1);
    assert_eq!(saved.reviews[0].entity.key, "A");
    assert_eq!(saved.reviews[0].decision, ReviewDecision::Rejected);
}

#[test]
fn interactive_card_fields_keep_direction_and_line_controls_visible() {
    let mut output = Vec::new();
    card_field(&mut output, "Artist", "Été\u{202e}ABC\u{202c}\u{2028}שלום").unwrap();
    let text = String::from_utf8(output).unwrap();
    assert!(
        text.contains(r"Été\u{202e}ABC\u{202c}\u{2028}שלום"),
        "{text}"
    );
}
