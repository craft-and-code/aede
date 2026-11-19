use super::*;
use axum::{
    Router,
    body::Body,
    http::{Method, StatusCode},
    middleware,
    routing::get,
};
use tower::ServiceExt;

#[test]
fn subsonic_authentication_failures_survive_http_200_without_logging_credentials() {
    crate::test_support::test_runtime().block_on(async {
        let fixture = crate::accounts_test_support::Fixture::new();
        let (tx, rx) = mpsc::sync_channel(4);
        let router = crate::subsonic::routes()
            .with_state(fixture.0.clone())
            .layer(middleware::from_fn(label))
            .layer(middleware::from_fn_with_state(AccessLog(tx), record));
        for (path, operation, code) in [
            (
                "/rest/ping.view?u=private&p=secret&v=1.16.1&c=Submariner&f=json",
                "connection",
                Some(42),
            ),
            (
                "/rest/stream?u=private&p=secret&v=1.16.1&c=Submariner",
                "stream",
                Some(42),
            ),
            ("/rest/getOpenSubsonicExtensions?f=json", "connection", None),
        ] {
            let response = router
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let entry = rx.try_recv().unwrap();
            assert_eq!(entry.subsonic_operation, Some(operation));
            assert_eq!(entry.subsonic_error_code, code);
            let encoded = serde_json::to_string(&entry).unwrap();
            for private in ["private", "secret", "Submariner", "apiKey"] {
                assert!(!encoded.contains(private));
            }
        }
        assert_eq!(
            subsonic_operation("/rest/private-station.view"),
            Some("other")
        );
    });
}

#[test]
fn summaries_keep_route_templates_and_status_without_user_supplied_secrets() {
    crate::test_support::test_runtime().block_on(async {
        let (tx, rx) = mpsc::sync_channel(4);
        let router = Router::new()
            .route("/api/example/:id", get(|| async { StatusCode::NO_CONTENT }))
            .layer(middleware::from_fn(label))
            .layer(middleware::from_fn_with_state(AccessLog(tx), record));
        for (path, status) in [
            ("/api/example/private-id?password=secret", 204),
            ("/secret-token?key=private", 404),
        ] {
            let response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header("Authorization", "Bearer secret")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), status);
            let summary = serde_json::to_value(rx.try_recv().unwrap()).unwrap();
            assert_eq!(summary["status"], status);
            assert_eq!(
                summary["route"],
                if status == 204 {
                    "/api/example/:id"
                } else {
                    "unmatched/rejected"
                }
            );
            assert!(!summary.to_string().contains("private"));
            assert!(!summary.to_string().contains("secret"));
        }
        let response = router
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/example/name")
                    .body(Body::from("password=secret"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
        assert_eq!(rx.try_recv().unwrap().status, 405);
    });
}
#[test]
fn saturated_diagnostic_queue_does_not_block_requests() {
    crate::test_support::test_runtime().block_on(async {
        let (tx, _rx) = mpsc::sync_channel(1);
        let router = Router::new()
            .route("/", get(|| async { "ok" }))
            .layer(middleware::from_fn_with_state(AccessLog(tx), record));
        for _ in 0..3 {
            let response = tokio::time::timeout(
                std::time::Duration::from_secs(1),
                router.clone().oneshot(Request::new(Body::empty())),
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
        }
    });
}
