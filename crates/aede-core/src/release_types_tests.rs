use super::*;
use crate::model::{build, tests::track};
use crate::sources::{
    ArtistFacts, Confidence, KnownRelease, MUSICBRAINZ, ReleaseFacts, ReviewDecision, SourceRecord,
    SourceReview,
};
use crate::user::EntityRef;

fn categories(catalog: &Catalog, sources: &Sources) -> BTreeMap<Id, ReleaseCategory> {
    categories_for_releases(
        catalog,
        sources,
        &catalog
            .releases
            .iter()
            .map(|release| release.id)
            .collect::<Vec<_>>(),
    )
}
fn shelf(values: &[&str]) -> Catalog {
    build(
        values
            .iter()
            .enumerate()
            .map(|(index, value)| {
                let mut file = track(
                    &format!("/music/Edition/{}.flac", index + 1),
                    &[
                        ("album", "Single is only a title"),
                        ("artist", "Fixture Artist"),
                    ],
                    1,
                );
                if !value.is_empty() {
                    file.tags.insert("releasetype", *value);
                }
                file
            })
            .collect(),
        vec!["/music".into()],
        1,
        &[],
    )
}
fn release_claim(catalog: &Catalog, primary: &str) -> SourceRecord {
    SourceRecord {
        key: EntityRef::of(catalog, EntityKind::Release, 0).unwrap().key,
        source: MUSICBRAINZ.into(),
        source_id: Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into()),
        fetched_at: 10,
        confidence: Confidence::Identified,
        facts: Facts::Release(ReleaseFacts {
            primary_type: Some(primary.into()),
            ..Default::default()
        }),
    }
}
#[test]
fn local_publication_types_are_explicit_and_do_not_use_titles_or_track_counts() {
    for (value, expected) in [
        ("ALBUM", ReleaseCategory::Album),
        ("ep", ReleaseCategory::Ep),
        ("single; live", ReleaseCategory::Single),
        ("album / live", ReleaseCategory::Live),
        ("album; compilation", ReleaseCategory::Compilation),
        ("album; soundtrack", ReleaseCategory::Soundtrack),
        ("album; remix", ReleaseCategory::Remix),
        ("demo", ReleaseCategory::Demo),
        ("broadcast", ReleaseCategory::Broadcast),
        ("other", ReleaseCategory::Other),
        ("", ReleaseCategory::Unknown),
        ("unrecognized", ReleaseCategory::Unknown),
    ] {
        let catalog = shelf(&[value]);
        assert_eq!(
            categories(&catalog, &Sources::default())[&0],
            expected,
            "{value}"
        );
    }
    assert_eq!(
        categories(&shelf(&["EP", "Single"]), &Sources::default())[&0],
        ReleaseCategory::Unknown
    );
}
#[test]
fn unsupported_album_qualifiers_do_not_become_studio_albums() {
    for qualifier in ["DJ-mix", "Mixtape", "Audiobook", "Future category"] {
        let tagged = format!("album; {qualifier}");
        assert_eq!(
            categories(&shelf(&[&tagged]), &Sources::default())[&0],
            ReleaseCategory::Unknown
        );

        let catalog = shelf(&[""]);
        let mut record = release_claim(&catalog, "Album");
        let Facts::Release(facts) = &mut record.facts else {
            unreachable!();
        };
        facts.secondary_types = vec![qualifier.into()];
        let sources = Sources {
            records: vec![record],
            ..Default::default()
        };
        assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Unknown);
    }
}

