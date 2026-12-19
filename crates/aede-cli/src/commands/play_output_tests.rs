#[test]
fn a_paused_ffplay_visit_can_resume_after_the_old_output_is_retired() {
    use super::super::PlaybackClock;
    use super::{LocalOutput, OutputSession};

    let mut output = LocalOutput::Ffplay(OutputSession::new());
    let mut clock = PlaybackClock::new();
    clock.paused_since = Some(std::time::Instant::now());
    output.abort().unwrap();

    clock.toggle_pause(&output).unwrap();
    assert!(clock.paused_since.is_none());
    clock.toggle_pause(&output).unwrap();
    assert!(clock.paused_since.is_some());
    assert!(matches!(output, LocalOutput::Ffplay(session) if session.process_id().is_none()));
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
))]
#[test]
fn native_callback_preserves_samples_across_buffer_boundaries() {
    let (mut producer, mut pending) = super::queue::pcm_queue::<f64>(1, 5, false).unwrap();
    assert_eq!(producer.write_samples(&[0.1, 0.2, 0.3]).unwrap(), 3);
    assert_eq!(producer.write_samples(&[0.4, 0.5]).unwrap(), 2);
    let mut first = [0.0; 2];
    let mut second = [0.0; 3];
    pending.render_mapped(&mut first, 0.0, |sample| sample);
    pending.render_mapped(&mut second, 0.0, |sample| sample);
    assert_eq!(first, [0.1, 0.2]);
    assert_eq!(second, [0.3, 0.4, 0.5]);
    assert_eq!(producer.snapshot().consumed_frames, 5);
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
))]
#[test]
fn native_output_keeps_source_rate_or_chooses_nearest_compatible_rate() {
    use cpal::SampleFormat;

    let ranges = [
        (SampleFormat::F32, 48_000, 48_000),
        (SampleFormat::F32, 44_100, 96_000),
    ];
    assert_eq!(
        super::native::select_config(44_100, &ranges),
        Some((1, 44_100))
    );
    assert_eq!(
        super::native::select_config(32_000, &ranges),
        Some((1, 44_100))
    );
    assert_eq!(
        super::native::select_config(192_000, &ranges),
        Some((1, 96_000))
    );
    assert_eq!(
        super::native::select_config(48_000, &[(SampleFormat::F32, 48_000, 48_000)]),
        Some((0, 48_000))
    );
    assert_eq!(super::native::select_config(48_000, &[]), None);
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
))]
#[test]
fn native_output_prefers_float_and_uses_integer_when_needed() {
    use cpal::SampleFormat;

    let ranges = [
        (SampleFormat::I16, 44_100, 44_100),
        (SampleFormat::F32, 48_000, 48_000),
    ];
    assert_eq!(
        super::native::select_config(44_100, &ranges),
        Some((1, 48_000))
    );
    assert_eq!(
        super::native::select_config(44_100, &ranges[..1]),
        Some((0, 44_100))
    );
    assert_eq!(
        super::native::select_config(44_100, &[(SampleFormat::I24, 48_000, 48_000)]),
        Some((0, 48_000))
    );
    assert_eq!(
        super::native::select_config(44_100, &[(SampleFormat::DsdU8, 44_100, 44_100)]),
        None
    );
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
))]
#[test]
fn without_effects_prefers_the_source_rate_before_sample_format() {
    use cpal::SampleFormat;
    let ranges = [
        (SampleFormat::F32, 48_000, 48_000),
        (SampleFormat::I24, 44_100, 44_100),
        (SampleFormat::I16, 44_100, 44_100),
    ];
    assert_eq!(
        super::native::select_config_without_effects(44_100, &ranges),
        Some((1, 44_100))
    );
    assert_eq!(
        super::native::select_config(44_100, &ranges),
        Some((0, 48_000))
    );
    let ranges = [
        (SampleFormat::F32, 96_000, 96_000),
        (SampleFormat::I32, 48_000, 48_000),
        (SampleFormat::F32, 44_100, 44_100),
    ];
    assert_eq!(
        super::native::select_config_without_effects(44_100, &ranges),
        Some((2, 44_100))
    );
    assert_eq!(
        super::native::select_config_without_effects(48_000, &ranges),
        Some((1, 48_000))
    );
    assert_eq!(
        super::native::select_config_without_effects(
            48_000,
            &[(SampleFormat::F32, 96_000, 48_000)]
        ),
        None
    );
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
))]
#[test]
fn integer_callback_dithers_audio_but_keeps_underrun_silence_exact() {
    let (mut producer, mut pending) = super::queue::pcm_queue::<f64>(1, 2, false).unwrap();
    assert_eq!(producer.write_samples(&[0.5, 0.0]).unwrap(), 2);
    let mut quantizer = aede_dsp::OutputQuantizer::new(aede_dsp::QuantizationMode::Tpdf);
    let mut output = [0_i16; 4];
    pending.render_mapped(&mut output, 0, |sample| {
        <i16 as aede_audio::device_samples::DeviceSample>::from_pcm(sample, &mut quantizer)
    });
    assert!((16_383..=16_385).contains(&output[0]));
    assert_eq!(&output[2..], &[0, 0]);
    assert_eq!(producer.snapshot().consumed_frames, 2);
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
))]
#[test]
fn native_integer_path_rejects_non_finite_and_overfull_pcm() {
    let (mut producer, _consumer) = super::queue::pcm_queue::<f64>(1, 4, false).unwrap();
    let sample = |value: f64| value.to_le_bytes();
    assert!(producer.write_f64le(&sample(0.5)).is_ok());
    assert!(producer.write_f64le(&sample(f64::NAN)).is_err());
    assert!(producer.write_f64le(&sample(1.1)).is_err());
    assert!(producer.write_f64le(&[0, 1, 2]).is_err());
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
))]
#[test]
fn a_slow_next_file_counts_only_the_silence_beyond_buffered_audio_and_recovers_in_order() {
    // Virtual 10 ms callbacks at 48 kHz consume a full 500 ms queue while the
    // producer prepares the next file. No wall-clock or device timing is used.
    let capacity_frames = 24_000;
    let callback_frames = 480;
    let next_frames = 4_096;
    for delay_ms in [200, 600] {
        let (mut producer, mut pending) =
            super::queue::pcm_queue::<f64>(2, capacity_frames, false).unwrap();
        let first = [0.125, -0.25].repeat(capacity_frames);
        let next = [0.375, -0.5].repeat(next_frames);
        assert_eq!(producer.write_samples(&first).unwrap(), first.len());
        let mut rendered = [0.0; 480 * 2];
        let mut heard = Vec::new();
        for _ in 0..delay_ms / 10 {
            pending.render_mapped(&mut rendered, 0.0, |sample| sample);
            for frame in rendered.as_chunks::<2>().0 {
                if frame[0] == 0.0 {
                    assert_eq!(*frame, [0.0, 0.0]);
                } else {
                    heard.extend_from_slice(frame);
                }
            }
        }
        let missing_callbacks = (delay_ms / 10_u64).saturating_sub(50);
        let before_refill = producer.snapshot();
        assert_eq!(before_refill.underrun_callbacks, missing_callbacks);
        assert_eq!(
            before_refill.underrun_frames,
            missing_callbacks * callback_frames
        );
        assert_eq!(producer.write_samples(&next).unwrap(), next.len());
        producer.close_input();
        while !producer.drained() {
            pending.render_mapped(&mut rendered, 0.0, |sample| sample);
            for frame in rendered.as_chunks::<2>().0 {
                if frame[0] == 0.0 {
                    assert_eq!(*frame, [0.0, 0.0]);
                } else {
                    heard.extend_from_slice(frame);
                }
            }
        }
        let mut expected = first;
        expected.extend_from_slice(&next);
        assert_eq!(heard, expected);
        let finished = producer.snapshot();
        assert_eq!(finished.queued_frames, 0);
        assert_eq!(
            finished.consumed_frames,
            (capacity_frames + next_frames) as u64
        );
        assert_eq!(finished.underrun_frames, before_refill.underrun_frames);
        assert_eq!(
            finished.underrun_callbacks,
            before_refill.underrun_callbacks
        );
    }
}
#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
))]
#[test]
fn exact_native_callbacks_keep_integer_values_across_queue_boundaries() {
    use aede_core::playback::format::IntegerPcmFormat;
    use aede_dsp::ChannelLayout;
    for bits in [16, 24] {
        let format = IntegerPcmFormat::new(44_100, ChannelLayout::STEREO, bits).unwrap();
        let edge = 1 << (bits - 1);
        let samples = [-edge, edge - 1, -1, 1, 0, 127, -128, 129];
        let (mut producer, mut pending) = super::queue::pcm_queue::<i32>(2, 4, true).unwrap();
        assert_eq!(producer.write_integer(&samples[..4], format).unwrap(), 4);
        assert_eq!(producer.write_integer(&samples[4..], format).unwrap(), 4);
        producer.close_input();
        let mapping = super::native::ExactMapping(bits);
        let mut first = [0_i32; 2];
        let mut second = [0_i32; 6];
        pending.render_mapped(&mut first, 0, |s| mapping.i32(s));
        pending.render_mapped(&mut second, 0, |s| mapping.i32(s));
        let values = first.into_iter().chain(second).collect::<Vec<_>>();
        assert_eq!(values, samples.map(|s| s << (32 - bits)));
        assert_eq!(producer.snapshot().consumed_frames, 4);
        assert!(!producer.snapshot().failed);
    }
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
))]
#[test]
fn exact_callback_representations_preserve_low_bits_and_signed_endpoints() {
    for bits in [16, 24] {
        let edge = 1_i32 << (bits - 1);
        let mapping = super::native::ExactMapping(bits);
        for sample in [
            -edge,
            -edge + 1,
            -129,
            -128,
            -1,
            0,
            1,
            127,
            128,
            edge - 2,
            edge - 1,
        ] {
            assert_eq!(mapping.i24(sample).inner(), sample << (24 - bits));
            assert_eq!(mapping.i32(sample), sample << (32 - bits));
            assert_eq!(mapping.f64(sample), f64::from(sample) / f64::from(edge));
            assert_eq!(mapping.f64(sample), f64::from(sample) / f64::from(edge));
            if bits == 16 {
                assert_eq!(i32::from(mapping.i16(sample)), sample);
            }
        }
    }
    let mapping = super::native::ExactMapping(16);
    for sample in i32::from(i16::MIN)..=i32::from(i16::MAX) {
        assert_eq!(i32::from(mapping.i16(sample)), sample);
        assert_eq!(mapping.i24(sample).inner() >> 8, sample);
    }
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
))]
#[test]
fn strict_output_remembers_pause_before_device_start() {
    use std::cell::Cell;
    let state = super::native::StartState::default();
    let plays = Cell::new(0);
    state
        .pause(|| panic!("an unopened stream must not be paused"))
        .unwrap();
    state
        .ensure(true, || {
            plays.set(plays.get() + 1);
            Ok(())
        })
        .unwrap();
    assert_eq!(plays.get(), 0);
    state
        .resume(|| panic!("resume must not start an unprepared stream"))
        .unwrap();
    state
        .ensure(true, || {
            plays.set(plays.get() + 1);
            Ok(())
        })
        .unwrap();
    state
        .ensure(true, || {
            panic!("an active stream must not be started twice")
        })
        .unwrap();
    assert_eq!(plays.get(), 1);
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
))]
#[test]
fn strict_prefill_preserves_accepted_progress_before_a_failed_device_start() {
    let format = aede_core::playback::format::IntegerPcmFormat::new(
        44_100,
        aede_dsp::ChannelLayout::MONO,
        24,
    )
    .unwrap();
    let (mut producer, mut pending) = super::queue::pcm_queue::<i32>(1, 2, true).unwrap();
    let state = super::native::StartState::default();
    state
        .ensure(false, || panic!("partial prefill must not start output"))
        .unwrap();
    let accepted = producer.write_integer(&[1, 2], format).unwrap();
    assert_eq!(accepted, 2);
    let result = state.ensure(true, || Err(std::io::Error::other("device start failed")));
    assert!(result.is_err());
    producer.failure_handle().fail();
    let mut output = [99; 2];
    pending.render_mapped(&mut output, 0, |s| s);
    assert_eq!(output, [0; 2]);
    assert_eq!(producer.snapshot().queued_frames, 2);
    assert_eq!(producer.snapshot().consumed_frames, 0);
    assert!(producer.write_integer(&[3], format).is_err());
}

