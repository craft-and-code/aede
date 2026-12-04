use super::*;

#[path = "media_test_support.rs"]
mod fixtures;
use fixtures::{Fixture, get};

#[test]
fn floating_multichannel_http_payload_matches_its_announced_clock_and_precision() {
    let fixture = Fixture::new();
    fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../aede-audio/tests/fixtures/format-parity/surround-float.ape"),
        &fixture.path,
    )
    .unwrap();
    let original = fs::read(&fixture.path).unwrap();
    let mut profile = aede_core::playback::network::PlaybackProfile::neutral();
    profile.render.output_rate = Some(96_000);
    let sources = render_sources(
        prepare_dsp(vec![fixture.path.clone()]).unwrap(),
        profile,
        None,
    )
    .unwrap();
    let track = &sources[0].track;
    assert_eq!(track.properties.codec, "pcm_float");
    assert_eq!(track.properties.sample_rate, Some(96_000));
    assert_eq!(track.properties.channels, Some(6));
    assert_eq!(track.properties.bit_depth, Some(64));
    assert_eq!(track.properties.bitrate_kbps, Some(36_864));
    let wav = fs::read(&track.path).unwrap();
    assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 96_000);
    assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 6);
    assert_eq!(u16::from_le_bytes(wav[34..36].try_into().unwrap()), 64);
    assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 0x3f);
    assert_eq!(u32::from_le_bytes(wav[68..72].try_into().unwrap()), 20_002);
    assert_eq!(wav.len(), 80 + 20_002 * 6 * 8);
    let path = track.path.clone();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let server = MediaServer::start(Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST, sources)
                .await
                .unwrap();
            for (extra, wanted, status) in [
                ("", wav.as_slice(), "200"),
                ("Range: bytes=81-181\r\n", &wav[81..182], "206"),
            ] {
                let response = get(&server.urls()[0], "GET", extra).await;
                let split = response.windows(4).position(|v| v == b"\r\n\r\n").unwrap();
                let headers = std::str::from_utf8(&response[..split]).unwrap();
                assert!(headers.starts_with(&format!("HTTP/1.1 {status}")));
                assert!(headers.contains("Content-Type: audio/wav"));
                assert!(headers.contains(&format!("Content-Length: {}", wanted.len())));
                assert_eq!(&response[split + 4..], wanted);
            }
            server.stop().await;
        });
    assert!(!path.exists());
    assert_eq!(fs::read(&fixture.path).unwrap(), original);
}

#[test]
fn processed_pcm32_keeps_its_precision_and_cast_refuses_instead_of_narrowing() {
    let fixture = Fixture::new();
    fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../aede-core/tests/playback_fixtures/flac/playback32-stereo.flac"),
        &fixture.path,
    )
    .unwrap();
    let profile = aede_core::playback::network::PlaybackProfile::neutral();
    let sources = render_sources(fixture.sources(), profile, None).unwrap();
    assert_eq!(sources[0].track.properties.bit_depth, Some(32));
    assert_eq!(sources[0].track.properties.codec, "pcm");
    assert!(super::super::googlecast::preflight(&[sources[0].track.clone()]).is_err());
    let properties = aede_core::tags::read(&sources[0].track.path)
        .unwrap()
        .properties;
    assert_eq!(properties.bit_depth, Some(32));
    assert_eq!(
        properties.sample_rate,
        sources[0].track.properties.sample_rate
    );
    assert_eq!(properties.channels, sources[0].track.properties.channels);
}

#[test]
fn rendered_network_audio_is_dsp_pcm_with_seekable_ranges_and_owned_cleanup() {
    let fixture = Fixture::new();
    let original = fs::read(&fixture.path).unwrap();
    let mut profile = aede_core::playback::network::PlaybackProfile::neutral();
    profile.preamp = -6.;
    let sources = render_sources(fixture.sources(), profile, None).unwrap();
    assert_eq!(sources[0].track.mime, "audio/wav");
    assert_eq!(sources[0].track.properties.bit_depth, Some(24));
    super::super::googlecast::preflight(&[sources[0].track.clone()]).unwrap();
    let path = sources[0].track.path.clone();
    let rendered = fs::read(&path).unwrap();
    assert_ne!(rendered, original);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let server = MediaServer::start(Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST, sources)
            .await
            .unwrap();
        let response = get(&server.urls()[0], "GET", "Range: bytes=44-55\r\n").await;
        let split = response.windows(4).position(|v| v == b"\r\n\r\n").unwrap();
        let headers = std::str::from_utf8(&response[..split]).unwrap();
        assert!(headers.contains("206"));
        assert!(headers.contains("Content-Type: audio/wav"));
        assert_eq!(&response[split + 4..], &rendered[44..56]);
        server.stop().await;
    });
    assert!(!path.exists());
    assert_eq!(fs::read(&fixture.path).unwrap(), original);
}

