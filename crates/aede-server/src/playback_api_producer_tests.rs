use super::*;
use aede_dsp::Dsp;
use std::io::Write;

use crate::accounts_test_support::Fixture;
use crate::playback_test_support::{additional_flac, install_wav, legacy_pcm};
use crate::test_support::test_runtime;

async fn producer_events(
    fixture: &Fixture,
    references: &[&str],
    position_ms: u64,
    interactive: bool,
) -> Vec<ProducerEvent> {
    producer_events_with_channels(fixture, references, position_ms, interactive, None).await
}
async fn producer_events_with_channels(
    fixture: &Fixture,
    references: &[&str],
    position_ms: u64,
    interactive: bool,
    pre: Option<std::sync::Arc<aede_dsp::multichannel::Profile>>,
) -> Vec<ProducerEvent> {
    let references: Vec<_> = references
        .iter()
        .map(|reference| EntityRef::parse_token(reference).unwrap())
        .collect();
    let (sources, catalog) = current_sources(&fixture.0, &references).await.unwrap();
    let settings = ProducerSettings {
        prepared_album: None,
        album_client: false,
        pre_downmix: pre.clone(),
        native_channels: false,
        integer_pcm: false,
        float64: false,
        transport_epoch: 0,
        pcm_window_ms: 1000,
        target_lufs: -18.,
        dsd_pcm_rate: 88200,
        assume_alac_layout: false,
        client_dsp: pre.is_some(),
        queue: pre.is_none(),
        dsd_output: DsdOutput::Pcm,
        output_rate: Some(8_000),
        tone: ToneControls::new(0.0, 0.0).unwrap(),
        normalize: Mode::Off,
        normalization_catalog: catalog,
        data_dir: fixture.0.data_dir.clone(),
        first_position_ms: position_ms,
        first_position_samples: None,
        interactive,
    };
    let (mut receiver, worker) = spawn_producer(
        sources,
        settings,
        std::sync::Arc::new(AtomicBool::new(false)),
    );
    let mut events = Vec::new();
    while let Some(event) = receiver.recv().await {
        events.push(event);
    }
    worker.await.unwrap();
    events
}

#[test]
fn remote_seek_discards_only_the_first_source_prefix_and_reports_its_actual_position() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 4_000).await;
        let events = producer_events(
            &fixture,
            &[&installed.reference, &installed.reference],
            125,
            true,
        )
        .await;
        let mut audio = Vec::new();
        let mut starts = Vec::new();
        let mut ends = Vec::new();
        for event in events {
            match event {
                ProducerEvent::Preparing => panic!("legacy producer must not prepare loudness"),
                ProducerEvent::Format(format) => assert_eq!(format.position_ms, Some(125)),
                ProducerEvent::Track(track) => starts.push(track),
                ProducerEvent::TrackEnd(track) => ends.push(track),
                ProducerEvent::Audio { bytes, .. } => audio.extend_from_slice(&bytes),
                ProducerEvent::Eof { frames, .. } => assert_eq!(frames, 7_000),
                ProducerEvent::Error(failure) => panic!("unexpected failure: {}", failure.code),
            }
        }
        assert_eq!(starts.len(), 2);
        assert_eq!(starts[0].start_frame, 0);
        assert_eq!(starts[0].position_ms, Some(125));
        assert_eq!(starts[1].start_frame, 3_000);
        assert_eq!(starts[1].position_ms, Some(0));
        assert_eq!(ends.len(), 2);
        assert_eq!(ends[0].end_frame, 3_000);
        assert_eq!(ends[1].end_frame, 7_000);
        let mut source = PcmTrack::open(&installed.path).unwrap();
        let mut full = Vec::new();
        while let Some(block) = source.read_block(|_| Ok::<(), Infallible>(())).unwrap() {
            full.extend(legacy_pcm(block.samples));
        }
        let mut expected = full[1_000 * 4..].to_vec();
        expected.extend_from_slice(&full);
        assert_eq!(audio, expected, "skipped PCM never enters output or DSP");
    });
}