#[test]
fn strict_selection_refuses_ffplay_and_survives_abort_without_fallback() {
    use super::{BackendChoice, LocalOutput, NativeSelection};
    let strict = NativeSelection {
        device: None,
        strict: true,
        ..Default::default()
    };
    assert!(LocalOutput::with_selection(BackendChoice::Ffplay, strict.clone()).is_err());
    let mut output = LocalOutput::with_selection(BackendChoice::Auto, strict).unwrap();
    assert!(output.requires_exact());
    output.abort().unwrap();
    assert!(output.requires_exact());
    let source = aede_core::playback::format::IntegerPcmFormat::new(
        44_100,
        aede_dsp::ChannelLayout::MONO,
        16,
    )
    .unwrap();
    assert!(output.prepare_exact(source).is_err());
    assert_eq!(output.stage_description(), "unopened");
    assert!(output.write_exact(&[1], &[1, 0, 0, 0], 0).is_err());
    assert!(output.write_exact(&[1], &[1, 0, 0, 0], 1).is_err());
    assert!(output.write_exact(&[1], &[], 0).is_err());
}

#[cfg(all(target_os = "linux", target_env = "musl"))]
#[test]
fn musl_refuses_explicit_native_output_before_opening_ffplay() {
    use super::{BackendChoice, LocalOutput, NativeSelection, PcmStreamFormat};

    let mut output =
        LocalOutput::with_selection(BackendChoice::Native, NativeSelection::default()).unwrap();
    let error = output
        .prepare(PcmStreamFormat::new(48_000, 2).unwrap())
        .unwrap_err();

    assert_eq!(
        error.to_string(),
        "native audio output is unavailable on this build"
    );
    assert_eq!(output.stage_description(), "unopened");
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
))]
#[test]
fn stereo_on_wider_devices_prefers_two_channels_then_the_narrowest_supported_interface() {
    use cpal::{SampleFormat, SupportedBufferSize, SupportedStreamConfigRange};
    let range = |channels| {
        SupportedStreamConfigRange::new(
            channels,
            44100,
            96000,
            SupportedBufferSize::Unknown,
            SampleFormat::F32,
        )
    };
    let widths = |channels, options: &[u16]| {
        let ranges: Vec<_> = options.iter().copied().map(range).collect();
        super::native::channel_configs(channels, &ranges)
            .into_iter()
            .map(|c| c.channels())
            .collect::<Vec<_>>()
    };
    assert_eq!(widths(2, &[8, 4]), [4]);
    assert_eq!(widths(2, &[8, 4, 2]), [2]);
    assert_eq!(widths(1, &[2, 1]), [1]);
    assert!(widths(1, &[4]).is_empty());
    assert!(widths(2, &[1, 9]).is_empty());
    assert!(widths(6, &[4, 8]).is_empty());
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
))]
#[test]
fn a_required_clock_takes_priority_over_preferred_sample_format_and_channel_width() {
    use cpal::{SampleFormat, SupportedBufferSize, SupportedStreamConfigRange};
    let range = |channels, rate, sample| {
        SupportedStreamConfigRange::new(channels, rate, rate, SupportedBufferSize::Unknown, sample)
    };
    let request = super::route::NativeRequest {
        output_rate: Some(96_000),
        ..Default::default()
    };
    let stereo =
        super::PcmStreamFormat::with_layout(48_000, aede_dsp::ChannelLayout::STEREO).unwrap();
    for width in [2, 4] {
        let ranges = vec![
            range(2, 48_000, SampleFormat::F32),
            range(width, 96_000, SampleFormat::I24),
        ];
        let (hardware, logical) = super::native::matching_config(stereo, &request, ranges).unwrap();
        assert_eq!(
            (
                hardware.sample_rate(),
                hardware.channels(),
                hardware.sample_format()
            ),
            (96_000, width, SampleFormat::I24)
        );
        assert_eq!(logical.layout(), stereo.layout());
        assert_eq!(logical.sample_rate(), 96_000);
    }
    assert!(
        super::native::matching_config(stereo, &request, vec![range(2, 48_000, SampleFormat::F32)])
            .is_err()
    );
}

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    all(target_os = "linux", target_env = "gnu")
))]
#[test]
fn a_non_pcm_eight_channel_config_does_not_hide_the_stereo_fallback() {
    use cpal::{SampleFormat, SupportedBufferSize, SupportedStreamConfigRange};
    let range = |channels, sample| {
        SupportedStreamConfigRange::new(
            channels,
            48_000,
            48_000,
            SupportedBufferSize::Unknown,
            sample,
        )
    };
    let surround =
        super::PcmStreamFormat::with_layout(48_000, aede_dsp::ChannelLayout::Mask(0x3f)).unwrap();
    let request = super::route::NativeRequest::default();
    for (sample, expected_width, expected_layout) in [
        (SampleFormat::DsdU8, 2, aede_dsp::ChannelLayout::STEREO),
        (SampleFormat::F32, 8, aede_dsp::ChannelLayout::Mask(0x63f)),
    ] {
        let configs = vec![range(2, SampleFormat::F32), range(8, sample)];
        let (hardware, logical) =
            super::native::matching_config(surround, &request, configs).unwrap();
        assert_eq!(hardware.channels(), expected_width);
        assert_eq!(logical.layout(), expected_layout);
        assert_eq!(logical.sample_rate(), 48_000);
    }
}