#[test]
fn selected_original_admission_checks_expected_size_and_precise_modification_time() {
    let fixture = Fixture::new();
    let metadata = fs::metadata(&fixture.path).unwrap();
    let expected = aede_core::user::PlaybackSource::from_metadata(&metadata).unwrap();
    assert!(SelectedSource::from_expected(fixture.path.clone(), &expected).is_ok());
    for changed in [
        aede_core::user::PlaybackSource {
            size: expected.size + 1,
            ..expected.clone()
        },
        aede_core::user::PlaybackSource {
            mtime: expected.mtime + 1,
            ..expected.clone()
        },
        aede_core::user::PlaybackSource {
            mtime_ns: expected.mtime_ns.map(|value| (value + 1) % 1_000_000_000),
            ..expected.clone()
        },
    ] {
        assert!(SelectedSource::from_expected(fixture.path.clone(), &changed).is_err());
    }
}

#[test]
fn path_only_selection_captures_its_own_current_original() {
    let fixture = Fixture::new();
    let selected = fixture.selected();
    let original = fs::read(&fixture.path).unwrap();
    File::options()
        .write(true)
        .open(&fixture.path)
        .unwrap()
        .set_modified(selected.metadata.modified().unwrap() + Duration::from_secs(1))
        .unwrap();
    assert!(prepare_selected(vec![selected]).is_err());
    let sources = prepare(vec![fixture.path.clone()]).unwrap();
    let mut current = Vec::new();
    sources[0]
        .open()
        .unwrap()
        .read_to_end(&mut current)
        .unwrap();
    assert_eq!(current, original);
}

#[test]
fn selected_original_keeps_occurrences_and_refuses_relative_traversing_or_special_paths() {
    let fixture = Fixture::new();
    let selected = fixture.selected();
    assert!(prepare_selected(Vec::new()).is_err());
    assert!(prepare_selected(vec![selected.clone(); 65]).is_err());
    let sources = prepare_selected(vec![selected.clone(), selected]).unwrap();
    assert_eq!(sources.len(), 2);
    for source in &sources {
        assert_eq!(source.track.path, fixture.path);
        assert!(source.open().is_ok());
    }
    let expected =
        aede_core::user::PlaybackSource::from_metadata(&fs::metadata(&fixture.path).unwrap())
            .unwrap();
    let traversal = fixture.raw_path(&["nested", "..", "Example.flac"]);
    assert!(
        traversal
            .components()
            .any(|part| part == Component::ParentDir)
    );
    for (kind, path) in [
        ("relative", PathBuf::from("relative.flac")),
        ("traversing", traversal),
        ("directory", fixture.folder.clone()),
    ] {
        assert!(
            SelectedSource::from_expected(path, &expected).is_err(),
            "{kind}"
        );
    }
}

#[cfg(windows)]
#[test]
fn raw_drive_unc_and_verbatim_traversals_are_refused_before_filesystem_access() {
    let fixture = Fixture::new();
    let expected =
        aede_core::user::PlaybackSource::from_metadata(&fs::metadata(&fixture.path).unwrap())
            .unwrap();
    for raw in [
        r"C:\Music\nested\..\Example.flac",
        r"\\nas\music\nested\..\Example.flac",
        r"\\?\C:\Music\nested\..\Example.flac",
        r"\\?\UNC\nas\music\nested\..\Example.flac",
    ] {
        let path = PathBuf::from(raw);
        assert!(path.is_absolute());
        assert!(path.components().any(|part| part == Component::ParentDir));
        let error = SelectedSource::from_expected(path, &expected).unwrap_err();
        assert_eq!(
            error, "device media needs a canonical absolute source path",
            "{raw}"
        );
    }
}

