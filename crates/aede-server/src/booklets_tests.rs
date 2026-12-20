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
    let (status, refusal, _) = http(address, "GET", &route, Some(&token), "{}");
    assert_eq!(status, 400, "{refusal}");
    assert_eq!(refusal["error"]["code"], "invalid_body");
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn album_videos_report_movie_duration_and_refuse_replaced_bytes() {
    fn atom(kind: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
        let mut atom = ((bytes.len() + 8) as u32).to_be_bytes().to_vec();
        atom.extend(kind);
        atom.extend(bytes);
        atom
    }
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
    let folder = track.path.parent().unwrap();
    let mut header = vec![0; 20];
    header[12..16].copy_from_slice(&1_000_u32.to_be_bytes());
    header[16..20].copy_from_slice(&15_400_u32.to_be_bytes());
    let mut movie = atom(b"mvhd", &header);
    movie.extend(atom(
        b"trak",
        &atom(b"mdia", &atom(b"hdlr", b"\0\0\0\0\0\0\0\0vide")),
    ));
    let video = atom(b"moov", &movie);
    let path = folder.join("02 Live.m4v");
    std::fs::write(&path, &video).unwrap();
    std::fs::write(folder.join("invalid.mp4"), b"not a movie").unwrap();
    let webm = b"\x1a\x45\xdf\xa3test video";
    std::fs::write(folder.join("03 Alternate.webm"), webm).unwrap();
    std::fs::write(folder.join("wrong.avi"), b"RIFF\x10\0\0\0WAVE").unwrap();

    let (address, server) = start_server(fixture.0.clone()).await;
    let route = format!("/api/v1/album-videos?ref={}", encoded(&reference));
    assert_eq!(http(address, "GET", &route, None, "").0, 401);
    let token = login(address, "alice");
    let (status, refusal, _) = http(address, "GET", &route, Some(&token), "{}");
    assert_eq!(status, 400, "{refusal}");
    assert_eq!(refusal["error"]["code"], "invalid_body");
    let (status, body, _) = http(address, "GET", &route, Some(&token), "");
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["chunk_encoding"], "hex");
    let list = body["items"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["name"], "02 Live.m4v");
    assert_eq!(list[0]["duration_ms"], 15_400);
    let id = list[0]["id"].as_str().unwrap();
    let stream_route = format!("{route}&id={id}&encoding=binary");
    assert_eq!(http(address, "GET", &stream_route, None, "").0, 401);
    assert_eq!(http(address, "GET", &stream_route, Some(&token), "").0, 400);
    let read_range = |token: &str, range: &str| {
        let mut socket = std::net::TcpStream::connect(address).unwrap();
        write!(
            socket,
            "GET {stream_route} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\nRange: {range}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut response = Vec::new();
        socket.read_to_end(&mut response).unwrap();
        let separator = response.windows(4).position(|v| v == b"\r\n\r\n").unwrap();
        (
            String::from_utf8_lossy(&response[..separator]).to_ascii_lowercase(),
            response.split_off(separator + 4),
        )
    };
    let (status, expanded, _) = http(
        address,
        "GET",
        &format!("{route}&formats=all"),
        Some(&token),
        "",
    );
    assert_eq!(status, 200, "{expanded}");
    let videos = expanded["items"].as_array().unwrap();
    assert_eq!(videos.len(), 2);
    assert_eq!(videos[1]["name"], "03 Alternate.webm");
    assert_eq!(videos[1]["mime"], "video/webm");
    assert!(videos[1]["duration_ms"].is_null());
    let alternate_id = videos[1]["id"].as_str().unwrap();
    let alternate = format!("{route}&id={alternate_id}&encoding=binary");
    let mut socket = std::net::TcpStream::connect(address).unwrap();
    write!(
        socket,
        "GET {alternate} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\nRange: bytes=0-3\r\nConnection: close\r\n\r\n"
    ).unwrap();
    let mut response = Vec::new();
    socket.read_to_end(&mut response).unwrap();
    let split = response.windows(4).position(|v| v == b"\r\n\r\n").unwrap();
    assert!(
        String::from_utf8_lossy(&response[..split])
            .to_ascii_lowercase()
            .contains("content-type: video/webm")
    );
    assert_eq!(&response[split + 4..], &webm[..4]);
    for index in 0..32 {
        std::fs::write(folder.join(format!("Extra {index}.webm")), webm).unwrap();
    }
    let (status, legacy, _) = http(address, "GET", &route, Some(&token), "");
    assert_eq!(status, 200, "{legacy}");
    assert_eq!(legacy["items"], body["items"]);
    let (status, _, _) = http(
        address,
        "GET",
        &format!("{route}&formats=all"),
        Some(&token),
        "",
    );
    assert_eq!(status, 413);
    let (headers, bytes) = read_range(&token, "bytes=3-17");
    assert!(headers.starts_with("http/1.1 206"), "{headers}");
    assert!(headers.contains(&format!("content-range: bytes 3-17/{}", video.len())));
    assert!(headers.contains("content-type: video/mp4"));
    assert_eq!(bytes, video[3..18]);
    let (headers, bytes) = read_range(&token, "bytes=0-1");
    assert!(headers.starts_with("http/1.1 206"), "{headers}");
    assert_eq!(bytes, video[..2]);
    let (headers, bytes) = read_range(&token, "bytes=-8");
    assert!(headers.starts_with("http/1.1 206"), "{headers}");
    assert_eq!(bytes, video[video.len() - 8..]);
    let (headers, bytes) = read_range(&token, &format!("bytes={}-", video.len()));
    assert!(headers.starts_with("http/1.1 416"), "{headers}");
    assert!(headers.contains(&format!("content-range: bytes */{}", video.len())));
    assert!(bytes.is_empty());
    let bytes_route = format!("{route}&id={id}&offset=0");
    let (status, chunk, _) = http(address, "GET", &bytes_route, Some(&token), "");
    assert_eq!(status, 200, "{chunk}");
    assert_eq!(chunk["bytes"], serde_json::json!(video));
    assert_eq!(chunk["next_offset"], serde_json::Value::Null);
    let (status, packed, _) = http(
        address,
        "GET",
        &format!("{bytes_route}&encoding=hex"),
        Some(&token),
        "",
    );
    assert_eq!(status, 200, "{packed}");
    assert_eq!(packed["id"], id);
    assert_eq!(packed["offset"], 0);
    assert_eq!(packed["next_offset"], serde_json::Value::Null);
    let hex = packed["hex"].as_str().unwrap();
    let decoded: Vec<_> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    assert_eq!(decoded, video);
    let admin = login(address, "operator");
    let blocked = crate::parental_test_support::policy(vec!["artist:ac/dc"]);
    crate::parental_test_support::save_policy(address, &admin, "alice", blocked);
    assert_eq!(http(address, "GET", &bytes_route, Some(&token), "").0, 404);
    assert!(
        read_range(&token, "bytes=0-1")
            .0
            .starts_with("http/1.1 404")
    );
    std::fs::write(&path, b"replacement").unwrap();
    assert_eq!(http(address, "GET", &bytes_route, Some(&admin), "").0, 409);
    assert!(
        read_range(&admin, "bytes=0-1")
            .0
            .starts_with("http/1.1 409")
    );
    let stable_key = list[0]["selection_key"].as_str().unwrap();
    assert!(aede_core::user::valid_video_id(stable_key));
    std::fs::write(&path, &video).unwrap();
    let replacement = http(address, "GET", &route, Some(&admin), "").1;
    assert_eq!(replacement["items"][0]["selection_key"], stable_key);
    assert_ne!(replacement["items"][0]["id"], id);
    server.abort();
}