#[test]
fn remote_seek_refuses_cue_boundaries_retimed_after_opening_the_track() {
    let fixture = Fixture::new();
    let music = fixture.0.data_dir.join("cue");
    std::fs::create_dir(&music).unwrap();
    let path = music.join("programme.ape");
    let cue = music.join("programme.cue");
    let original = include_bytes!("../../aede-audio/tests/fixtures/native-extra/ramp.ape");
    std::fs::write(&path, original).unwrap();
    let sheet = concat!(
        "TITLE \"Example Edition\"\nPERFORMER \"Example Artist\"\nFILE \"programme.ape\" WAVE\n",
        "TRACK 01 AUDIO\nTITLE \"First\"\nINDEX 01 00:00:00\n",
        "TRACK 02 AUDIO\nTITLE \"Second\"\nINDEX 01 00:01:00\n",
    );
    std::fs::write(&cue, sheet).unwrap();
    let (catalog, report) =
        aede_core::scan::scan(&[music], None, &Default::default(), |_| {}).unwrap();
    assert!(report.failures.is_empty(), "{report:?}");
    let track = catalog
        .tracks
        .iter()
        .find(|track| track.image_member.as_deref() == Some("cue-track-01"))
        .unwrap();
    let reference = EntityRef::of(&catalog, EntityKind::Track, track.id).unwrap();
    let source = source_from_catalog(&catalog, &reference).unwrap();
    let open = || {
        PcmTrack::open_catalogue_stereo_cancellable(
            &source.path,
            source.sacd,
            source.image_member.as_ref(),
            Default::default(),
            Default::default(),
            || false,
        )
        .unwrap()
    };

    let mut track = open();
    let position = seek_source(&source, &mut track, 500, || false);
    assert!(matches!(position, Ok(position) if position.frames == 22_050));

    let mut track = open();
    let mut retimed = false;
    let result = seek_source(&source, &mut track, 500, || {
        if !retimed {
            std::fs::write(&cue, sheet.replace("00:01:00", "00:01:01")).unwrap();
            retimed = true;
        }
        false
    });
    assert!(matches!(
        result,
        Err(ProducerStop::Failed(failure)) if failure.code == "source_changed"
    ));
    assert_eq!(std::fs::read(path).unwrap(), original);
}

#[test]
fn remote_seek_keeps_fractional_source_time_and_uses_decoded_eof_after_conversion() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let mut wav = crate::playback_test_support::wav_bytes(441);
        wav[24..28].copy_from_slice(&44_100_u32.to_le_bytes());
        wav[28..32].copy_from_slice(&88_200_u32.to_le_bytes());
        let input = fixture.0.data_dir.join("fractional-seek.wav");
        std::fs::write(&input, &wav).unwrap();
        let (source, references) = crate::playback_test_support::install_native_fixture(
            &fixture,
            input,
            "fractional-seek.wav",
        )
        .await;
        let token = references[0].as_str();
        let reference = EntityRef::parse_token(token).unwrap();
        let (sources, _) = current_sources(&fixture.0, &[reference]).await.unwrap();
        let mut timeline = ListeningTimeline::default();
        let mut output_rate = 0;
        let mut sent = 0;
        for event in producer_events(&fixture, &[token], 1, true).await {
            match event {
                ProducerEvent::Format(format) => {
                    assert_eq!(
                        format.position_ms,
                        Some(0),
                        "44 source frames start before 1 ms"
                    );
                    output_rate = format.sample_rate;
                }
                ProducerEvent::Track(track) => {
                    assert_eq!(track.position_ms, Some(0));
                    assert!(
                        serde_json::to_value(&track)
                            .unwrap()
                            .get("source_position")
                            .is_none()
                    );
                    timeline
                        .begin(&track, sent, output_rate, None, &sources)
                        .unwrap();
                }
                ProducerEvent::Audio { frames, .. } => sent += frames,
                ProducerEvent::TrackEnd(track) => {
                    assert!(
                        serde_json::to_value(&track)
                            .unwrap()
                            .get("source_end")
                            .is_none()
                    );
                    timeline.end(&track, sent).unwrap();
                }
                ProducerEvent::Eof { frames, .. } => assert_eq!(frames, sent),
                ProducerEvent::Preparing => panic!("unexpected preparation"),
                ProducerEvent::Error(error) => panic!("unexpected failure: {}", error.code),
            }
        }
        assert_eq!(output_rate, 8_000);
        assert!(sent > 9);
        assert_eq!(timeline.cursor(9), Some((0, 2, false)));
        let listen = timeline.listens(9, &sources).remove(0);
        assert_eq!(listen.ms_played, 1);
        assert_eq!(listen.position_ms, 2);
        assert_eq!(listen.heard, [[997, 2122]]);
        let complete = timeline.coverage(sent, &sources).remove(0);
        assert_eq!(complete.heard, [[997, 10_000]]);
        assert_eq!(complete.end_us, Some(10_000));
        assert_eq!(std::fs::read(source).unwrap(), wav);
    });
}