#[test]
fn local_tags_precede_cached_types_and_rejected_or_uncertain_sources_remain_unknown() {
    let mut catalog = shelf(&[""]);
    let mut sources = Sources::default();
    let mut record = release_claim(&catalog, "EP");
    sources.records.push(record.clone());
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Ep);
    catalog.files[0]
        .tags
        .insert("musicbrainz_albumtype".into(), vec!["single".into()]);
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Single);
    catalog.files[0].tags.clear();
    record.confidence = Confidence::Matched(99);
    sources.records[0] = record.clone();
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Unknown);
    record.confidence = Confidence::Identified;
    sources.records[0] = record.clone();
    sources.reviews.push(SourceReview {
        entity: record.entity(),
        source: record.source.clone(),
        source_id: record.source_id.clone(),
        decision: ReviewDecision::Rejected,
        reviewed_at: 11,
    });
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Unknown);
}

#[test]
fn release_type_tags_without_tokens_leave_cached_types_and_agreement_intact() {
    let catalog = shelf(&[" ; / , \\ "]);
    let sources = Sources {
        records: vec![release_claim(&catalog, "EP")],
        ..Default::default()
    };
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Ep);
    assert_eq!(
        crate::sources::verdict_release_type(&catalog, &catalog.releases[0], "EP"),
        (crate::sources::Verdict::NothingToCompare, None)
    );
}
#[test]
fn cached_artist_discography_types_require_exact_owned_group_and_artist_identity() {
    let mut catalog = shelf(&[""]);
    let group = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    catalog.releases[0].release_group_mbid = Some(group.into());
    let mut sources = Sources::default();
    sources.records.push(discography_claim(&catalog, group));
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Single);
    catalog.releases[0].release_group_mbid = None;
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Unknown);
    assert_eq!(catalog.releases.len(), 1);
}

fn discography_claim(catalog: &Catalog, group: &str) -> SourceRecord {
    SourceRecord {
        key: EntityRef::of(catalog, EntityKind::Artist, 0).unwrap().key,
        source: MUSICBRAINZ.into(),
        source_id: Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into()),
        fetched_at: 10,
        confidence: Confidence::Identified,
        facts: Facts::Artist(ArtistFacts {
            discography: vec![KnownRelease {
                mbid: group.into(),
                title: "A different source title".into(),
                first_released: None,
                primary_type: Some("Single".into()),
                secondary_types: vec![],
            }],
            ..Default::default()
        }),
    }
}

#[test]
fn cached_discography_types_follow_group_uuid_case_and_catalogue_membership() {
    let group = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let mut catalog = shelf(&[""]);
    let mut sources = Sources::default();
    sources.records.push(discography_claim(&catalog, group));
    let upper = group.to_ascii_uppercase();
    catalog.releases[0].release_group_mbid = Some(upper.clone());
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Single);

    catalog.release_groups.push(crate::model::ReleaseGroup {
        mbid: upper,
        release_ids: vec![0],
        ..Default::default()
    });
    catalog.releases[0].release_group_mbid = None;
    catalog.releases[0].release_group_id = Some(0);
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Single);

    catalog.releases[0].release_group_mbid = Some("legacy-group".into());
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Single);

    catalog.releases[0].release_group_mbid = Some("cccccccc-cccc-4ccc-8ccc-cccccccccccc".into());
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Unknown);
    catalog.releases[0].release_group_id = None;
    catalog.releases[0].release_group_mbid = Some("LEGACY-GROUP".into());
    sources.records[0] = discography_claim(&catalog, "legacy-group");
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Unknown);
    catalog.releases[0].release_group_mbid = Some("legacy-group".into());
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Single);
}

#[test]
fn a_typeless_album_lookup_leaves_the_trusted_group_type_available() {
    let group = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let mut catalog = shelf(&[""]);
    catalog.releases[0].release_group_mbid = Some(group.into());
    let mut record = release_claim(&catalog, "Album");
    record.source_id = Some(group.into());
    let mut sources = Sources::default();
    sources.records.push(discography_claim(&catalog, group));
    for (primary, expected) in [
        (None, ReleaseCategory::Single),
        (Some("Album"), ReleaseCategory::Album),
        (Some("Album; EP"), ReleaseCategory::Unknown),
        (Some("unrecognized"), ReleaseCategory::Unknown),
    ] {
        let Facts::Release(facts) = &mut record.facts else {
            panic!("release facts");
        };
        facts.primary_type = primary.map(String::from);
        sources.set(record.clone());
        assert_eq!(categories(&catalog, &sources)[&0], expected, "{primary:?}");
    }
}

