use super::*;

fn selection(group: Option<&str>, offset: usize, revision: Option<&str>) -> MusicQuery {
    MusicQuery {
        reference: "work:fixture".into(),
        group: group.map(str::to_owned),
        offset: Some(offset),
        revision: revision.map(str::to_owned),
    }
}
fn fixture() -> Value {
    card(
        &EntityRef::new(EntityKind::Work, "fixture"),
        "Programme",
        None,
        vec![
            group(
                "movements",
                (0..235)
                    .map(|i| work_row(&format!("movement-{i}"), &format!("Movement {i}")))
                    .collect(),
            ),
            group("parents", vec![work_row("parent", "Parent")]),
        ],
    )
}
#[test]
fn independent_group_pages_reach_every_movement_and_reject_a_changed_group() {
    let first = page_groups(fixture(), &selection(None, 0, None)).unwrap();
    assert_eq!(first["groups"][0]["items"].as_array().unwrap().len(), 100);
    assert_eq!(first["groups"][0]["total"], 235);
    let revision = first["groups"][0]["revision"].as_str().unwrap();
    let second = page_groups(
        fixture(),
        &selection(Some("movements"), 100, Some(&revision.to_ascii_uppercase())),
    )
    .unwrap();
    assert_eq!(
        second["groups"][0]["items"][0]["reference"],
        "work:movement-100"
    );
    assert_eq!(second["groups"][1]["items"], first["groups"][1]["items"]);
    let last = page_groups(
        fixture(),
        &selection(Some("movements"), 200, Some(revision)),
    )
    .unwrap();
    assert_eq!(last["groups"][0]["items"].as_array().unwrap().len(), 35);
    assert_eq!(
        last["groups"][0]["items"][34]["reference"],
        "work:movement-234"
    );
    let mut changed = fixture();
    changed["groups"][0]["items"][0]["title"] = json!("Changed order evidence");
    assert_eq!(
        page_groups(changed, &selection(Some("movements"), 100, Some(revision)))
            .err()
            .unwrap()
            .status,
        StatusCode::CONFLICT
    );
    assert!(page_groups(fixture(), &selection(Some("editions"), 0, None)).is_err());
}

#[tokio::test]
async fn group_continuations_require_a_revision_and_allow_first_page_refreshes() {
    use crate::test_support::sample_state;
    use tower::ServiceExt;

    let app = crate::catalog_commands::routes().with_state(sample_state());
    for (query, expected) in [
        ("group=tracks&offset=0", StatusCode::OK),
        ("group=tracks&offset=100", StatusCode::BAD_REQUEST),
        (
            "group=tracks&offset=100&revision=gggggggggggggggg",
            StatusCode::BAD_REQUEST,
        ),
        (
            "group=tracks&offset=100&revision=0123456789abcdef",
            StatusCode::CONFLICT,
        ),
    ] {
        for method in ["GET", "HEAD"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(format!("/api/v1/music?ref=recording:recording-1&{query}"))
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), expected, "{method} {query}");
        }
    }
}