#[test]
fn every_controlled_profile_refuses_an_original_changed_after_admission() {
    let fixture = Fixture::new();
    let selected = fixture.selected();
    fs::write(&fixture.path, b"changed original").unwrap();
    for protocol in [
        crate::DeviceProtocol::Upnp,
        crate::DeviceProtocol::Openhome,
        crate::DeviceProtocol::Googlecast,
        crate::DeviceProtocol::Slimproto,
    ] {
        let options = crate::CastOptions {
            bind: Ipv4Addr::LOCALHOST,
            protocol,
            device: if matches!(
                protocol,
                crate::DeviceProtocol::Upnp | crate::DeviceProtocol::Openhome
            ) {
                "http://127.0.0.1:1/description.xml".into()
            } else {
                "127.0.0.1".into()
            },
            port: None,
            replace: false,
            volume: None,
            certificate_sha256: (protocol == crate::DeviceProtocol::Googlecast)
                .then(|| "00".repeat(32)),
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let error = crate::cast_selected_controlled(
            options.clone(),
            vec![selected.clone()],
            cancelled.clone(),
        )
        .unwrap_err();
        assert!(
            error.contains("changed before preparation"),
            "{protocol:?}: {error}"
        );
        cancelled.store(true, Ordering::Release);
        let error = crate::cast_selected_controlled(options, vec![selected.clone()], cancelled)
            .unwrap_err();
        assert!(
            error.contains("cancelled before admission"),
            "{protocol:?}: {error}"
        );
    }
}

#[cfg(unix)]
#[test]
fn selected_original_refuses_final_links_and_same_timestamp_file_replacement() {
    let fixture = Fixture::new();
    let expected =
        aede_core::user::PlaybackSource::from_metadata(&fs::metadata(&fixture.path).unwrap())
            .unwrap();
    let direct_link = fixture.folder.join("linked.flac");
    std::os::unix::fs::symlink(&fixture.path, &direct_link).unwrap();
    let folder_link = fixture.folder.join("linked-folder");
    std::os::unix::fs::symlink(&fixture.folder, &folder_link).unwrap();
    assert!(SelectedSource::from_expected(direct_link, &expected).is_err());
    let alias = SelectedSource::from_expected(folder_link.join("Example.flac"), &expected).unwrap();
    assert_eq!(
        prepare_selected(vec![alias]).unwrap()[0].track.path,
        fixture.path
    );
    let selected = fixture.selected();
    let replacement = fixture.folder.join("replacement.flac");
    fs::copy(&fixture.path, &replacement).unwrap();
    File::open(&replacement)
        .unwrap()
        .set_modified(selected.metadata.modified().unwrap())
        .unwrap();
    fs::rename(replacement, &fixture.path).unwrap();
    assert!(expected.matches_metadata(&fs::metadata(&fixture.path).unwrap()));
    assert!(prepare_selected(vec![selected]).is_err());
}

#[test]
fn temporary_media_authorizes_only_canonical_selection_requests() {
    let request = parse_request(
        b"GET /secret/0 HTTP/1.1\r\nHost: localhost\r\nRange: bytes=1-3\r\n\r\n",
        "secret",
        1,
    )
    .unwrap();
    assert_eq!(request.index, 0);
    assert!(!request.head);
    assert_eq!(request.headers["range"], "bytes=1-3");
    for raw in [
        "GET /wrong/0 HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "GET /secret/01 HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "GET /secret/1 HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "GET /secret/0?key=x HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "POST /secret/0 HTTP/1.1\r\nHost: localhost\r\n\r\n",
        "GET /secret/0 HTTP/1.1\r\nHost: localhost\r\nHost: other\r\n\r\n",
        "GET /secret/0 HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1\r\n\r\n",
        "GET /secret/0 HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n",
    ] {
        assert!(parse_request(raw.as_bytes(), "secret", 1).is_err(), "{raw}");
    }
}

#[test]
fn media_preserves_duplicate_occurrences_and_refuses_source_replacement() {
    let fixture = Fixture::new();
    assert!(prepare(vec![]).is_err());
    assert!(prepare(vec![fixture.path.clone(); 65]).is_err());
    let sources = prepare(vec![fixture.path.clone(), fixture.path.clone()]).unwrap();
    assert_eq!(sources.len(), 2);
    assert!(fixture.path.is_absolute());
    assert_eq!(sources[0].track.path, fixture.path);
    assert_eq!(sources[1].track.path, fixture.path);
    assert!(sources[0].open().is_ok());
    fs::write(&fixture.path, b"changed").unwrap();
    assert!(sources[0].open().is_err());
    assert!(sources[1].open().is_err());
}

#[cfg(unix)]
#[test]
fn opening_a_fifo_or_symbolic_link_never_waits_for_a_media_writer() {
    let fixture = Fixture::new();
    let pipe = fixture.folder.join("raced-source.flac");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let (sender, receiver) = std::sync::mpsc::channel();
    let opening_pipe = pipe.clone();
    let worker = std::thread::spawn(move || {
        let _ = sender.send(open_regular(&opening_pipe).map(|_| ()));
    });
    let result = receiver.recv_timeout(Duration::from_secs(2));
    if result.is_err() {
        // Release an old blocking implementation before reporting its failure.
        let writer = OpenOptions::new().write(true).open(&pipe).unwrap();
        let _ = receiver.recv_timeout(Duration::from_secs(1));
        drop(writer);
    }
    worker.join().unwrap();
    assert!(
        matches!(result, Ok(Err(_))),
        "a FIFO must be refused without a writer"
    );
    let link = fixture.folder.join("raced-link.flac");
    std::os::unix::fs::symlink(&fixture.path, &link).unwrap();
    assert!(
        open_regular(&link).is_err(),
        "an opened source must not follow a final symlink"
    );
}

#[test]
fn original_http_supports_ranges_head_and_capability_refusal() {
    crate::test_support::test_runtime().block_on(async {
        let fixture = Fixture::new();
        let original = fs::read(&fixture.path).unwrap();
        let media = MediaServer::start(Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST, fixture.sources())
            .await
            .unwrap();
        let complete = get(&media.urls()[0], "GET", "").await;
        let complete_header = complete
            .windows(4)
            .position(|bytes| bytes == b"\r\n\r\n")
            .unwrap()
            + 4;
        assert!(complete.starts_with(b"HTTP/1.1 200"));
        assert!(
            String::from_utf8_lossy(&complete[..complete_header])
                .contains("Access-Control-Allow-Origin: *\r\n")
        );
        assert_eq!(
            &complete[complete_header..],
            original,
            "all original blocks are transferred unchanged"
        );
        let ranged = get(&media.urls()[0], "GET", "Range: bytes=1-9\r\n").await;
        let boundary = ranged
            .windows(4)
            .position(|bytes| bytes == b"\r\n\r\n")
            .unwrap()
            + 4;
        assert!(ranged.starts_with(b"HTTP/1.1 206"));
        assert_eq!(&ranged[boundary..], &original[1..10]);
        let head = get(&media.urls()[0], "HEAD", "").await;
        assert!(head.starts_with(b"HTTP/1.1 200"));
        assert!(head.ends_with(b"\r\n\r\n"));
        for range in ["bytes=1-9", "bytes=999999999-", "invalid"] {
            let head = get(&media.urls()[0], "HEAD", &format!("Range: {range}\r\n")).await;
            assert!(
                head.starts_with(b"HTTP/1.1 200"),
                "HEAD ignores Range: {range}"
            );
            let header = std::str::from_utf8(&head).unwrap();
            assert!(header.contains(&format!("Content-Length: {}\r\n", original.len())));
            assert!(!header.contains("Content-Range:"));
            assert!(head.ends_with(b"\r\n\r\n"));
        }
        let bad_range = get(&media.urls()[0], "GET", "Range: bytes=999999999-\r\n").await;
        assert!(bad_range.starts_with(b"HTTP/1.1 416"));
        let wrong = media.urls()[0]
            .rsplit_once('/')
            .unwrap()
            .0
            .rsplit_once('/')
            .unwrap()
            .0
            .to_string()
            + "/wrong/0";
        assert!(get(&wrong, "GET", "").await.starts_with(b"HTTP/1.1 404"));
        assert_eq!(fs::read(&fixture.path).unwrap(), original);
        fs::write(&fixture.path, b"changed").unwrap();
        assert!(
            get(&media.urls()[0], "GET", "")
                .await
                .starts_with(b"HTTP/1.1 409")
        );
        let address = media.address();
        media.stop().await;
        assert!(TcpStream::connect(address).await.is_err());
    });
}

#[tokio::test]
async fn receiver_cors_preflight_still_requires_the_selected_capability() {
    let fixture = Fixture::new();
    let media = MediaServer::start(Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST, fixture.sources())
        .await
        .unwrap();
    let reply = get(&media.urls()[0], "OPTIONS", "Origin: https://www.gstatic.com\r\nAccess-Control-Request-Method: GET\r\nAccess-Control-Request-Headers: Range\r\n").await;
    assert!(reply.starts_with(b"HTTP/1.1 204"));
    let header = String::from_utf8(reply).unwrap();
    assert!(header.contains("Access-Control-Allow-Headers: Range, If-Range, Content-Type"));
    assert!(!header.contains("Access-Control-Allow-Credentials"));
    assert!(
        get(
            &media.urls()[0],
            "OPTIONS",
            "Access-Control-Request-Private-Network: true\r\n"
        )
        .await
        .starts_with(b"HTTP/1.1 204")
    );
    assert!(
        get(
            &media.urls()[0],
            "OPTIONS",
            "Access-Control-Request-Private-Network: false\r\n"
        )
        .await
        .starts_with(b"HTTP/1.1 400")
    );
    let wrong = format!("http://{}/wrong/0", media.address());
    assert!(
        get(&wrong, "OPTIONS", "")
            .await
            .starts_with(b"HTTP/1.1 404")
    );
    assert!(
        get(
            &media.urls()[0],
            "OPTIONS",
            "Access-Control-Request-Method: POST\r\n"
        )
        .await
        .starts_with(b"HTTP/1.1 405")
    );
    assert!(
        get(
            &media.urls()[0],
            "OPTIONS",
            "Access-Control-Request-Headers: Authorization\r\n"
        )
        .await
        .starts_with(b"HTTP/1.1 400")
    );
    media.stop().await;
}

#[test]
fn aborting_a_slow_media_consumer_releases_its_real_worker_slot() {
    crate::test_support::test_runtime().block_on(async {
        let fixture = Fixture::new();
        OpenOptions::new()
            .write(true)
            .open(&fixture.path)
            .unwrap()
            .set_len(32 * 1024 * 1024)
            .unwrap();
        let sources = Arc::new(fixture.sources());
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (server, _) = listener.accept().await.unwrap();
        let slots = Arc::new(Semaphore::new(4));
        let permit = slots.clone().acquire_owned().await.unwrap();
        let task = tokio::spawn(async move { response(server, sources, "session", permit).await });
        client
            .write_all(b"GET /session/0 HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        // Read exactly the headers and one body byte. The sparse trailing data
        // exceeds the socket buffers, so the producer cannot finish beforehand.
        let mut header = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), async {
            while !header.ends_with(b"\r\n\r\n") {
                header.push(client.read_u8().await.unwrap());
            }
            assert!(header.starts_with(b"HTTP/1.1 200"));
            let _ = client.read_u8().await.unwrap();
        })
        .await
        .unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        let restored =
            tokio::time::timeout(Duration::from_secs(2), slots.clone().acquire_many_owned(4))
                .await
                .unwrap()
                .unwrap();
        drop(restored);
        assert_eq!(slots.available_permits(), 4);
    });
}