#[test]
fn the_current_edition_type_takes_precedence_over_a_newer_former_disc_answer() {
    let group = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let mut catalog = shelf(&[""]);
    catalog.releases[0].release_group_mbid = Some(group.into());
    let mut current = release_claim(&catalog, "Album");
    current.source_id = Some(group.into());
    let mut legacy = current.clone();
    legacy.key = format!("{}/Disc 1", current.key);
    legacy.fetched_at = 30;
    legacy.facts = Facts::Release(ReleaseFacts {
        primary_type: Some("EP".into()),
        ..Default::default()
    });
    assert_eq!(legacy.entity().resolve(&catalog), Some(0));
    let mut sources = Sources::default();
    sources.set(discography_claim(&catalog, group));
    sources.set(legacy.clone());
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Ep);

    sources.set(current.clone());
    for _ in 0..2 {
        assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Album);
        sources.records.reverse();
    }

    current.facts = Facts::Release(ReleaseFacts::default());
    sources.set(current);
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Single);
}

#[test]
fn artwork_and_untyped_discography_answers_cannot_erase_another_sources_release_type() {
    let group = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let mut catalog = shelf(&[""]);
    catalog.releases[0].release_group_mbid = Some(group.into());
    let mut record = release_claim(&catalog, "EP");
    record.source_id = Some(group.into());
    let artwork = SourceRecord {
        source: crate::coverart::SOURCE.into(),
        source_id: Some(crate::coverart::index_url(group)),
        fetched_at: 20,
        facts: Facts::Release(ReleaseFacts {
            cover_art: Some("https://example.test/front.jpg".into()),
            ..Default::default()
        }),
        ..record.clone()
    };
    let group_type = discography_claim(&catalog, group);
    let mut untyped_group = group_type.clone();
    untyped_group.source = "another catalogue source".into();
    untyped_group.fetched_at = 30;
    let Facts::Artist(facts) = &mut untyped_group.facts else {
        panic!("artist facts");
    };
    facts.discography_fetched_at = Some(30);
    facts.discography[0].primary_type = None;
    let mut sources = Sources {
        records: vec![record.clone(), artwork, group_type, untyped_group],
        ..Default::default()
    };
    for _ in 0..2 {
        assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Ep);
        sources.records.reverse();
    }

    record.fetched_at = 40;
    record.facts = Facts::Release(ReleaseFacts::default());
    sources.set(record);
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Single);
}

#[test]
fn cached_group_types_compare_discography_dates_when_they_are_available() {
    let group = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let mut catalog = shelf(&[""]);
    catalog.releases[0].release_group_mbid = Some(group.into());
    let mut newer = discography_claim(&catalog, group);
    let Facts::Artist(facts) = &mut newer.facts else {
        panic!("artist facts");
    };
    facts.discography_fetched_at = Some(30);

    let mut legacy = discography_claim(&catalog, group);
    legacy.source = "another catalogue source".into();
    legacy.fetched_at = 20;
    let Facts::Artist(facts) = &mut legacy.facts else {
        panic!("artist facts");
    };
    facts.discography[0].primary_type = Some("EP".into());
    let mut sources = Sources::default();
    sources.set(newer);
    sources.set(legacy);
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Single);
}

