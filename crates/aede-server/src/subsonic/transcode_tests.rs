use super::*;
use crate::subsonic::test_support::{key, request};

fn mp3_audio_bitrates(bytes: &[u8]) -> Vec<u32> {
    let mut at = if bytes.starts_with(b"ID3") {
        10 + bytes[6..10]
            .iter()
            .fold(0_usize, |size, byte| size * 128 + usize::from(*byte & 127))
    } else {
        0
    };
    let mut bitrates = Vec::new();
    while at < bytes.len() {
        let header = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(header >> 21, 0x7ff);
        let version = (header >> 19) & 3;
        assert_ne!(version, 1);
        assert_eq!((header >> 17) & 3, 1, "MPEG Layer III");
        let index = ((header >> 12) & 15) as usize;
        assert!((1..15).contains(&index));
        let bitrate = if version == 3 {
            [
                0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
            ][index]
        } else {
            [
                0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0,
            ][index]
        };
        let rate = [44100, 48000, 32000][((header >> 10) & 3) as usize]
            / match version {
                3 => 1,
                2 => 2,
                _ => 4,
            };
        let length = ((if version == 3 { 144000 } else { 72000 }) * bitrate / rate
            + ((header >> 9) & 1)) as usize;
        let frame = &bytes[at..at + length];
        let mono = (header >> 6) & 3 == 3;
        let side = if version == 3 {
            if mono { 17 } else { 32 }
        } else if mono {
            9
        } else {
            17
        };
        let info = 4 + if header & (1 << 16) == 0 { 2 } else { 0 } + side;
        // The metadata-only Info frame can use a larger bitrate to fit its
        // gapless inventory; it does not define the coded audio's CBR bitrate.
        if !matches!(frame.get(info..info + 4), Some(b"Info" | b"Xing")) {
            bitrates.push(bitrate);
        }
        at += length;
    }
    assert_eq!(at, bytes.len());
    assert!(!bitrates.is_empty());
    bitrates
}

#[test]
fn a_missing_encoder_refuses_compressed_http_without_falling_back_or_changing_sources() {
    const CHILD: &str = "AEDE_TEST_SUBSONIC_ENCODER_ABSENT";
    if std::env::var_os(CHILD).is_none() {
        let fixture = crate::accounts_test_support::Fixture::new();
        let empty = fixture.0.data_dir.join("empty-path");
        let completed = fixture.0.data_dir.join("child-completed");
        std::fs::create_dir(&empty).unwrap();
        let name = format!(
            "{}::a_missing_encoder_refuses_compressed_http_without_falling_back_or_changing_sources",
            module_path!().split_once("::").unwrap().1
        );
        let mut child = Process(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &name, "--nocapture"])
                .env(CHILD, &completed)
                .env("PATH", &empty)
                .current_dir(&empty)
                .spawn()
                .unwrap(),
        );
        let started = Instant::now();
        loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                assert!(
                    status.success(),
                    "isolated missing-encoder check failed: {status}"
                );
                assert!(
                    completed.exists(),
                    "isolated check must execute its selected test"
                );
                return;
            }
            if started.elapsed() > Duration::from_secs(20) {
                let _ = child.0.kill();
                let _ = child.0.wait();
                panic!("isolated missing-encoder check timed out");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let runtime = crate::test_support::test_runtime();
    let fixture = crate::accounts_test_support::Fixture::new();
    let installed = runtime.block_on(crate::playback_test_support::install_wav(&fixture, 400));
    let original = std::fs::read(&installed.path).unwrap();
    let token = key(&fixture, "alice");
    let id = crate::subsonic::opaque_id(
        fixture.0.catalog.try_read().unwrap().as_ref().unwrap(),
        aede_core::model::EntityKind::Track,
        0,
    )
    .unwrap();
    let user_path = aede_core::user::user_path(&fixture.0.data_dir);
    let original_user = std::fs::read(&user_path).ok();
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    for format in ["mp3", "aac"] {
        let (status, _, bytes) = request(
            address,
            "GET",
            &format!("/rest/stream?apiKey={token}&v=1.16.1&c=test&id={id}&format={format}&f=json"),
            "",
            "",
        );
        assert_eq!(status, 200);
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["subsonic-response"]["status"], "failed");
        assert!(
            value["subsonic-response"]["error"]["message"]
                .as_str()
                .unwrap()
                .contains("FFmpeg")
        );
    }
    for operation in ["stream", "download"] {
        let (status, _, bytes) = request(
            address,
            "GET",
            &format!("/rest/{operation}?apiKey={token}&v=1.16.1&c=test&id={id}&format=raw"),
            "",
            "",
        );
        assert_eq!(status, 200);
        assert_eq!(bytes, original);
    }
    assert_eq!(std::fs::read(&installed.path).unwrap(), original);
    assert_eq!(std::fs::read(&user_path).ok(), original_user);
    server.abort();
    std::fs::write(
        std::path::PathBuf::from(std::env::var_os(CHILD).unwrap()),
        b"checked",
    )
    .unwrap();
}

