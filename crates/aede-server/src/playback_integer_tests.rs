use super::*;
use crate::accounts_test_support::{Fixture, login};
use crate::playback_test_support::{ServerFrame, install_wav, upgraded_socket};
use crate::test_support::{start_server, test_runtime};
use aede_audio::integer_transport::{Context, Receiver, start_request};
use serde_json::json;
#[test]
fn integer_start_requires_one_original_source_without_processing_or_clock_conversion() {
    let good = start_request("track:example", true, 2000).unwrap();
    assert!(Start::parse(&good).unwrap().integer_pcm);
    for (key, value) in [
        ("sample_rate", json!(48000)),
        ("normalize", json!("album")),
        ("client_dsp", json!(true)),
        ("bass", json!(1)),
        ("dsd_output", json!("dop")),
        ("assume_alac_layout", json!(true)),
        ("dsd_pcm_rate", json!(88200)),
        ("profile", json!("saved")),
        ("pcm_encoding", json!("s32le_v2")),
        ("pcm_encoding", json!(null)),
    ] {
        let mut changed: serde_json::Value = serde_json::from_str(&good).unwrap();
        changed[key] = value;
        assert!(Start::parse(&changed.to_string()).is_err(), "{key}");
    }
    let mut queue: serde_json::Value = serde_json::from_str(&good).unwrap();
    queue.as_object_mut().unwrap().remove("track");
    queue["tracks"] = json!(["track:example"]);
    assert!(Start::parse(&queue.to_string()).is_err());
}

#[test]
fn integer_seek_distinguishes_decoding_failure_from_a_verified_past_end_position() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        install_wav(&fixture, 8).await;
        for (name, broken, expected) in [
            ("valid.flac", false, "invalid_seek"),
            ("invalid.flac", true, "decode_failed"),
        ] {
            let installed =
                crate::playback_test_support::additional_flac(&fixture, name, broken).await;
            let original = std::fs::read(&installed.path).unwrap();
            let reader = IntegerFileDecoder::open(&installed.path).unwrap();
            let position_ms = (reader.total_frames().unwrap() * 1_000)
                .div_ceil(u64::from(reader.format().sample_rate()))
                + 1;
            drop(reader);
            let start =
                Start::parse(&start_request(&installed.reference, true, 1_000).unwrap()).unwrap();
            let (sources, catalog) = current_sources(&fixture.0, &start.references)
                .await
                .unwrap();
            let mut options = settings(catalog, fixture.0.data_dir.clone(), &start);
            options.first_position_ms = position_ms;
            let (mut output, worker) = spawn_producer(
                sources,
                options,
                std::sync::Arc::new(AtomicBool::new(false)),
            );

            let Some(ProducerEvent::Error(error)) = output.recv().await else {
                panic!("a refused seek must report its failure before publishing media");
            };
            assert_eq!(error.code, expected, "{name}");
            assert!(output.recv().await.is_none());
            worker.await.unwrap();
            assert_eq!(std::fs::read(&installed.path).unwrap(), original);
        }
    });
}

#[test]
fn integer_seek_refuses_a_source_changed_during_the_discarded_prefix() {
    use std::io::Write;

    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8_000).await;
        let start =
            Start::parse(&start_request(&installed.reference, true, 1_000).unwrap()).unwrap();
        let (sources, _) = current_sources(&fixture.0, &start.references)
            .await
            .unwrap();
        let source = &sources[0];
        let mut reader = IntegerFileDecoder::open(&installed.path).unwrap();
        let mut changed_file = std::fs::OpenOptions::new()
            .append(true)
            .open(&installed.path)
            .unwrap();
        let mut checks = 0;
        let result = seek_source(source, &mut reader, 10, || {
            checks += 1;
            if checks == 2 {
                // The buffered prefix is valid. Change the file after the first read.
                changed_file.write_all(&[0]).unwrap();
            }
            false
        });
        assert!(checks >= 2);
        assert!(
            matches!(result, Err(ProducerStop::Failed(failure)) if failure.code == "source_changed")
        );
    });
}

