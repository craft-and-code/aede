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
fn cached_artist_discography_types_require_exact_owned_group_and_artist_identity() {
    let mut catalog = shelf(&[""]);
    let group = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    catalog.releases[0].release_group_mbid = Some(group.into());
    let mut sources = Sources::default();
    sources.records.push(SourceRecord {
        key: EntityRef::of(&catalog, EntityKind::Artist, 0).unwrap().key,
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
    });
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Single);
    catalog.releases[0].release_group_mbid = None;
    assert_eq!(categories(&catalog, &sources)[&0], ReleaseCategory::Unknown);
    assert_eq!(catalog.releases.len(), 1);
}
#[test]
fn source_type_conflicts_are_order_independent_and_newer_claims_retire_older_types() {
    let mut claims = Claims::new();
    claim(&mut claims, 0, 10, ReleaseCategory::Ep);
    claim(&mut claims, 0, 10, ReleaseCategory::Single);
    assert_eq!(claims[&0].1.len(), 2);
    claim(&mut claims, 0, 11, ReleaseCategory::Album);
    assert_eq!(claims[&0].1, BTreeSet::from([ReleaseCategory::Album]));
    claim(&mut claims, 0, 12, ReleaseCategory::Unknown);
    assert_eq!(claims[&0].1, BTreeSet::from([ReleaseCategory::Unknown]));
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