#[test]
fn remote_seek_accepts_exact_eof_but_refuses_a_position_beyond_decoded_audio() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 4_000).await;
        let events = producer_events(&fixture, &[&installed.reference], 500, true).await;
        let mut starts = 0;
        let mut ends = 0;
        let mut eof = 0;
        for event in events {
            match event {
                ProducerEvent::Preparing => panic!("legacy producer must not prepare loudness"),
                ProducerEvent::Format(format) => assert_eq!(format.position_ms, Some(500)),
                ProducerEvent::Track(track) => {
                    starts += 1;
                    assert_eq!(track.position_ms, Some(500));
                    assert_eq!(track.start_frame, 0);
                }
                ProducerEvent::TrackEnd(track) => {
                    ends += 1;
                    assert_eq!(track.end_frame, 0);
                }
                ProducerEvent::Eof { frames, .. } => {
                    eof += 1;
                    assert_eq!(frames, 0);
                }
                ProducerEvent::Audio { .. } => panic!("an EOF seek must emit no audio"),
                ProducerEvent::Error(failure) => panic!("unexpected failure: {}", failure.code),
            }
        }
        assert_eq!((starts, ends, eof), (1, 1, 1));
        let events = producer_events(&fixture, &[&installed.reference], 501, true).await;
        assert_eq!(events.len(), 1, "invalid seek fails before any new format");
        assert!(matches!(
            events.first(),
            Some(ProducerEvent::Error(failure)) if failure.code == "invalid_seek"
        ));
    });
}

#[test]
fn remote_seek_does_not_bypass_decoded_flac_md5_errors_in_the_discarded_prefix() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        install_wav(&fixture, 8).await;
        let installed = additional_flac(&fixture, "incorrect-md5.flac", true).await;
        let events = producer_events(&fixture, &[&installed.reference], 60_000, true).await;
        assert_eq!(events.len(), 1);
        assert!(matches!(
            events.first(),
            Some(ProducerEvent::Error(failure)) if failure.code == "decode_failed"
        ));
    });
}

#[test]
fn finite_legacy_production_keeps_position_metadata_absent() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 8).await;
        let events = producer_events(&fixture, &[&installed.reference], 0, false).await;
        let mut audio_frames = 0;
        let mut eof = None;
        for event in events {
            match event {
                ProducerEvent::Preparing => panic!("legacy producer must not prepare loudness"),
                ProducerEvent::Format(format) => {
                    assert_eq!(format.position_ms, None);
                    assert!(
                        serde_json::to_value(format)
                            .unwrap()
                            .get("position_ms")
                            .is_none()
                    );
                }
                ProducerEvent::Track(track) => {
                    assert_eq!(track.position_ms, None);
                    assert!(
                        serde_json::to_value(track)
                            .unwrap()
                            .get("position_ms")
                            .is_none()
                    );
                }
                ProducerEvent::Audio { frames, .. } => audio_frames += frames,
                ProducerEvent::Eof { frames, .. } => eof = Some(frames),
                ProducerEvent::TrackEnd(_) => {}
                ProducerEvent::Error(failure) => panic!("unexpected failure: {}", failure.code),
            }
        }
        assert_eq!(audio_frames, 8);
        assert_eq!(eof, Some(8));
    });
}

#[test]
fn peak_limited_normalization_keeps_the_tone_headroom_reserve() {
    let tone = ToneControls::new(6.0, 0.0).unwrap();
    let format = PcmFormat::new(48_000, 1).unwrap();
    for source_peak in [None, Some(1.0)] {
        let selected = GainPlan {
            gain_db: 10.0,
            source_peak,
            label: "test normalization",
            peak_label: "test peak",
        };
        let gain = output_gain(Some(selected), tone).ok().unwrap();
        assert_eq!(
            gain, -6.0,
            "the normalization cap must not consume the EQ reserve"
        );
        let mut dsp = Dsp::new(format);
        dsp.set_gain_db(gain, 0).unwrap();
        dsp.set_tone(tone).unwrap();
        let mut low_frequency = vec![0.95; 48_000];
        let stats = dsp.process_for_output(&mut low_frequency).unwrap();
        assert_eq!(
            stats.overfull_samples, 0,
            "reserved bass headroom avoids clipping"
        );
    }
    assert_eq!(output_gain(None, tone).ok(), Some(-6.0));
}

