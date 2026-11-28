use super::*;
use crate::accounts_test_support::{ADMIN_TOKEN, Fixture, http, login};
use crate::test_support::{encoded, start_server, test_runtime};
const ROOT: &str = "/api/admin/v1/library-tools";

#[test]
fn backup_restore_preserves_the_personalized_original_administrators_credentials() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (address, server) = start_server(fixture.0.clone()).await;
        let old = login(address, "operator");
        let document = http(
            address,
            "GET",
            &format!("{ROOT}/documents?kind=backup"),
            Some(ADMIN_TOKEN),
            "",
        )
        .1["document"]
            .clone();
        let secret = "a personalized administrator passphrase";
        assert_eq!(
            http(
                address,
                "PATCH",
                "/api/admin/v1/accounts/operator",
                Some(&old),
                &value!({"username":"personal-admin","password":secret}).to_string()
            )
            .0,
            200
        );
        let reply = http(
            address,
            "POST",
            "/api/auth/v1/session",
            None,
            &value!({"username":"personal-admin","password":secret}).to_string(),
        )
        .1;
        let token = reply["token"].as_str().unwrap();
        let mut input = value!({"kind":"backup","document":document,"preserve_local_admin":true});
        let (status, preview, _) = request(address, "documents", token, input.clone());
        assert_eq!(status, 200, "{preview}");
        input["apply"] = value!(true);
        input["revision"] = preview["revision"].clone();
        input["document_revision"] = preview["document_revision"].clone();
        let (status, reply, _) = request(address, "documents", token, input);
        assert_eq!(status, 200, "{reply}");
        let accounts = fixture.accounts();
        assert_eq!(
            accounts.authenticate("personal-admin", secret).unwrap().id,
            "local"
        );
        assert!(accounts.find("operator").is_none());
        server.abort();
    });
}
fn request(address: SocketAddr, path: &str, token: &str, body: Value) -> (u16, Value, String) {
    // Full installation restore belongs to the operator, never a named account session.
    let token = if path == "documents" && body["kind"] == "backup" {
        ADMIN_TOKEN
    } else {
        token
    };
    http(
        address,
        "POST",
        &format!("{ROOT}/{path}"),
        Some(token),
        &body.to_string(),
    )
}
#[test]
fn credits_share_scope_exclusion_and_revision_guards_without_changing_tags() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (scope, alias) = {
            let mut held = fixture.0.catalog.write().await;
            let catalog = held.as_mut().unwrap();
            catalog.recordings[0].mbid = Some("11111111-1111-4111-8111-111111111111".into());
            store::save_catalog_only(catalog, &store::catalog_path(&fixture.0.data_dir)).unwrap();
            let track = catalog.track(catalog.recordings[0].track_ids[0]).unwrap();
            let file = catalog.file(track.file_id).unwrap();
            let alias = EntityRef::new(EntityKind::Recording, format!("local:{}", track.source_key(&file.path))).to_token();
            (EntityRef::of(catalog, EntityKind::Recording, 0).unwrap().to_token(), alias)
        };
        let before = std::fs::read(store::catalog_path(&fixture.0.data_dir)).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let user = login(address, "alice");
        let url = format!("{ROOT}/credits?ref={}", encoded(&scope));
        assert_eq!(http(address,"GET",&url,Some(&user),"").0,403);
        let page = http(address,"GET",&url,Some(&admin),"").1;
        let add = value!({"action":"add","reference":scope,"artist":"Example Musician","role":"instrument","instrument":"Guitar","revision":page["revision"]});
        let (status,saved,_) = request(address,"credits",&admin,add.clone());
        assert_eq!(status,200,"{saved}");
        assert_eq!(request(address,"credits",&admin,add).0,409);
        let alias_page = http(address,"GET",&format!("{ROOT}/credits?ref={}",encoded(&alias)),Some(&admin),"").1;
        assert!(alias_page["items"].as_array().unwrap().iter().any(|r|r["id"]==saved["id"]));
        let after = http(address,"GET",&url,Some(&admin),"").1;
        let edit = value!({"action":"exclude","id":saved["id"],"excluded":true,"revision":after["revision"]});
        assert_eq!(request(address,"credits",&admin,edit).0,200);
        let after = http(address,"GET",&url,Some(&admin),"").1;
        assert!(after["items"].as_array().unwrap().iter().any(|r|r["id"]==saved["id"]&&r["excluded"]==true));
        assert_eq!(request(address,"credits",&admin,value!({"action":"exclude","id":saved["id"],"excluded":false,"revision":after["revision"]})).0,200);
        let after = http(address,"GET",&url,Some(&admin),"").1;
        assert!(after["items"].as_array().unwrap().iter().any(|r| r["id"] == saved["id"] && r["removable"] == true));
        let invalid = value!({"action":"add","reference":scope,"artist":"Other Musician","artist_mbid":"not-an-id","role":"producer","revision":after["revision"]});
        let (status, failure, _) = request(address,"credits",&admin,invalid);
        assert_eq!(status,400);
        assert_eq!(failure["error"]["code"],"credit_artist_mbid_invalid");
        let remove = value!({"action":"remove","id":saved["id"],"revision":after["revision"]});
        assert_eq!(request(address,"credits",&admin,remove.clone()).0,200);
        assert_eq!(request(address,"credits",&admin,remove).0,409);
        let after = http(address,"GET",&url,Some(&admin),"").1;
        assert!(!after["items"].as_array().unwrap().iter().any(|r| r["id"] == saved["id"]));
        let (status, _, _) = request(address,"credits",&admin,value!({"action":"add","reference":scope,"artist":"Other Musician","artist_mbid":"https://musicbrainz.org/artist/92bb085a-2924-4479-b627-181a1835d2f5","role":"producer","revision":after["revision"]}));
        assert_eq!(status,200);
        assert_eq!(std::fs::read(store::catalog_path(&fixture.0.data_dir)).unwrap(),before);
        server.abort();
    });
}