#[cfg(unix)]
#[test]
fn m3_audit_ffplay_early_success_is_not_reopened_as_a_natural_transition() {
    use std::ffi::OsStr;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::{Duration, Instant, SystemTime};

    use super::{BackendChoice, LocalOutput, NativeSelection};

    fn wait_for(mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready() {
            assert!(
                Instant::now() < deadline,
                "owned output did not reach its test barrier"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    const TEST_BIN: &str = "aede-test-ffplay-exit-bin";
    let child_bin = std::env::var_os("PATH")
        .and_then(|path| std::env::split_paths(&path).next())
        .filter(|path| path.file_name() == Some(OsStr::new(TEST_BIN)));
    if let Some(bin) = child_bin {
        let scenario = std::fs::read_to_string(bin.join("scenario")).unwrap();
        let starts = bin.join("ffplay.starts");
        let format = aede_core::playback::format::PcmStreamFormat::new(48_000, 2).unwrap();
        let mut output =
            LocalOutput::with_selection(BackendChoice::Ffplay, NativeSelection::default()).unwrap();
        output.prepare(format).unwrap();
        if scenario == "early" {
            let mut observed = None;
            wait_for(|| {
                let decision = output.needs_reopen(format);
                let ended =
                    matches!(&output, LocalOutput::Ffplay(raw) if raw.process_id().is_none());
                if decision.is_err() || ended {
                    observed = Some(decision);
                    true
                } else {
                    false
                }
            });
            let refused = observed.unwrap().is_err();
            if !refused {
                output.prepare(format).unwrap();
                wait_for(|| std::fs::read(&starts).is_ok_and(|bytes| bytes.len() == 2));
            }
            let count = std::fs::read(&starts).unwrap().len();
            let _ = output.abort();
            assert!(
                refused && count == 1,
                "successful exit while PCM input remains open must refuse instead of relaunching: refused={refused}, children={count}"
            );
        } else if scenario == "paused" {
            use super::super::{Action, WaitResult, wait_for_pause_action};

            wait_for(|| std::fs::read(&starts).is_ok_and(|bytes| bytes.len() == 1));
            let LocalOutput::Ffplay(raw) = &output else {
                panic!("expected the owned ffplay subprocess");
            };
            let pid = raw.process_id().unwrap().to_string();
            for signal in ["-STOP", "-KILL"] {
                assert!(
                    std::process::Command::new("/bin/kill")
                        .args([signal, &pid])
                        .status()
                        .unwrap()
                        .success()
                );
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            let failure = wait_for_pause_action(&mut output, || {
                if Instant::now() >= deadline {
                    return Ok(WaitResult::Ready(Some(Action::Stop)));
                }
                std::thread::sleep(Duration::from_millis(5));
                Ok(WaitResult::TimedOut)
            })
            .expect_err("the failure must surface without a key press");
            assert!(failure.to_string().contains("ffplay stopped with"));
            assert!(matches!(output, LocalOutput::Ffplay(raw) if raw.process_id().is_none()));
        } else {
            assert_eq!(scenario, "drained");
            for run in 1..=2 {
                if run == 2 {
                    assert!(!output.needs_reopen(format).unwrap());
                    output.prepare(format).unwrap();
                }
                output.write_all(&[0; 16]).unwrap();
                output.begin_drain().unwrap();
                wait_for(|| output.drain_progress().unwrap().drained);
                output.finish().unwrap();
                assert_eq!(std::fs::read(&starts).unwrap().len(), run);
            }
            output.abort().unwrap();
        }
        return;
    }

    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("aede_ffplay_exit_{}_{nonce}", std::process::id()));
    let mut failures = Vec::new();
    for scenario in ["early", "drained", "paused"] {
        let bin: PathBuf = root.join(scenario).join(TEST_BIN);
        std::fs::create_dir_all(&bin).unwrap();
        let program = bin.join("ffplay");
        let script = if scenario == "early" {
            "#!/bin/sh\nprintf x >> \"$0.starts\"\nexit 0\n"
        } else {
            "#!/bin/sh\nprintf x >> \"$0.starts\"\nexec /bin/cat >/dev/null\n"
        };
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(bin.join("scenario"), scenario).unwrap();
        // The helper changes PATH only in the owned child; the private basename
        // also identifies that child branch without process-global environment edits.
        let result =
            crate::commands::fetch_test_capture::current_test("PATH", bin.to_str().unwrap());
        if !result.status.success() {
            failures.push(format!(
                "{scenario}: {}\n{}\n{}",
                result.status,
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            ));
        }
    }
    std::fs::remove_dir_all(root).unwrap();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
