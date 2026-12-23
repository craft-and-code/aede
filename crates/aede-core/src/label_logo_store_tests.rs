use super::*;

const PNG: &[u8] = include_bytes!("../tests/fixtures/images/rgba.png");

#[test]
fn m1_followup_logo_lookup_keeps_rejections_for_the_same_local_identity() {
    use crate::model::{Label, Release};
    use crate::sources::{
        Confidence, Facts, LabelFacts, ReviewDecision, SourceRecord, SourceReview,
    };
    use crate::user::EntityRef;

    let local = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let canonical = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let catalog = Catalog {
        labels: vec![Label {
            id: 0,
            key: "example records".into(),
            name: "Example Records".into(),
            mbid: Some(local.to_ascii_uppercase()),
        }],
        releases: vec![Release {
            id: 0,
            label_ids: vec![0],
            mbid: Some("cccccccc-cccc-4ccc-8ccc-cccccccccccc".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let reference = EntityRef::of(&catalog, EntityKind::Label, 0).unwrap();
    let reject = |id: &str| SourceReview {
        entity: reference.clone(),
        source: sources::MUSICBRAINZ.into(),
        source_id: Some(id.into()),
        decision: ReviewDecision::Rejected,
        reviewed_at: 4,
    };
    let mut detached = sources::Sources::default();
    detached.set_review(reject(local));

    let mut unrelated = sources::Sources::default();
    unrelated.set(SourceRecord {
        key: reference.key.clone(),
        source: sources::MUSICBRAINZ.into(),
        source_id: Some(canonical.into()),
        confidence: Confidence::Identified,
        fetched_at: 1,
        facts: Facts::Label(LabelFacts::default()),
    });
    unrelated.set_review(reject(canonical));
    assert_eq!(
        Identity::resolve(&catalog, &unrelated, 0).unwrap().mbid,
        catalog.labels[0].mbid
    );

    let mut redirected = unrelated;
    redirected.set(SourceRecord {
        facts: Facts::Label(LabelFacts {
            lookup_mbid: Some(local.into()),
            ..Default::default()
        }),
        ..redirected.records[0].clone()
    });
    for held in [&detached, &redirected] {
        let identity = Identity::resolve(&catalog, held, 0).unwrap();
        assert_eq!(identity.mbid, None);
        #[cfg(feature = "fetch")]
        assert!(!identity.searchable());
    }
}

#[test]
fn m1_audit_a_logo_bundle_directory_is_not_an_already_published_import() {
    let dir = std::env::temp_dir().join(format!("aede-label-logo-blocked-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let identity = Identity {
        key: "blocked example".into(),
        kind: EntityKind::Label,
        mbid: None,
        #[cfg(feature = "fetch")]
        editions: None,
        #[cfg(feature = "fetch")]
        rejected_ids: Vec::new(),
        #[cfg(feature = "fetch")]
        wikidata: None,
    };
    let destination = path(&dir, identity.kind, &identity.key).unwrap();
    std::fs::create_dir_all(&destination).unwrap();
    std::fs::write(destination.join("retained.txt"), b"retain this directory").unwrap();
    let logo = Logo::manual(PNG).unwrap();
    assert!(
        logo.publish(&dir, &identity).is_err(),
        "an unreadable directory cannot be reported as a previously published logo"
    );
    assert!(origin(&dir, &identity.key).is_none());
    assert_eq!(
        std::fs::read(destination.join("retained.txt")).unwrap(),
        b"retain this directory"
    );
    std::fs::remove_dir_all(&destination).unwrap();
    assert!(logo.publish(&dir, &identity).unwrap());
    assert_eq!(origin(&dir, &identity.key), Some(Origin::Manual));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn logo_import_is_scoped_to_the_catalogue_identity_and_keeps_its_provenance() {
    let dir = std::env::temp_dir().join(format!(
        "aede-label-logo-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let identity = Identity {
        key: "a/label".into(),
        kind: EntityKind::Label,
        mbid: None,
        #[cfg(feature = "fetch")]
        editions: None,
        #[cfg(feature = "fetch")]
        rejected_ids: Vec::new(),
        #[cfg(feature = "fetch")]
        wikidata: None,
    };
    assert!(Logo::manual(b"<svg/>").is_err());
    assert!(Logo::manual(&vec![0; MAX_IMPORT_BYTES + 1]).is_err());
    let logo = Logo::manual(PNG).unwrap();
    assert!(logo.publish(&dir, &identity).unwrap());
    assert!(!logo.publish(&dir, &identity).unwrap());
    assert_eq!(origin(&dir, &identity.key), Some(Origin::Manual));
    assert_eq!(image(&dir, &identity.key, None).unwrap().bytes, PNG);
    assert!(origin(&dir, "another label").is_none());
    let stored = path(&dir, identity.kind, &identity.key).unwrap();
    let body = std::fs::read(&stored).unwrap();
    let new = path(&dir, identity.kind, "another label").unwrap();
    std::fs::create_dir_all(new.parent().unwrap()).unwrap();
    std::fs::write(&new, body).unwrap();
    assert!(image(&dir, "another label", None).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn wikidata_logo_does_not_pick_a_generic_image() {
    let response = crate::json::parse(
        r#"{"entities":{"Q1":{"claims":{
        "P18":[{"mainsnak":{"datavalue":{"value":"Photo.jpg"}}}],
        "P154":[{"rank":"deprecated","mainsnak":{"datavalue":{"value":"Old.svg"}}},
                {"rank":"normal","mainsnak":{"datavalue":{"value":"Logo.svg"}}}]
    }}}}"#,
    )
    .unwrap();
    assert_eq!(crate::wikipedia::validate_logo(&response, "Q1"), Ok(()));
    assert_eq!(
        crate::wikipedia::logo_file(&response, "Q1").as_deref(),
        Some("Logo.svg")
    );
    assert_eq!(
        crate::wikipedia::portrait_file(&response, "Q1").as_deref(),
        Some("Photo.jpg")
    );
}

#[test]
fn selected_discogs_logos_keep_the_exact_page_and_validated_bytes() {
    let logo = Logo::discogs(42, PNG).unwrap();
    assert_eq!(
        logo.origin,
        Origin::Discogs {
            source: "https://www.discogs.com/label/42".into()
        }
    );
    assert_eq!(logo.bytes(), PNG);
    assert!(Logo::discogs(42, b"invalid image").is_err());
}