#[test]
fn artist_filing_rules_are_shared_installation_choices_and_take_effect_only_after_scan() {
    test_runtime().block_on(async{
    let fixture=Fixture::new();let(address,server)=start_server(fixture.0.clone()).await;let admin=login(address,"operator");
    let url=format!("{ROOT}/artist-merges");let page=http(address,"GET",&url,Some(&admin),"").1;
    let(status,result,_)=request(address,"artist-merges",&admin,value!({"action":"set","spelling":"Example spelling","filed_as":"AC/DC","revision":page["revision"]}));assert_eq!(status,200,"{result}");assert_eq!(result["scan_required"],true);
    let held=user::load(&user::user_path(&fixture.0.data_dir)).unwrap().unwrap();assert!(held.same_artist.iter().any(|r|r.owner==user::LOCAL_USER&&r.spelling=="example spelling"));
    let page=http(address,"GET",&url,Some(&admin),"").1;assert_eq!(request(address,"artist-merges",&admin,value!({"action":"remove","spelling":"Example spelling","revision":page["revision"]})).0,200);server.abort();
});
}
#[test]
fn documents_require_admin_and_preview_consent_before_merging_sources() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let user = login(address, "alice");
        let path = format!("{ROOT}/documents?kind=backup");
        assert_eq!(http(address, "GET", &path, Some(&user), "").0, 403);
        for kind in [
            "backup",
            "catalog",
            "graph",
            "albums",
            "tracks",
            "sources",
            "rules",
            "source_template",
        ] {
            let (status, reply, _) = http(
                address,
                "GET",
                &format!("{ROOT}/documents?kind={kind}"),
                Some(if kind == "backup" {
                    ADMIN_TOKEN
                } else {
                    &admin
                }),
                "",
            );
            assert_eq!(status, 200, "{kind}: {reply}");
            assert!(reply["document"].is_string());
        }
        let template = http(
            address,
            "GET",
            &format!("{ROOT}/documents?kind=source_template"),
            Some(&admin),
            "",
        )
        .1["document"]
            .as_str()
            .unwrap()
            .to_owned();
        let input = value!({"kind":"sources","document":template});
        let (status, preview, _) = request(address, "documents", &admin, input.clone());
        assert_eq!(status, 200, "{preview}");
        assert_eq!(preview["applied"], false);
        assert!(
            sources::load_all(&sources::sources_path(&fixture.0.data_dir))
                .unwrap()
                .is_none()
        );
        let mut apply = input.clone();
        apply["apply"] = value!(true);
        assert_eq!(request(address, "documents", &admin, apply.clone()).0, 409);
        apply["revision"] = preview["revision"].clone();
        apply["document_revision"] = preview["document_revision"].clone();
        assert_eq!(request(address, "documents", &admin, apply.clone()).0, 200);
        assert_eq!(request(address, "documents", &admin, apply).0, 409);
        server.abort();
    });
}
#[test]
fn backup_restore_refuses_active_playback_and_revokes_restored_sessions() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let document = http(
            address,
            "GET",
            &format!("{ROOT}/documents?kind=backup"),
            Some(ADMIN_TOKEN),
            "",
        )
        .1["document"]
            .as_str()
            .unwrap()
            .to_owned();
        std::fs::write(
            user::user_path(&fixture.0.data_dir),
            b"damaged personal store",
        )
        .unwrap();
        let input = value!({"kind":"backup","document":document});
        let (status, preview, _) = request(address, "documents", &admin, input.clone());
        assert_eq!(status, 200, "{preview}");
        let mut apply = input;
        apply["apply"] = value!(true);
        apply["revision"] = preview["revision"].clone();
        apply["document_revision"] = preview["document_revision"].clone();
        let playing = fixture.0.playback_slots.try_acquire().unwrap();
        assert_eq!(request(address, "documents", &admin, apply.clone()).0, 409);
        drop(playing);
        let (status, reply, _) = request(address, "documents", &admin, apply);
        assert_eq!(status, 200, "{reply}");
        assert_eq!(reply["reconnect_required"], true);
        assert_eq!(
            http(address, "GET", "/api/auth/v1/session", Some(&admin), "").0,
            401
        );
        server.abort();
    });
}