#[test]
fn authenticated_integer_stream_respects_partial_ack_windows_and_complete_history() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 16000).await;
        let original = std::fs::read(&installed.path).unwrap();
        let expected: Vec<i32> = original[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i32::from(i16::from_le_bytes(*b)))
            .collect();
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        socket.send_text(&start_request(&installed.reference, false, 1000).unwrap());
        let format = match socket.next() {
            ServerFrame::Text(v) => v,
            _ => panic!("format"),
        };
        assert_eq!(format["encoding"], ENCODING);
        for field in ["index", "start_frame", "occurrence"] {
            assert!(format.get(field).is_none());
        }
        let mut receiver =
            Receiver::new(Context::from_format(&format, &installed.reference, 0).unwrap()).unwrap();
        let mut actual = Vec::new();
        let mut verified = false;
        loop {
            match socket.next() {
                ServerFrame::Binary(bytes) => {
                    actual.extend(receiver.receive(&bytes).unwrap());
                    socket.send_text(&json!({"type":"ack","frames":receiver.frames()}).to_string());
                }
                ServerFrame::Text(v) if v["type"] == "eof" => {
                    receiver.finish(&v).unwrap();
                    verified = receiver.verified();
                }
                ServerFrame::Text(v) if v["type"] == "recorded" => {
                    assert_eq!(v["completed"], true);
                    assert_eq!(v["ms_played"], 2000);
                    break;
                }
                other => panic!("unexpected frame: {}", matches!(other, ServerFrame::Close)),
            }
        }
        assert!(verified);
        assert_eq!(actual, expected);
        assert_eq!(std::fs::read(&installed.path).unwrap(), original);
        server.abort();
    });
}
#[test]
fn authenticated_native_32_bit_flac_and_wave_keep_original_low_bits() {
    test_runtime().block_on(async {
        for extension in ["wav", "flac"] {
            let fixture = Fixture::new();
            let installed = install_wav(&fixture, 16000).await;
            let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../aede-audio/tests/fixtures/integer32");
            let source = std::fs::read(assets.join(format!("pcm32-2ch.{extension}"))).unwrap();
            std::fs::write(&installed.path, &source).unwrap();
            let wave = std::fs::read(assets.join("pcm32-2ch.wav")).unwrap();
            let expected: Vec<i32> = wave[44..]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| i32::from_le_bytes(*b))
                .collect();
            let metadata = std::fs::metadata(&installed.path).unwrap();
            {
                let mut guard = fixture.0.catalog.write().await;
                let catalog = guard.as_mut().unwrap();
                let file = &mut catalog.files[0];
                file.size = metadata.len();
                file.mtime = aede_core::clock::mtime_seconds(&metadata);
                file.properties.sample_rate = Some(96000);
                file.properties.channels = Some(2);
                file.properties.bit_depth = Some(32);
                file.properties.duration_ms = Some(44);
                catalog.file_mtime_subseconds.insert(
                    file.path.clone(),
                    aede_core::clock::mtime_subseconds(&metadata),
                );
            }
            let (address, server) = start_server(fixture.0.clone()).await;
            let token = login(address, "alice");
            let mut socket = upgraded_socket(address, &token);
            socket.send_text(&start_request(&installed.reference, false, 1000).unwrap());
            let format = match socket.next() {
                ServerFrame::Text(v) => v,
                _ => panic!("format"),
            };
            let context = Context::from_format(&format, &installed.reference, 0).unwrap();
            let output = aede_audio::exact_output::ExactOutputFormat::new(
                context.format().sample_rate(),
                context.format().layout(),
                aede_audio::exact_output::ExactSampleRepresentation::Signed32Le,
                Some(32),
            )
            .unwrap();
            let mut receiver =
                aede_audio::integer_transport::ExactReceiver::new(context, output, 0).unwrap();
            let mut actual = Vec::new();
            let mut encoded = Vec::new();
            loop {
                match socket.next() {
                    ServerFrame::Binary(bytes) => {
                        receiver
                            .receive(&bytes, |b| {
                                actual.extend_from_slice(b.samples);
                                encoded.extend_from_slice(b.encoded);
                                Ok(())
                            })
                            .unwrap();
                        socket.send_text(
                            &json!({"type":"ack","frames":receiver.submitted_frames()}).to_string(),
                        );
                    }
                    ServerFrame::Text(v) if v["type"] == "eof" => {
                        receiver
                            .finish(&v, |b| {
                                assert!(b.spans[0].complete);
                                Ok(())
                            })
                            .unwrap();
                        break;
                    }
                    _ => panic!("integer source failed"),
                }
            }
            assert_eq!(actual, expected);
            assert_eq!(
                encoded,
                expected
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect::<Vec<_>>()
            );
            assert!(receiver.verified());
            assert_eq!(std::fs::read(&installed.path).unwrap(), source);
            drop(socket);
            server.abort();
        }
    });
}