#[test]
fn an_empty_current_discography_retires_group_types_from_an_old_artist_key() {
    let group = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let artist_id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let mut catalog = shelf(&[""]);
    catalog.artists[0].mbid = Some(artist_id.into());
    catalog.releases[0].release_group_mbid = Some(group.into());
    let mut legacy = discography_claim(&catalog, group);
    legacy.key = format!("mbid:{artist_id}");
    legacy.fetched_at = 30;
    let mut current = discography_claim(&catalog, group);
    let Facts::Artist(facts) = &mut current.facts else {
        panic!("artist facts");
    };
    facts.discography.clear();
    let mut sources = Sources::default();
    sources.set(legacy);
    sources.set(current.clone());
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Single);

    let Facts::Artist(facts) = &mut current.facts else {
        panic!("artist facts");
    };
    facts.discography_fetched_at = Some(20);
    sources.set(current);
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Unknown);
}

#[test]
fn a_newly_accepted_artist_does_not_inherit_the_old_artists_release_category() {
    let group = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let old_id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let current_id = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    let mut catalog = shelf(&[""]);
    catalog.artists[0].mbid = Some(old_id.into());
    catalog.releases[0].release_group_mbid = Some(group.into());
    let mut old = discography_claim(&catalog, group);
    old.key = format!("mbid:{old_id}");
    let mut current = discography_claim(&catalog, group);
    current.source_id = Some(current_id.into());
    current.confidence = Confidence::Matched(95);
    current.facts = Facts::Artist(ArtistFacts::default());
    let mut sources = Sources::default();
    sources.set(old);
    sources.set(current.clone());
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Single);

    sources.set_review(SourceReview {
        entity: current.entity(),
        source: current.source.clone(),
        source_id: current.source_id.clone(),
        decision: ReviewDecision::Accepted,
        reviewed_at: 12,
    });
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Unknown);

    let Facts::Artist(facts) = &mut current.facts else {
        panic!("expected artist facts");
    };
    facts.lookup_mbid = Some(old_id.into());
    sources.set(current);
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Single);
}

#[test]
fn source_type_conflicts_are_order_independent_and_newer_claims_retire_older_types() {
    let mut claims = Claims::new();
    claim(&mut claims, 0, 10, Some(ReleaseCategory::Ep));
    claim(&mut claims, 0, 10, Some(ReleaseCategory::Single));
    assert_eq!(claims[&0].1.len(), 2);
    claim(&mut claims, 0, 11, Some(ReleaseCategory::Album));
    assert_eq!(claims[&0].1, BTreeSet::from([ReleaseCategory::Album]));
    claim(&mut claims, 0, 12, Some(ReleaseCategory::Unknown));
    assert_eq!(claims[&0].1, BTreeSet::from([ReleaseCategory::Unknown]));
    claim(&mut claims, 0, 13, None);
    assert!(claims[&0].1.is_empty());
}

#[test]
fn a_paged_projection_does_not_publish_unrequested_or_missing_editions() {
    let catalog = shelf(&["EP"]);
    assert!(categories_for_releases(&catalog, &Sources::default(), &[99]).is_empty());
    assert_eq!(
        categories_for_releases(&catalog, &Sources::default(), &[0]).len(),
        1
    );
}

#[test]
fn retained_id3_mp4_and_vorbis_type_keys_do_not_require_a_rescan() {
    let mut catalog = shelf(&[""]);
    for key in [
        "releasetype",
        "musicbrainz_albumtype",
        "musicbrainz album type",
        "musicbrainzalbumtype",
        "release type",
        "musicbrainz_release_type",
    ] {
        catalog.files[0].tags.clear();
        catalog.files[0].tags.insert(key.into(), vec!["EP".into()]);
        assert_eq!(
            categories(&catalog, &Sources::default())[&0],
            ReleaseCategory::Ep,
            "{key}"
        );
    }
    catalog.files[0].tags.clear();
    catalog.releases[0].is_compilation = true;
    assert_eq!(
        categories(&catalog, &Sources::default())[&0],
        ReleaseCategory::Compilation
    );
    catalog.files[0]
        .tags
        .insert("releasetype".into(), vec!["EP".into()]);
    assert_eq!(
        categories(&catalog, &Sources::default())[&0],
        ReleaseCategory::Ep
    );
}