#[test]
fn temporary_media_refuses_a_different_device_peer() {
    crate::test_support::test_runtime().block_on(async {
        let fixture = Fixture::new();
        let media = MediaServer::start(
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::new(127, 0, 0, 2),
            fixture.sources(),
        )
        .await
        .unwrap();
        let mut stream = TcpStream::connect(media.address()).await.unwrap();
        let mut bytes = [0; 1];
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(1), stream.read(&mut bytes))
                .await
                .unwrap()
                .unwrap(),
            0
        );
        media.stop().await;
    });
}

#[test]
fn delivery_telemetry_excludes_head_options_refused_ranges_and_headers() {
    let fixture = Fixture::new();
    let sources = fixture.sources();
    let size = fs::metadata(&fixture.path).unwrap().len();
    let telemetry = Arc::new(crate::NetworkTelemetry::default());
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let server = MediaServer::start_observed(
                Ipv4Addr::LOCALHOST,
                Ipv4Addr::LOCALHOST,
                sources,
                Some(telemetry.clone()),
            )
            .await
            .unwrap();
            telemetry.confirm(0, "playing");
            for (method, headers) in [
                ("HEAD", ""),
                ("OPTIONS", ""),
                ("GET", "Range: bytes=999999999-\r\n"),
            ] {
                get(&server.urls()[0], method, headers).await;
                assert!(telemetry.snapshot().is_none());
            }
            get(&server.urls()[0], "GET", "").await;
            assert_eq!(telemetry.snapshot().unwrap()["bytesSent"], size);
            get(&server.urls()[0], "GET", "Range: bytes=1-9\r\n").await;
            assert_eq!(telemetry.snapshot().unwrap()["bytesSent"], size + 9);
            server.stop().await;
        });
}