#[test]
fn native_alac_missing_layout_is_opt_in_and_confirmed_in_the_stream() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../aede-audio/tests/fixtures/native-alac/surround16.m4a");
        let (path, references) = crate::playback_test_support::install_native_fixture(&fixture, source, "alac.m4a").await;
        let reference = EntityRef::parse_token(&references[0]).unwrap();
        for enabled in [false, true] {
            let start = Start::parse(&serde_json::json!({
                "type":"start", "track": references[0], "normalize":"off", "assume_alac_layout":enabled,
            }).to_string()).unwrap();
            let (sources, catalog) = current_sources(&fixture.0, std::slice::from_ref(&reference)).await.unwrap();
            let (mut receiver, worker) = spawn_producer(sources, settings(catalog, fixture.0.data_dir.clone(), &start), std::sync::Arc::new(AtomicBool::new(false)));
            let mut audio = Vec::new();
            let mut format_seen = false;
            let mut ended = false;
            let mut refused = false;
            while let Some(event) = receiver.recv().await {
                match event {
                ProducerEvent::Preparing => panic!("legacy producer must not prepare loudness"),
                    ProducerEvent::Format(format) => {
                        assert!(enabled);
                        assert_eq!(format.assume_alac_layout, Some(true));
                        format_seen = true;
                    }
                    ProducerEvent::Audio { bytes, .. } => audio.extend_from_slice(&bytes),
                    ProducerEvent::Eof { .. } => ended = true,
                    ProducerEvent::Error(_) => refused = true,
                    _ => {}
                }
            }
            worker.await.unwrap();
            assert_eq!(refused, !enabled);
            assert_eq!(ended, enabled);
            assert_eq!(format_seen, enabled);
            if enabled {
                let mut expected = Vec::new();
                let mut track = PcmTrack::open_selected_stereo_with_options(&path, None, aede_audio::decode::DecodeOptions { assume_alac_layout: true }).unwrap();
                while let Some(block) = track.read_block(|_| Ok::<(), Infallible>(())).unwrap() {
                    expected.extend(legacy_pcm(block.samples));
                }
                assert!(!expected.is_empty());
                assert_eq!(audio, expected);
            } else {
                assert!(audio.is_empty());
            }
        }
    });
}

#[test]
fn selected_dsd_pcm_profiles_are_confirmed_before_native_audio_with_exact_frame_counts() {
    test_runtime().block_on(async {
        let fixture=Fixture::new();
        let source=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../aede-audio/tests/fixtures/sacd/dst-stereo.iso");
        let (_,references)=crate::playback_test_support::install_native_fixture(&fixture,source,"album.iso").await;
        let reference=EntityRef::parse_token(&references[0]).unwrap();
        for rate in [88200,176400,352800] {
            let start=Start::parse(&serde_json::json!({"type":"start","track":references[0],"normalize":"off","dsd_pcm_rate":rate}).to_string()).unwrap();
            let (sources,catalog)=current_sources(&fixture.0,std::slice::from_ref(&reference)).await.unwrap();
            let selection=sources[0].sacd.unwrap();
            let (mut receiver,worker)=spawn_producer(sources,settings(catalog,fixture.0.data_dir.clone(),&start),Arc::new(AtomicBool::new(false)));
            let mut bytes=0u64;let mut format_seen=false;let mut ended=false;
            while let Some(event)=receiver.recv().await {
                match event {
                ProducerEvent::Preparing => panic!("legacy producer must not prepare loudness"),
                    ProducerEvent::Format(format)=>{assert_eq!(format.dsd_pcm_rate,Some(rate));assert_eq!(format.sample_rate,rate);assert_eq!(format.channels,2);format_seen=true},
                    ProducerEvent::Audio{bytes:audio,..}=>{assert!(format_seen);bytes+=audio.len() as u64},
                    ProducerEvent::Eof{..}=>ended=true,
                    ProducerEvent::Error(error)=>panic!("DSD profile failed: {}",error.code),
                    _=>{}
                }
            }
            worker.await.unwrap();assert!(format_seen&&ended);
            assert_eq!(bytes,u64::from(selection.frames)*u64::from(rate)/75*2*4);
        }
    });
}

#[test]
fn dsd_clock_preferences_preserve_measured_headroom_for_ordinary_pcm() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = crate::playback_test_support::install_stereo_wav(&fixture, 800).await;
        let reference = EntityRef::parse_token(&installed.reference).unwrap();
        let (sources, mut catalog) = current_sources(&fixture.0, std::slice::from_ref(&reference)).await.unwrap();
        let mut source_data = aede_core::json::Json::obj();
        source_data.set("format", "WAV".into());
        catalog.analyses.push(aede_core::analysis::FileAnalysis {
            path: sources[0].file.path.clone(), source: "flaccompagnon".into(),
            size_bytes: sources[0].file.size, modified_unix: sources[0].file.mtime,
            source_data: Some(source_data), true_peak_dbtp: Some(-3.), ..Default::default()
        });
        for rate in [88200, 176400, 352800] {
            let start = Start::parse(&serde_json::json!({"type":"start","track":installed.reference,"normalize":"off","client_dsp":true,"dsd_pcm_rate":rate}).to_string()).unwrap();
            let (mut receiver, worker) = spawn_producer(sources.clone(),settings(catalog.clone(),fixture.0.data_dir.clone(),&start),Arc::new(AtomicBool::new(false)));
            let mut confirmed = false;
            while let Some(event) = receiver.recv().await {
                match event {
                ProducerEvent::Preparing => panic!("legacy producer must not prepare loudness"),
                    ProducerEvent::Format(format) => {assert_eq!(format.sample_rate,8000);assert_eq!(format.dsd_pcm_rate,Some(rate));assert!((format.pcm_peak.expect("PCM peak evidence remains available")-10_f64.powf(-3./20.)).abs()<1e-6);confirmed=true},
                    ProducerEvent::Error(error) => panic!("unexpected failure: {}",error.code),
                    _ => {}
                }
            }
            worker.await.unwrap();assert!(confirmed);
        }
    });
}

