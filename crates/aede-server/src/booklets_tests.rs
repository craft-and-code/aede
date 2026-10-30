use super::*;
use crate::accounts_test_support::{Fixture, http, login};
use crate::playback_test_support::install_wav;
use crate::test_support::{encoded, start_server};
use std::io::{Read, Write};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn authenticated_album_booklets_are_scoped_opaque_and_revalidated() {
    const PDF: &[u8] = b"%PDF-1.7\nfixture\n%%EOF";
    let fixture = Fixture::new();
    let track = install_wav(&fixture, 8000).await;
    let reference = {
        let mut held = fixture.0.catalog.write().await;
        let catalog = held.as_mut().unwrap();
        catalog.roots = vec![fixture.0.data_dir.to_str().unwrap().into()];
        catalog.releases[0].folder = fixture.0.data_dir.to_str().unwrap().into();
        EntityRef::of(catalog, EntityKind::Release, 0)
            .unwrap()
            .to_token()
    };
    let pdf = track.path.parent().unwrap().join("Digital Booklet.pdf");
    std::fs::write(&pdf, PDF).unwrap();
    let (address, server) = start_server(fixture.0.clone()).await;
    let route = format!("/api/v1/booklets?ref={}", encoded(&reference));
    assert_eq!(http(address, "GET", &route, None, "").0, 401);
    let token = login(address, "alice");
    let (status, body, headers) = http(address, "GET", &route, Some(&token), "");
    assert_eq!(status, 200, "{body}");
    assert!(headers.contains("no-store"));
    assert!(!headers.to_ascii_lowercase().contains("content-disposition"));
    let auditor = login(address, "auditor");
    assert_eq!(http(address, "GET", &route, Some(&auditor), "").0, 200);
    assert_eq!(body["release"], reference);
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].as_object().unwrap().len(), 3);
    assert_eq!(items[0]["name"], "Digital Booklet.pdf");
    let id = items[0]["id"].as_str().unwrap();
    let file_route = format!("{route}&id={id}");
    let mut connection = std::net::TcpStream::connect(address).unwrap();
    write!(
        connection,
        "GET {file_route} HTTP/1.1\r\nHost: {address}\r\n"
    )
    .unwrap();
    write!(
        connection,
        "Authorization: Bearer {token}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = Vec::new();
    connection.read_to_end(&mut response).unwrap();
    assert!(response.starts_with(b"HTTP/1.1 200"));
    assert!(response.ends_with(PDF));
    assert!(String::from_utf8_lossy(&response).contains("application/pdf"));
    std::fs::write(&pdf, b"replacement").unwrap();
    assert_eq!(http(address, "GET", &file_route, Some(&token), "").0, 409);
    for suffix in ["&id=../private.pdf", "&path=/etc/passwd"] {
        assert_eq!(
            http(
                address,
                "GET",
                &format!("{route}{suffix}"),
                Some(&token),
                ""
            )
            .0,
            400
        );
    }
    fixture.0.catalog.write().await.as_mut().unwrap().excluded =
        vec![fixture.0.data_dir.to_str().unwrap().into()];
    assert_eq!(
        http(address, "GET", &route, Some(&token), "").1["items"],
        serde_json::json!([])
    );
    let admin = login(address, "operator");
    let blocked = crate::parental_test_support::policy(vec!["artist:ac/dc"]);
    crate::parental_test_support::save_policy(address, &admin, "alice", blocked);
    assert_eq!(http(address, "GET", &route, Some(&token), "").0, 404);
    assert_eq!(http(address, "GET", &file_route, Some(&token), "").0, 404);
    server.abort();
}
