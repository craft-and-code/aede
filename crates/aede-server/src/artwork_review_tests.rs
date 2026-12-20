use super::*;
use crate::accounts_test_support::{Fixture, http, login};
fn png() -> &'static [u8] {
    include_bytes!("../../aede-core/tests/fixtures/images/rgba.png")
}

#[tokio::test]
async fn review_keeps_candidates_off_disk_then_rejects_or_publishes_only_after_confirmation() {
    let fixture = Fixture::new();
    let artist = fixture.0.data_dir.join("Example Artist");
    std::fs::create_dir_all(artist.join("Example Album")).unwrap();
    {
        let mut graph = fixture.0.catalog.write().await;
        let catalog = graph.as_mut().unwrap();
        catalog.roots = vec![fixture.0.data_dir.to_string_lossy().into_owned()];
        catalog.artists[0].key = "example artist".into();
        catalog.artists[0].name = "Example Artist".into();
        catalog.artists[0].mbid = Some("11111111-1111-4111-8111-111111111111".into());
        catalog.releases[0].folder = artist.join("Example Album").to_string_lossy().into_owned();
        store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
    }
    let (address, server) = crate::test_support::start_server(fixture.0.clone()).await;
    tokio::task::spawn_blocking(move || {
        let admin=login(address,"operator");
        let actor=auth::principal(&fixture.0,&fixture.accounts(),&admin,false,Instant::now()).unwrap().owner;
        let user=login(address,"alice");
        let reference=EntityRef::new(EntityKind::Artist,"example artist");
        let stage=|family:&str| {
            let identity=target(&fixture.0,&reference).unwrap().0;
            let result=fixture.0.artwork_candidates.lock().unwrap().stage(&actor,&reference,family,identity,Logo::manual(png()).unwrap()).unwrap();
            let UpdateResult::Candidate{candidate,..}=result else {panic!("expected a candidate")}; candidate
        };
        let request=|id:&str, family:&str,accept:bool,token:&str| {
            http(address,"POST","/api/admin/v1/label-logo",Some(token),&json!({"reference":reference.to_token(),"kind":family,"candidate":id,"accept":accept}).to_string())
        };
        let id=stage("portrait");
        let path=artist.join(aede_core::coverart::image_name(Kind::Artist,"png",0,1));
        assert!(!path.exists());
        assert_eq!(request(&id,"portrait",true,&user).0,403);
        assert!(!path.exists());
        assert_eq!(request(&id,"portrait",false,&admin).0,200);
        assert_eq!(fixture.0.artwork_candidates.lock().unwrap().0.len(),0);
        assert!(!path.exists());
        assert_eq!(request(&id,"portrait",true,&admin).0,410);
        for (family,kind) in [("portrait",Kind::Artist),("logo",Kind::Logo),("banner",Kind::Banner),("background",Kind::Background)] {
            let id=stage(family);
            let path=artist.join(aede_core::coverart::image_name(kind,"png",0,1));
            assert!(!path.exists());
            let (status,body,_)=request(&id,family,true,&admin);
            assert_eq!(status,200,"{body}");
            assert_eq!(std::fs::read(&path).unwrap(),png());
            assert!(path.with_extension("source.json").is_file());
            let id=stage(family);
            assert_eq!(request(&id,family,true,&admin).0,409);
            assert_eq!(std::fs::read(&path).unwrap(),png());
            assert_eq!(request(&id,family,false,&admin).0,200);
        }
        assert!(fixture.0.artwork_candidates.lock().unwrap().0.is_empty());
    }).await.unwrap();
    server.abort();
}

