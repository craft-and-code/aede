use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::test_support::{start_server, test_runtime};
#[test]
fn forgetting_requires_admin_exact_preview_and_preserves_other_evidence() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        {
            let mut guard = fixture.0.catalog.write().await;
            let c = guard.as_mut().unwrap();
            c.analyses = vec![
                aede_core::analysis::FileAnalysis {
                    path: "/music/waiting.flac".into(),
                    source: "example".into(),
                    ..Default::default()
                },
                aede_core::analysis::FileAnalysis {
                    path: "/music/other.flac".into(),
                    source: "other".into(),
                    ..Default::default()
                },
            ];
            store::save(c, &store::catalog_path(&fixture.0.data_dir)).unwrap();
        }
        aede_core::integrity_store::save(&Default::default(), &fixture.0.data_dir).unwrap();
        let integrity =
            std::fs::read(aede_core::integrity_store::path(&fixture.0.data_dir)).unwrap();
        let (address, server) = start_server(fixture.0.clone()).await;
        let admin = login(address, "operator");
        let user = login(address, "alice");
        let path = format!("{ROOT}?kind=analyses&pending=true&source=example&offset=0");
        assert_eq!(http(address, "GET", &path, Some(&user), "").0, 403);
        let (status, preview, _) = http(address, "GET", &path, Some(&admin), "");
        assert_eq!(status, 200, "{preview}");
        assert_eq!(preview["total"], 1);
        assert_eq!(preview["items"][0]["subject"], "/music/waiting.flac");
        let filter = value!({"kind":"analyses","source":"example","pending":true});
        let apply = value!({"filter":filter,"revision":preview["revision"]});
        assert_eq!(
            http(address, "POST", ROOT, Some(&user), &apply.to_string()).0,
            403
        );
        let mut wrong = apply.clone();
        wrong["filter"]["source"] = value!("other");
        assert_eq!(
            http(address, "POST", ROOT, Some(&admin), &wrong.to_string()).0,
            409
        );
        let work = fixture.0.jobs.reserve_maintenance().unwrap();
        assert_eq!(
            http(address, "POST", ROOT, Some(&admin), &apply.to_string()).0,
            409
        );
        drop(work);
        let (status, reply, _) = http(address, "POST", ROOT, Some(&admin), &apply.to_string());
        assert_eq!(status, 200, "{reply}");
        assert_eq!(reply["removed"], 1);
        assert_eq!(
            http(address, "POST", ROOT, Some(&admin), &apply.to_string()).0,
            409
        );
        let c = store::load(&store::catalog_path(&fixture.0.data_dir))
            .unwrap()
            .unwrap();
        assert_eq!(c.analyses.len(), 1);
        assert_eq!(c.analyses[0].source, "other");
        assert_eq!(
            fixture
                .0
                .catalog
                .read()
                .await
                .as_ref()
                .unwrap()
                .analyses
                .len(),
            1
        );
        assert_eq!(
            std::fs::read(aede_core::integrity_store::path(&fixture.0.data_dir)).unwrap(),
            integrity
        );
        let url = format!("{ROOT}?kind=sources&pending=false&offset=0");
        let (status, page, _) = http(address, "GET", &url, Some(&admin), "");
        assert_eq!(status, 200, "{page}");
        assert_eq!(
            http(
                address,
                "GET",
                &format!("{ROOT}?kind=sources&pending=true"),
                Some(&admin),
                ""
            )
            .0,
            400
        );
        server.abort();
    });
}