#[test]
fn data_image_pcm_uses_member_properties_relative_duration_and_distinct_catalogue_references() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let path = fixture.0.data_dir.join("album.iso");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../aede-core/tests/data-images/bridge.iso"),
            &path,
        )
        .unwrap();
        let (catalog, report) = aede_core::scan::scan(
            std::slice::from_ref(&fixture.0.data_dir),
            None,
            &Default::default(),
            |_| {},
        )
        .unwrap();
        assert!(report.failures.is_empty(), "{:?}", report.failures);
        assert_eq!(catalog.tracks.len(), 2);
        let track = catalog
            .tracks
            .iter()
            .find(|track| {
                track
                    .image_member
                    .as_ref()
                    .is_some_and(|name| name.ends_with(".wav"))
            })
            .unwrap();
        let requested = EntityRef::of(&catalog, EntityKind::Track, track.id).unwrap();
        let source = source_from_catalog(&catalog, &requested).unwrap();
        assert_eq!(source.file.properties.codec, "pcm");
        assert_eq!(source.file.properties.sample_rate, Some(44100));
        assert_eq!(source.file.size, std::fs::metadata(&path).unwrap().len());
        assert_eq!(source.image_member.as_ref().unwrap().size, 1808);
        validate_source(&source).unwrap();
        *fixture.0.catalog.write().await = Some(catalog);
        let token = requested.to_token();
        let events = producer_events(&fixture, &[&token], 0, false).await;
        let mut bytes = 0;
        let mut eof = false;
        for event in events {
            match event {
                ProducerEvent::Preparing => panic!("legacy producer must not prepare loudness"),
                ProducerEvent::Format(format) => {
                    assert_eq!(format.sample_rate, 8000);
                    assert_eq!(format.track, token);
                }
                ProducerEvent::Audio { bytes: block, .. } => bytes += block.len(),
                ProducerEvent::Eof { frames, .. } => {
                    assert_eq!(frames, 80);
                    eof = true;
                }
                ProducerEvent::Error(failure) => panic!("{}", failure.code),
                _ => (),
            }
        }
        assert_eq!(bytes, 80 * 2 * 4);
        assert!(eof);
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(&[0])
            .unwrap();
        assert!(validate_source(&source).is_err());
    });
}

#[test]
fn a_target_change_precedes_headroom_so_a_capped_reference_is_not_attenuated_twice() {
    let plan = aede_core::playback::gain_plan::GainPlan {
        gain_db: 7.,
        source_peak: Some(0.5),
        label: "fixture",
        peak_label: "fixture",
    };
    let baseline = producer::output_gain_at_target(Some(plan), aede_dsp::ToneControls::FLAT, -18.)
        .unwrap_or_else(|_| panic!("valid target gain"));
    let adjusted = producer::output_gain_at_target(Some(plan), aede_dsp::ToneControls::FLAT, -23.)
        .unwrap_or_else(|_| panic!("valid target gain"));
    assert!((baseline - 6.0206).abs() < 0.001);
    assert!((adjusted - 2.).abs() < 1e-5);
    assert_eq!(
        producer::output_gain_at_target(None, aede_dsp::ToneControls::FLAT, -23.)
            .unwrap_or_else(|_| panic!("valid target gain")),
        0.
    );
}