#[test]
fn integer_seek_restarts_a_new_bound_epoch_without_certifying_the_discarded_prefix() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 24000).await;
        let raw = std::fs::read(&installed.path).unwrap();
        let expected: Vec<i32> = raw[44 + 10000 * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i32::from(i16::from_le_bytes(*b)))
            .collect();
        let (address, server) = start_server(fixture.0.clone()).await;
        let token = login(address, "alice");
        let mut socket = upgraded_socket(address, &token);
        socket.send_text(&start_request(&installed.reference, true, 1000).unwrap());
        let ServerFrame::Text(queue) = socket.next() else {
            panic!("expected the interactive queue");
        };
        assert_eq!(queue["type"], "queue");
        let occurrence = queue["current_occurrence"].as_u64().unwrap();
        let first = loop {
            if let ServerFrame::Text(v) = socket.next()
                && v["type"] == "format"
            {
                break v;
            }
        };
        assert_eq!(first["occurrence"], occurrence);
        assert_eq!(first["index"], 0);
        assert_eq!(first["start_frame"], 0);
        let mut old =
            Receiver::new(Context::from_format(&first, &installed.reference, 0).unwrap()).unwrap();
        loop {
            if let ServerFrame::Binary(bytes) = socket.next() {
                old.receive(&bytes).unwrap();
                break;
            }
        }
        socket.send_text(
            &json!({"type":"seek","epoch":0,"frames":80,"position_ms":1250}).to_string(),
        );
        loop {
            if let ServerFrame::Text(v) = socket.next() {
                assert_ne!(v["type"], "error", "{v}");
                if v["type"] == "reset" {
                    assert_eq!(v["epoch"], 1);
                    assert_eq!(v["current_occurrence"], occurrence);
                    break;
                }
            }
        }
        assert!(!old.verified());
        socket.send_text(&json!({"type":"reset_ack","epoch":1}).to_string());
        let format = loop {
            if let ServerFrame::Text(v) = socket.next() {
                assert_ne!(v["type"], "error", "{v}");
                if v["type"] == "format" {
                    break v;
                }
            }
        };
        assert_eq!(format["occurrence"], occurrence);
        assert_eq!(format["index"], 0);
        assert_eq!(format["start_frame"], 0);
        assert_eq!(format["position_ms"], 1250);
        let ctx = Context::from_format(&format, &installed.reference, 1).unwrap();
        assert_eq!(ctx.first_source_frame(), 10000);
        let mut receiver = Receiver::new(ctx).unwrap();
        let mut actual = Vec::new();
        loop {
            match socket.next() {
                ServerFrame::Binary(bytes) => {
                    actual.extend(receiver.receive(&bytes).unwrap());
                    socket.send_text(
                        &json!({"type":"ack","epoch":1,"frames":receiver.frames()}).to_string(),
                    );
                }
                ServerFrame::Text(v) if v["type"] == "eof" => {
                    receiver.finish(&v).unwrap();
                    break;
                }
                ServerFrame::Text(v) => assert_ne!(v["type"], "error", "{v}"),
                ServerFrame::Close => panic!("closed before exact EOF"),
            }
        }
        assert_eq!(actual, expected);
        assert!(receiver.verified());
        loop {
            match socket.next() {
                ServerFrame::Text(v) if v["type"] == "recorded" => {
                    assert!(v.get("epoch").is_none());
                    receiver.context().validate_recorded(&v).unwrap();
                    break;
                }
                ServerFrame::Text(v) => assert_ne!(v["type"], "error", "{v}"),
                _ => panic!("closed before scoped history receipt"),
            }
        }
        drop(socket);
        server.abort();
    });
}