#[cfg(unix)]
#[test]
fn encoder_failure_and_cancellation_reap_the_process_and_discard_its_private_partial_file() {
    use std::os::unix::fs::PermissionsExt;
    let runtime = crate::test_support::test_runtime();
    for cancelled in [false, true] {
        let fixture = crate::accounts_test_support::Fixture::new();
        let installed = runtime.block_on(crate::playback_test_support::install_wav(&fixture, 400));
        let original = std::fs::read(&installed.path).unwrap();
        let expected = aede_core::user::PlaybackSource::from_metadata(
            &std::fs::metadata(&installed.path).unwrap(),
        )
        .unwrap();
        let pcm = aede_core::playback::network::render(
            &installed.path,
            &expected,
            aede_core::playback::network::PlaybackProfile::neutral(),
            aede_core::playback::network::MAX_RENDITION_BYTES,
            || Ok(()),
        )
        .unwrap();
        let program = fixture.0.data_dir.join("encoder.sh");
        let marker = fixture.0.data_dir.join("encoder-started");
        let terminal = if cancelled {
            "exec /bin/sleep 5"
        } else {
            "exit 7"
        };
        // Publish the marker only after the partial output and its path exist.
        // Cancellation can kill the child as soon as the marker is visible.
        let script = format!(
            "#!/bin/sh\n\
             set -e\n\
             for output in \"$@\"; do :; done\n\
             printf partial > \"$output\"\n\
             marker=\"${{0%/*}}/encoder-started\"\n\
             printf '%s' \"$output\" > \"$marker.tmp\"\n\
             mv \"$marker.tmp\" \"$marker\"\n\
             {terminal}\n"
        );
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let started = Instant::now();
        let result = encode_with_program(&pcm, Options::new("mp3", 64).unwrap(), &program, || {
            if cancelled && marker.exists() {
                Err("captured playback authorization was revoked".into())
            } else {
                Ok(())
            }
        });
        let error = result
            .err()
            .expect("partial encoder output cannot become a rendition");
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(error.contains(if cancelled {
            "revoked"
        } else {
            "encoding failed"
        }));
        let output = std::path::PathBuf::from(std::fs::read_to_string(&marker).unwrap());
        assert!(!output.exists());
        let output_dir = output.parent().expect("encoder published its output path");
        assert!(!output_dir.exists());
        assert_eq!(std::fs::read(&installed.path).unwrap(), original);
        assert!(!aede_core::user::user_path(&fixture.0.data_dir).exists());
    }
}