#[test]
fn remote_source_controls_process_original_channels_and_mark_the_causal_tail() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let installed = install_wav(&fixture, 80).await;
        let mut pre =
            aede_dsp::multichannel::Profile::identity(aede_dsp::ChannelLayout::MONO).unwrap();
        pre.enabled = true;
        pre.channels[0].delay_ms = 1.;
        pre.channels[0].gain_db = -6.;
        pre.channels[0].inverted = true;
        let events = producer_events_with_channels(
            &fixture,
            &[&installed.reference],
            0,
            true,
            Some(std::sync::Arc::new(pre)),
        )
        .await;
        let mut pcm = Vec::new();
        let mut ended = false;
        for event in events {
            match event {
                ProducerEvent::Preparing => panic!("legacy producer must not prepare loudness"),
                ProducerEvent::Audio { bytes, .. } => pcm.extend(
                    bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|v| f32::from_le_bytes(*v)),
                ),
                ProducerEvent::TrackEnd(end) => {
                    assert_eq!(end.end_frame, 88);
                    assert_eq!(end.programme_end_frame, Some(80));
                    ended = true;
                }
                ProducerEvent::Error(e) => panic!("{}", e.code),
                _ => {}
            }
        }
        assert!(ended);
        assert_eq!(pcm.len(), 88);
        assert!(pcm[..8].iter().all(|v| *v == 0.));
        let mut source = PcmTrack::open(&installed.path).unwrap();
        let block = source
            .read_block(|_| Ok::<(), std::convert::Infallible>(()))
            .unwrap()
            .unwrap();
        for (actual, source) in pcm[8..].iter().zip(block.samples) {
            assert!((f64::from(*actual) + source * 10_f64.powf(-6. / 20.)).abs() < 1e-6);
        }
    });
}
#[test]
fn native_speaker_transport_keeps_all_eight_channels_and_refuses_ambiguous_requests() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let data: Vec<i16> = (0..257 * 8).map(|i| if i / 8 == 256 { (i % 8 + 1) as i16 * 1024 } else { 0 }).collect();
        let mut wave = b"RIFF".to_vec();
        wave.extend((60 + data.len() as u32 * 2).to_le_bytes());
        wave.extend(b"WAVEfmt "); wave.extend(40_u32.to_le_bytes());
        wave.extend(0xfffe_u16.to_le_bytes()); wave.extend(8_u16.to_le_bytes());
        wave.extend(48000_u32.to_le_bytes()); wave.extend((48000_u32 * 16).to_le_bytes());
        wave.extend(16_u16.to_le_bytes()); wave.extend(16_u16.to_le_bytes());
        wave.extend(22_u16.to_le_bytes()); wave.extend(16_u16.to_le_bytes());
        wave.extend(0x63f_u32.to_le_bytes()); wave.extend([1,0,0,0,0,0,16,0,128,0,0,170,0,56,155,113]);
        wave.extend(b"data"); wave.extend((data.len() as u32 * 2).to_le_bytes());
        wave.extend(data.iter().flat_map(|v| v.to_le_bytes()));
        let path = fixture.0.data_dir.join("eight-source.wav");
        std::fs::write(&path, wave).unwrap();
        let (_, references) = crate::playback_test_support::install_native_fixture(&fixture, path, "eight.wav").await;
        let good = serde_json::json!({"type":"start","track":references[0],"interactive":true,"normalize":"off","native_channels":true,"client_dsp":true});
        for (key, value) in [("native_channels", serde_json::Value::Null), ("native_channels", serde_json::json!("true")), ("sample_rate", serde_json::json!(48000)), ("pcm_encoding", serde_json::json!("s32le_v1")), ("dsd_output", serde_json::json!("dop"))] {
            let mut invalid = good.clone(); invalid[key] = value;
            assert!(Start::parse(&invalid.to_string()).is_err());
        }
        let start = Start::parse(&good.to_string()).unwrap();
        let (sources, catalog) = current_sources(&fixture.0, &start.references).await.unwrap();
        let (mut receiver, worker) = spawn_producer(sources, settings(catalog, fixture.0.data_dir.clone(), &start), std::sync::Arc::new(AtomicBool::new(false)));
        let mut samples = Vec::new(); let mut format_seen = false; let mut ended = false;
        while let Some(event) = receiver.recv().await {
            match event {
                ProducerEvent::Preparing => panic!("legacy producer must not prepare loudness"),
                ProducerEvent::Format(format) => { assert_eq!(format.channels, 8); assert_eq!(format.channel_mask, Some(0x63f)); format_seen = true; }
                ProducerEvent::Audio { bytes, frames } => { assert_eq!(bytes.len() as u64, frames * 8 * 4); samples.extend(bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b))); }
                ProducerEvent::Eof { .. } => ended = true,
                ProducerEvent::Error(error) => panic!("native PCM failed: {}", error.message),
                _ => {}
            }
        }
        worker.await.unwrap();
        assert!(format_seen && ended);
        assert_eq!(samples, data.iter().map(|v| f32::from(*v) / 32768.).collect::<Vec<_>>());
    });
}