#[test]
fn m4_audit_byte_range_units_preserve_case_insensitive_selected_original_delivery() {
    crate::test_support::test_runtime().block_on(async {
        let fixture = Fixture::new();
        let original = fs::read(&fixture.path).unwrap();
        let media = MediaServer::start(Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST, fixture.sources())
            .await
            .unwrap();
        let mut failures = Vec::new();
        for unit in ["bytes", "Bytes", "BYTES", "bYtEs"] {
            for (spec, start, length) in [
                ("1-9", 1, 9),
                ("-17", original.len() - 17, 17),
                ("12-", 12, original.len() - 12),
            ] {
                let value = format!("{unit}={spec}");
                let mut headers = HeaderMap::new();
                headers.insert("range", HeaderValue::from_str(&value).unwrap());
                let expected = crate::original::ByteRange {
                    start: start as u64,
                    length: length as u64,
                    partial: true,
                };
                if requested_range(&headers, original.len() as u64) != Ok(Some(expected)) {
                    failures.push(format!("shared policy refused valid {value}"));
                }
                let response = get(&media.urls()[0], "GET", &format!("Range: {value}\r\n")).await;
                let boundary = response
                    .windows(4)
                    .position(|bytes| bytes == b"\r\n\r\n")
                    .unwrap()
                    + 4;
                let header = String::from_utf8_lossy(&response[..boundary]);
                if !response.starts_with(b"HTTP/1.1 206")
                    || !header.contains(&format!(
                        "Content-Range: bytes {}-{}/{}\r\n",
                        start,
                        start + length - 1,
                        original.len()
                    ))
                    || response[boundary..] != original[start..start + length]
                {
                    failures.push(format!("HTTP refused or changed valid {value}: {header}"));
                }
            }
        }
        for value in [
            "byte=1-9",
            "bytesx=1-9",
            "BYTES=-0",
            "Bytes=9-1",
            "BYTES=18446744073709551616-",
            "Bytes=0-1,4-5",
        ] {
            let mut headers = HeaderMap::new();
            headers.insert("range", HeaderValue::from_str(value).unwrap());
            if requested_range(&headers, original.len() as u64) != Ok(None) {
                failures.push(format!("shared policy relaxed invalid {value}"));
            }
            if !get(&media.urls()[0], "GET", &format!("Range: {value}\r\n"))
                .await
                .starts_with(b"HTTP/1.1 416")
            {
                failures.push(format!("HTTP relaxed invalid {value}"));
            }
        }
        for value in ["BYTES=1-9", "BYTES=-0"] {
            let head = get(&media.urls()[0], "HEAD", &format!("Range: {value}\r\n")).await;
            if !head.starts_with(b"HTTP/1.1 200")
                || !head.ends_with(b"\r\n\r\n")
                || !String::from_utf8_lossy(&head)
                    .contains(&format!("Content-Length: {}\r\n", original.len()))
                || String::from_utf8_lossy(&head).contains("Content-Range:")
            {
                failures.push(format!("HEAD changed its whole-file policy for {value}"));
            }
        }
        let mut headers = HeaderMap::new();
        headers.insert("range", HeaderValue::from_static("BYTES=1-9"));
        headers.insert("if-range", HeaderValue::from_static("\"old-entity\""));
        if requested_range(&headers, original.len() as u64)
            != Ok(Some(crate::original::ByteRange {
                start: 0,
                length: original.len() as u64,
                partial: false,
            }))
        {
            failures.push("If-Range changed its full-file fallback".into());
        }
        let fallback = get(
            &media.urls()[0],
            "GET",
            "Range: BYTES=1-9\r\nIf-Range: \"old-entity\"\r\n",
        )
        .await;
        let boundary = fallback
            .windows(4)
            .position(|bytes| bytes == b"\r\n\r\n")
            .unwrap()
            + 4;
        if !fallback.starts_with(b"HTTP/1.1 200") || fallback[boundary..] != original {
            failures.push("HTTP If-Range changed its full-file fallback".into());
        }
        let wrong = media.urls()[0]
            .rsplit_once('/')
            .unwrap()
            .0
            .rsplit_once('/')
            .unwrap()
            .0
            .to_string()
            + "/wrong/0";
        if !get(&wrong, "GET", "Range: BYTES=1-9\r\n")
            .await
            .starts_with(b"HTTP/1.1 404")
        {
            failures.push("Range bypassed the selected capability".into());
        }
        media.stop().await;
        assert_eq!(fs::read(&fixture.path).unwrap(), original);
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}