#[test]
fn candidate_retention_is_bounded_expires_and_never_crosses_owners_or_image_families() {
    let graph = Catalog {
        artists: vec![aede_core::model::Artist {
            id: 0,
            key: "example".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let identity = || Identity::artist(&graph, &aede_core::sources::Sources::default(), 0).unwrap();
    let reference = EntityRef::new(EntityKind::Artist, "example");
    let mut candidates = Candidates::default();
    for _ in 0..6 {
        candidates
            .stage(
                "alice",
                &reference,
                "portrait",
                identity(),
                Logo::manual(png()).unwrap(),
            )
            .unwrap();
    }
    assert_eq!(candidates.0.len(), 4);
    let id = candidates.0.back().unwrap().id.clone();
    assert!(candidates.take("bob", &reference, "portrait", &id).is_err());
    assert!(
        candidates
            .take("alice", &reference, "background", &id)
            .is_err()
    );
    assert_eq!(candidates.0.len(), 4);
    candidates.0.back_mut().unwrap().created = Instant::now() - Duration::from_secs(601);
    assert!(
        candidates
            .take("alice", &reference, "portrait", &id)
            .is_err()
    );
    assert_eq!(candidates.0.len(), 3);
}

#[test]
fn failed_confirmations_keep_creation_order_and_expired_candidates_cannot_evict_previews() {
    let graph = Catalog {
        artists: vec![aede_core::model::Artist {
            id: 0,
            key: "example".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let reference = EntityRef::new(EntityKind::Artist, "example");
    let stage = |candidates: &mut Candidates| {
        candidates
            .stage(
                "alice",
                &reference,
                "portrait",
                Identity::artist(&graph, &Default::default(), 0).unwrap(),
                Logo::manual(png()).unwrap(),
            )
            .unwrap();
    };
    let mut candidates = Candidates::default();
    for _ in 0..MAX_CANDIDATES {
        stage(&mut candidates);
    }
    let oldest = candidates.0.front().unwrap().id.clone();
    let mut retry = candidates
        .take("alice", &reference, "portrait", &oldest)
        .unwrap();
    retry.created = Instant::now() - Duration::from_secs(30);
    candidates.restore(retry);
    assert_eq!(candidates.0.front().unwrap().id, oldest);
    stage(&mut candidates);
    assert!(
        candidates
            .take("alice", &reference, "portrait", &oldest)
            .is_err()
    );

    let oldest = candidates.0.front().unwrap().id.clone();
    let mut expired = candidates
        .take("alice", &reference, "portrait", &oldest)
        .unwrap();
    expired.created = Instant::now() - CANDIDATE_TTL - Duration::from_secs(1);
    stage(&mut candidates);
    let next = candidates.0.front().unwrap().id.clone();
    candidates.restore(expired);
    assert_eq!(candidates.0.len(), MAX_CANDIDATES);
    assert_eq!(candidates.0.front().unwrap().id, next);
}

#[test]
fn confirming_a_label_candidate_reports_a_conflict_if_a_logo_was_added() {
    let fixture = Fixture::new();
    let access = auth::SocketIdentity {
        administrative: true,
        ..Default::default()
    };
    let actor = "installation";
    let reference = EntityRef::new(EntityKind::Label, "atlantic");
    let (identity, original) = target(&fixture.0, &reference).unwrap();
    assert!(original.is_none());
    let preview = fixture
        .0
        .artwork_candidates
        .lock()
        .unwrap()
        .stage(
            actor,
            &reference,
            "logo",
            identity,
            Logo::discogs(7, png()).unwrap(),
        )
        .unwrap();
    let UpdateResult::Candidate { candidate, .. } = preview else {
        panic!("expected a candidate");
    };

    let (identity, _) = target(&fixture.0, &reference).unwrap();
    assert!(
        Logo::manual(png())
            .unwrap()
            .publish(&fixture.0.data_dir, &identity)
            .unwrap()
    );
    let review = |accept| {
        let body = json!({
            "reference": reference.to_token(),
            "kind": "logo",
            "candidate": candidate,
            "accept": accept,
        });
        run(
            &fixture.0,
            &access,
            actor,
            &reference,
            serde_json::from_value(body).unwrap(),
        )
    };
    let failure = review(true).err().unwrap();
    assert_eq!(failure.status, StatusCode::CONFLICT);
    assert_eq!(failure.code, "artwork_exists");
    assert_eq!(
        identity.retained_origin(&fixture.0.data_dir),
        Some(Origin::Manual)
    );
    assert!(review(false).unwrap().is_none());
}

#[test]
fn contradictory_preview_flags_are_refused_before_provider_access() {
    let state = crate::test_support::sample_state();
    for (kind, fields) in [
        (EntityKind::Artist, json!({"discogs_fallback":true})),
        (EntityKind::Label, json!({"discogs_image":true})),
    ] {
        let reference = EntityRef::new(kind, "example");
        let mut value = json!({"reference":reference.to_token(),"preview":true});
        value
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let request: Update = serde_json::from_value(value).unwrap();
        let failure = run(
            &state,
            &auth::SocketIdentity::default(),
            "alice",
            &reference,
            request,
        )
        .err()
        .unwrap();
        assert_eq!(failure.status, StatusCode::BAD_REQUEST);
        assert_eq!(
            failure.message,
            "Discogs preview flags require an explicit label fallback"
        );
    }
}