#[test]
fn source_previews_ignore_listening_changes_but_full_restore_previews_protect_all_stores() {
    test_runtime().block_on(async {
        let fixture=Fixture::new();
        let(address,server)=start_server(fixture.0.clone()).await;
        let admin=login(address,"operator");
        let exported=http(address,"GET",&format!("{ROOT}/documents?kind=backup"),Some(ADMIN_TOKEN),"").1;
        let backup=value!({"kind":"backup","document":exported["document"]});
        let prior=request(address,"documents",&admin,backup.clone()).1;
        let source=value!({"kind":"sources","document":sources::to_json(&Sources::default()).to_string_compact()});
        let preview=request(address,"documents",&admin,source.clone()).1;
        let c=fixture.0.catalog.read().await;let target=EntityRef::of(c.as_ref().unwrap(),EntityKind::Release,0).unwrap();drop(c);
        let mut personal=UserData::default();personal.entry(user::LOCAL_USER,&target,1).note=Some("A new private note".into());
        user::save(&personal,&user::user_path(&fixture.0.data_dir)).unwrap();
        let mut apply=source;apply["apply"]=value!(true);apply["revision"]=preview["revision"].clone();apply["document_revision"]=preview["document_revision"].clone();
        assert_eq!(request(address,"documents",&admin,apply).0,200);
        let mut apply=backup;apply["apply"]=value!(true);apply["revision"]=prior["revision"].clone();apply["document_revision"]=prior["document_revision"].clone();
        assert_eq!(request(address,"documents",&admin,apply).0,409);
        server.abort();
    });
}

#[test]
fn maintenance_excludes_jobs_and_releases_admission_on_scope_exit() {
    let registry = Arc::new(crate::jobs::JobRegistry::default());
    let scan = registry.reserve_synchronous_scan().unwrap();
    assert!(registry.reserve_maintenance().is_err());
    drop(scan);
    let maintenance = registry.reserve_maintenance().unwrap();
    assert!(registry.reserve_synchronous_scan().is_err());
    assert!(registry.reserve_maintenance().is_err());
    drop(maintenance);
    assert!(registry.reserve_synchronous_scan().is_ok());
}

#[test]
fn document_consent_is_bound_to_the_reviewed_preservation_option() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "operator");
        let input = value!({"kind":"sources","document":sources::to_json(&Sources::default()).to_string_compact()});
        let (status, preview, _) = request(address, "documents", &token, input.clone());
        assert_eq!(status, 200);
        let mut apply = input;
        apply["apply"] = value!(true);
        apply["preserve_local_admin"] = value!(true);
        apply["revision"] = preview["revision"].clone();
        apply["document_revision"] = preview["document_revision"].clone();
        assert_eq!(request(address, "documents", &token, apply).0, 409);
        assert!(!sources::sources_path(&fixture.0.data_dir).exists());
        server.abort();
    });
}
