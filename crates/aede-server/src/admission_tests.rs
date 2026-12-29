use super::*;

#[test]
fn burst_admission_keeps_capacity_bounded_on_every_host() {
    for (cpus, http, catalog) in [(1, 2, 2), (2, 2, 2), (4, 4, 2), (6, 6, 3), (64, 6, 4)] {
        let c = Capacity::for_cpus(cpus);
        assert_eq!((c.requests, c.inspections), (http, catalog));
    }
}

#[test]
fn burst_admission_does_not_promote_mutations_or_unrelated_artwork() {
    let reserved = Reserved::default();
    for (method, path, visual) in [
        ("POST", "/api/auth/v1/session", false),
        ("DELETE", "/api/auth/v1/session", false),
        ("GET", "/api/v1/artwork?kind=cover&ref=test", false),
        ("GET", "/api/v1/artwork?ref=t&kind=spectrum%2Dpreview", true),
        ("GET", "/api/v1/waveform?ref=t", true),
    ] {
        let request = axum::http::Request::builder()
            .method(method)
            .uri(path)
            .body(axum::body::Body::empty())
            .unwrap();
        let found = reserved.http_slots(&request);
        assert_eq!(found.is_some(), visual);
        if let Some(slots) = found {
            assert!(Arc::ptr_eq(slots, &reserved.visual));
        }
    }
}

#[test]
fn burst_admission_reports_cannot_reserve_navigation_or_waveform_capacity() {
    let reserved = Reserved::default();
    for (method, path) in [
        ("GET", "/api/v1/analysis/report?ref=t"),
        ("POST", "/api/admin/v1/analysis/import"),
    ] {
        let request = axum::http::Request::builder()
            .method(method)
            .uri(path)
            .body(axum::body::Body::empty())
            .unwrap();
        assert!(Arc::ptr_eq(
            reserved.http_slots(&request).unwrap(),
            &reserved.reports
        ));
    }
}

#[test]
fn burst_admission_cancelled_remote_request_does_not_start_queued_work() {
    use tower::ServiceExt;
    test_support::test_runtime().block_on(async {
        let state = test_support::sample_state();
        let slots = state.inspection_slots.clone();
        let held = slots.clone().acquire_many_owned(2).await.unwrap();
        let (sent, mut events) = tokio::sync::mpsc::unbounded_channel();
        let router = Router::new()
            .route(
                "/queued",
                post(move || async move {
                    sent.send("waiting").unwrap();
                    if let Some(_permit) = queued(&slots).await {
                        sent.send("started").unwrap();
                    }
                }),
            )
            .layer(middleware::from_fn_with_state(
                state,
                security::enforce_remote_request_budget,
            ));
        let request = axum::http::Request::builder()
            .method("POST")
            .uri("/queued")
            .body(axum::body::Body::empty())
            .unwrap();
        let response = tokio::spawn(router.oneshot(request));
        assert_eq!(events.recv().await, Some("waiting"));
        response.abort();
        assert!(response.await.unwrap_err().is_cancelled());
        drop(held);
        assert_eq!(events.recv().await, None);
    });
}