#[test]
fn compressed_streams_honor_formats_and_bitrate_caps_without_replacing_originals() {
    if aede_core::ffmpeg::find().is_none() {
        assert_ne!(std::env::var("AEDE_REQUIRE_FFMPEG").as_deref(), Ok("1"));
        eprintln!("skipped: optional ffmpeg encoder is not installed");
        return;
    }
    let runtime = crate::test_support::test_runtime();
    let fixture = crate::accounts_test_support::Fixture::new();
    let installed = runtime.block_on(crate::playback_test_support::install_wav_at_rate(
        &fixture, 4410, 1, 44100,
    ));
    let source_bytes = std::fs::read(&installed.path).unwrap();
    let token = key(&fixture, "alice");
    let id = crate::subsonic::opaque_id(
        fixture.0.catalog.try_read().unwrap().as_ref().unwrap(),
        aede_core::model::EntityKind::Track,
        0,
    )
    .unwrap();
    let user_path = aede_core::user::user_path(&fixture.0.data_dir);
    let before_user = std::fs::read(&user_path).ok();
    let (address, server) = runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
    let mut failures = Vec::new();
    for (query, mime, extension) in [
        ("format=mp3&maxBitRate=64", "audio/mpeg", "mp3"),
        ("format=aac&maxBitRate=96", "audio/aac", "aac"),
        ("maxBitRate=64", "audio/mpeg", "mp3"),
        ("format=mp3&maxBitRate=150", "audio/mpeg", "mp3"),
        ("format=mp3&maxBitRate=0", "audio/mpeg", "mp3"),
    ] {
        let url = format!("/rest/stream?apiKey={token}&v=1.16.1&c=test&id={id}&f=json&{query}");
        let (status, headers, bytes) = request(address, "GET", &url, "", "");
        if status != 200
            || !headers
                .lines()
                .any(|line| line.eq_ignore_ascii_case(&format!("content-type: {mime}")))
        {
            failures.push(format!(
                "{query}: expected binary {mime}, got HTTP {status} {headers}, {}",
                String::from_utf8_lossy(&bytes)
            ));
            continue;
        }
        assert!(!bytes.is_empty());
        assert_ne!(bytes, source_bytes);
        assert!(
            headers
                .to_ascii_lowercase()
                .contains("cache-control: no-store")
        );
        assert!(
            headers
                .to_ascii_lowercase()
                .contains(&format!("content-length: {}", bytes.len()))
        );
        let encoded = fixture.0.data_dir.join(format!("response.{extension}"));
        std::fs::write(&encoded, &bytes).unwrap();
        let tags = aede_core::tags::read(&encoded).unwrap();
        assert_eq!(
            tags.properties.codec,
            if extension == "mp3" { "mp3" } else { "aac" }
        );
        if extension == "mp3" {
            let bitrates = mp3_audio_bitrates(&bytes);
            let cap = query
                .split("maxBitRate=")
                .nth(1)
                .unwrap()
                .parse::<u32>()
                .unwrap();
            assert!(
                cap == 0 || bitrates.iter().all(|bitrate| *bitrate <= cap),
                "coded MPEG audio: {bitrates:?}; whole-file/container estimate: {:?}; cap: {cap}",
                tags.properties.bitrate_kbps
            );
            if cap == 64 {
                assert!(bitrates.iter().all(|bitrate| *bitrate == 64));
            }
        }
        let mut decoder = aede_core::playback::decoder::FileDecoder::open_native(&encoded).unwrap();
        let mut samples = vec![0.; 4096 * usize::from(decoder.channels())];
        let mut frames = 0;
        loop {
            let count = decoder.read_frames(&mut samples).unwrap();
            frames += count;
            if count == 0 {
                break;
            }
        }
        assert!(frames > 0);
        let (status, _, slice) = request(address, "GET", &url, "Range: bytes=7-35\r\n", "");
        assert_eq!(status, 206);
        assert_eq!(slice, bytes[7..36]);
    }
    for operation in ["stream", "download"] {
        let (status, headers, bytes) = request(
            address,
            "GET",
            &format!("/rest/{operation}?apiKey={token}&v=1.16.1&c=test&id={id}&format=raw"),
            "",
            "",
        );
        assert_eq!(status, 200);
        assert!(
            headers
                .to_ascii_lowercase()
                .contains("content-type: audio/wav")
        );
        assert_eq!(bytes, source_bytes);
    }
    assert_eq!(std::fs::read(&installed.path).unwrap(), source_bytes);
    assert_eq!(std::fs::read(&user_path).ok(), before_user);
    server.abort();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn incompatible_mp3_caps_and_clocks_refuse_instead_of_silently_exceeding_or_resampling() {
    let runtime = crate::test_support::test_runtime();
    for rate in [44100, 48000, 96000] {
        let fixture = crate::accounts_test_support::Fixture::new();
        let installed = runtime.block_on(crate::playback_test_support::install_wav_at_rate(
            &fixture, 4410, 1, rate,
        ));
        let original = std::fs::read(&installed.path).unwrap();
        let token = key(&fixture, "alice");
        let id = crate::subsonic::opaque_id(
            fixture.0.catalog.try_read().unwrap().as_ref().unwrap(),
            aede_core::model::EntityKind::Track,
            0,
        )
        .unwrap();
        let (address, server) =
            runtime.block_on(crate::test_support::start_server(fixture.0.clone()));
        for cap in [8, 16, 24, 0] {
            if cap == 0 && rate != 96000 {
                continue;
            }
            let (status, _, bytes) = request(
                address,
                "GET",
                &format!(
                    "/rest/stream?apiKey={token}&v=1.16.1&c=test&id={id}&format=mp3&maxBitRate={cap}&f=json"
                ),
                "",
                "",
            );
            assert_eq!(status, 200);
            let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(
                value["subsonic-response"]["status"], "failed",
                "rate={rate}, cap={cap}"
            );
            assert!(
                value["subsonic-response"]["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("MP3")
            );
        }
        assert_eq!(std::fs::read(&installed.path).unwrap(), original);
        assert!(!aede_core::user::user_path(&fixture.0.data_dir).exists());
        server.abort();
    }
}