#[test]
fn explicit_native_clock_pcm_keeps_the_decoded_rate_above_the_legacy_output_ceiling() {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        let rate = 768_000;
        let frames = 32;
        let installed =
            crate::playback_test_support::install_wav_at_rate(&fixture, frames, 1, rate).await;
        for (field, value) in [
            ("native_channels", serde_json::json!(true)),
            ("client_dsp", serde_json::json!(true)),
            ("album_dsp", serde_json::json!("client")),
        ] {
            let mut request = serde_json::json!({"type":"start", "track":installed.reference,
                "interactive":true, "normalize":"off", "pcm_encoding":"f64le"});
            request[field] = value;
            let start = Start::parse(&request.to_string()).unwrap();
            let (sources, catalog) = current_sources(&fixture.0, &start.references)
                .await
                .unwrap();
            let (mut receiver, worker) = spawn_producer(
                sources,
                settings(catalog, fixture.0.data_dir.clone(), &start),
                Arc::new(AtomicBool::new(false)),
            );
            let Some(ProducerEvent::Format(format)) = receiver.recv().await else {
                panic!("{field} must open PCM at its decoded clock");
            };
            assert_eq!(format.sample_rate, rate, "{field}");
            assert_eq!(format.channels, 1, "{field}");
            let mut samples = Vec::new();
            let mut ended = false;
            while let Some(event) = receiver.recv().await {
                match event {
                    ProducerEvent::Audio { bytes, .. } => samples.extend(
                        bytes
                            .as_chunks::<8>()
                            .0
                            .iter()
                            .map(|bytes| f64::from_le_bytes(*bytes)),
                    ),
                    ProducerEvent::Eof { frames: sent, .. } => {
                        assert_eq!(sent, u64::from(frames), "{field}");
                        ended = true;
                    }
                    ProducerEvent::Error(error) => panic!("{field}: {}", error.message),
                    _ => {}
                }
            }
            worker.await.unwrap();
            assert!(ended, "{field}");
            let expected: Vec<_> = (0..frames)
                .map(|index| f64::from(if index % 2 == 0 { 8_000 } else { -8_000 }) / 32_768.)
                .collect();
            assert_eq!(samples, expected, "{field}");
        }
    });
}

#[test]
fn native_pcm_announces_an_explicit_mono_centre_without_relabelling_canonical_mono() {
    test_runtime().block_on(async {
        let original = crate::playback_test_support::wav_bytes(32);
        for (mask, expected) in [(0x1_u32, None), (0x4, Some(0x4))] {
            let fixture = Fixture::new();
            let mut wav = original[..36].to_vec();
            wav[4..8].copy_from_slice(&(original.len() as u32 + 16).to_le_bytes());
            wav[16..20].copy_from_slice(&40_u32.to_le_bytes());
            wav[20..22].copy_from_slice(&0xfffe_u16.to_le_bytes());
            wav.extend(22_u16.to_le_bytes());
            wav.extend(16_u16.to_le_bytes());
            wav.extend(mask.to_le_bytes());
            wav.extend([1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
            wav.extend_from_slice(&original[36..]);
            let path = fixture.0.data_dir.join("mono-source.wav");
            std::fs::write(&path, wav).unwrap();
            let (_, references) =
                crate::playback_test_support::install_native_fixture(&fixture, path, "mono.wav")
                    .await;
            let request = serde_json::json!({"type":"start", "track":references[0],
                "interactive":true, "normalize":"off", "native_channels":true,
                "pcm_encoding":"f64le"});
            let start = Start::parse(&request.to_string()).unwrap();
            let (sources, catalog) = current_sources(&fixture.0, &start.references)
                .await
                .unwrap();
            let (mut receiver, worker) = spawn_producer(
                sources,
                settings(catalog, fixture.0.data_dir.clone(), &start),
                std::sync::Arc::new(AtomicBool::new(false)),
            );
            let Some(ProducerEvent::Format(format)) = receiver.recv().await else {
                panic!("expected one native PCM channel for mask {mask:#x}");
            };
            assert_eq!(format.channels, 1);
            assert_eq!(format.channel_mask, expected);
            let mut ended = false;
            while let Some(event) = receiver.recv().await {
                match event {
                    ProducerEvent::Eof { frames, .. } => {
                        assert_eq!(frames, 32);
                        ended = true;
                    }
                    ProducerEvent::Error(error) => panic!("native PCM failed: {}", error.message),
                    _ => {}
                }
            }
            worker.await.unwrap();
            assert!(ended);
        }
    });
}

#[test]
fn interactive_native_flac_seek_keeps_a_suffix_md5_partial_instead_of_comparing_it_with_the_whole_file()
 {
    test_runtime().block_on(async {
        let fixture = Fixture::new();
        install_wav(&fixture, 8).await;
        let installed = additional_flac(&fixture, "suffix.flac", true).await;
        let events = producer_events(&fixture, &[&installed.reference], 1500, true).await;
        let mut audio = 0;
        let mut ended = false;
        for event in events {
            match event {
                ProducerEvent::Preparing => panic!("legacy producer must not prepare loudness"),
                ProducerEvent::Format(format) => assert_eq!(format.position_ms, Some(1500)),
                ProducerEvent::Audio { bytes, .. } => audio += bytes.len(),
                ProducerEvent::Eof { .. } => ended = true,
                ProducerEvent::Error(error) => panic!("suffix failed: {}", error.code),
                _ => {}
            }
        }
        assert!(audio > 0);
        assert!(ended);
    });
}

#[test]
fn legacy_pcm_refuses_float32_overflow_without_clipping_client_headroom_or_float64() {
    test_runtime().block_on(async {
        let mut failures = Vec::new();
        for (name, value, float64, refused) in [
            ("f32 overflow", f64::from(f32::MAX) * 2., false, true),
            ("f64 wide source", f64::from(f32::MAX) * 2., true, false),
            ("f32 finite headroom", 2., false, false),
        ] {
            let fixture = Fixture::new();
            let samples = [value, -value].repeat(4);
            let mut wav = b"RIFF".to_vec();
            let data_bytes = (samples.len() * 8) as u32;
            wav.extend((36 + data_bytes).to_le_bytes());
            wav.extend(b"WAVEfmt ");
            wav.extend(16_u32.to_le_bytes());
            wav.extend(3_u16.to_le_bytes()); // IEEE float, mono, source clock unchanged.
            wav.extend(1_u16.to_le_bytes());
            wav.extend(8_000_u32.to_le_bytes());
            wav.extend(64_000_u32.to_le_bytes());
            wav.extend(8_u16.to_le_bytes());
            wav.extend(64_u16.to_le_bytes());
            wav.extend(b"data");
            wav.extend(data_bytes.to_le_bytes());
            wav.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
            let original = fixture.0.data_dir.join("original-float64.wav");
            std::fs::write(&original, &wav).unwrap();
            let (path, references) = crate::playback_test_support::install_native_fixture(
                &fixture, original, "float64.wav",
            ).await;
            let cache_path = aede_core::conclusions::conclusions_path(&fixture.0.data_dir);
            aede_core::conclusions::save(&Default::default(), &cache_path).unwrap();
            let private_path = aede_core::user::user_path(&fixture.0.data_dir);
            aede_core::user::save(&Default::default(), &private_path).unwrap();
            let catalog_path = aede_core::store::catalog_path(&fixture.0.data_dir);
            let untouched = [&path, &cache_path, &private_path, &catalog_path]
                .map(|path| (path.clone(), std::fs::read(path).unwrap()));
            let mut request = serde_json::json!({
                "type":"start", "track":references[0], "interactive":true,
                "client_dsp":true, "normalize":"off",
            });
            if float64 {
                request["pcm_encoding"] = "f64le".into();
            }
            let start = Start::parse(&request.to_string()).unwrap();
            let (sources, catalog) = current_sources(&fixture.0, &start.references).await.unwrap();
            let (mut receiver, worker) = spawn_producer(
                sources, settings(catalog, fixture.0.data_dir.clone(), &start),
                std::sync::Arc::new(AtomicBool::new(false)),
            );
            let mut audio = Vec::new();
            let mut ended = None;
            let mut errors = Vec::new();
            let mut formatted = false;
            while let Some(event) = receiver.recv().await {
                match event {
                    ProducerEvent::Format(format) => {
                        assert_eq!(format.encoding, if float64 { "f64le" } else { "f32le" });
                        assert_eq!(format.sample_rate, 8_000);
                        assert_eq!(format.channels, 1);
                        assert_eq!(format.client_dsp, Some(true));
                        formatted = true;
                    }
                    ProducerEvent::Audio { bytes, frames } => {
                        assert!(bytes.len() <= MAX_AUDIO_BYTES);
                        assert_eq!(bytes.len() as u64, frames * if float64 { 8 } else { 4 });
                        audio.extend(bytes);
                    }
                    ProducerEvent::Eof { frames, .. } => ended = Some(frames),
                    ProducerEvent::Error(error) => errors.push(error.code),
                    _ => {}
                }
            }
            worker.await.unwrap();
            assert!(formatted, "{name}: the real source must pass format admission");
            if refused {
                if !audio.is_empty() || ended.is_some() || errors != ["processing_failed"] {
                    failures.push(format!(
                        "{name}: {} audio bytes, EOF {ended:?}, errors {errors:?}; expected refusal before audio/EOF",
                        audio.len(),
                    ));
                }
            } else {
                let expected: Vec<u8> = if float64 {
                    samples.iter().flat_map(|sample| sample.to_le_bytes()).collect()
                } else {
                    samples.iter().flat_map(|sample| (*sample as f32).to_le_bytes()).collect()
                };
                if audio != expected || ended != Some(samples.len() as u64) || !errors.is_empty() {
                    failures.push(format!("{name}: source words/headroom or completion changed"));
                }
            }
            for (path, before) in untouched {
                assert_eq!(std::fs::read(path).unwrap(), before, "{name}: source and retained stores remain unchanged");
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}
