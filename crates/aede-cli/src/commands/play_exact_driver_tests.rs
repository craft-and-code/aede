use std::cell::Cell;
use std::io;

use aede_core::playback::decoder::IntegerFileDecoder;
use aede_core::playback::exact_output::ExactSampleRepresentation;

use super::*;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(if name.starts_with("playback") {
            "../aede-core/tests/playback_fixtures/flac"
        } else {
            "../aede-core/tests/fixtures"
        })
        .join(name)
}

fn reference(path: &Path) -> Vec<i32> {
    let mut decoder = IntegerFileDecoder::open(path).unwrap();
    let channels = usize::from(decoder.format().channels());
    let mut buffer = vec![0; 31 * channels];
    let mut samples = Vec::new();
    loop {
        let frames = decoder.read_frames(&mut buffer).unwrap();
        if frames == 0 {
            return samples;
        }
        samples.extend_from_slice(&buffer[..frames * channels]);
    }
}

#[derive(Default)]
pub(super) struct EligibleSink {
    pub(super) source: Option<IntegerPcmFormat>,
    pub(super) samples: Vec<i32>,
    stream_frames: u64,
    consumed: Cell<u64>,
    pub(super) opens: usize,
    closed: bool,
    pub(super) finished: usize,
    pub(super) aborted: bool,
    fail_drain: bool,
    consume_before_failure: u64,
    maximum_frames: usize,
    incomplete_frame: bool,
    route_checks: usize,
    fail_route_check: Option<usize>,
    refuse_bits: Option<u32>,
    pub(super) consume_writes: bool,
    fail_abort: bool,
    fail_lookahead: bool,
    stalled_lookahead_polls: Cell<Option<usize>>,
    stop_after_frames: Option<(u64, mpsc::SyncSender<Action>)>,
}

impl EligibleSink {
    pub(super) fn with_maximum_frames(maximum_frames: usize) -> Self {
        Self {
            maximum_frames,
            ..Default::default()
        }
    }
}

impl Write for EligibleSink {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        panic!("strict sink cannot receive processed bytes")
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl PlaybackOutput for EligibleSink {
    fn requires_exact(&self) -> bool {
        true
    }
    fn consumed_frames(&self) -> Option<u64> {
        if let Some(polls) = self.stalled_lookahead_polls.get() {
            assert!(polls < 16, "waiting for lookahead must check the device");
            self.stalled_lookahead_polls.set(Some(polls + 1));
        }
        (!(self.aborted && self.fail_abort)).then(|| self.consumed.get())
    }
    fn check_device(&mut self) -> Res {
        if self.stalled_lookahead_polls.get().is_some() {
            return Err("simulated native device failure during lookahead".into());
        }
        Ok(())
    }
    fn write_exact(&mut self, values: &[i32], bytes: &[u8], offset: usize) -> io::Result<usize> {
        let format = self.source.unwrap();
        let channels = usize::from(format.channels());
        assert!(offset.is_multiple_of(channels * 4));
        assert_eq!(bytes.len(), values.len() * 4);
        let remaining = &values[offset / 4..];
        let count = if self.incomplete_frame {
            1
        } else if self.maximum_frames == 0 {
            remaining.len()
        } else {
            remaining.len().min(self.maximum_frames * channels)
        };
        self.samples.extend_from_slice(&remaining[..count]);
        self.stream_frames += (count / channels) as u64;
        if self.consume_writes {
            self.consumed.set(self.stream_frames);
        }
        if self
            .stop_after_frames
            .as_ref()
            .is_some_and(|(frames, _)| self.stream_frames >= *frames)
            && let Some((frames, actions)) = self.stop_after_frames.take()
        {
            self.consumed.set(frames);
            actions.send(Action::Stop).unwrap();
        }
        Ok(count * 4)
    }
    fn pause(&self) -> Res {
        Ok(())
    }
    fn resume(&self) -> Res {
        Ok(())
    }
}

impl SessionOutput for EligibleSink {
    fn needs_reopen(&mut self, _: PcmFormat) -> Result<bool, Box<dyn Error>> {
        panic!("processed preparation")
    }
    fn prepare(&mut self, _: PcmFormat) -> Result<PcmFormat, Box<dyn Error>> {
        panic!("processed preparation")
    }
    fn exact_needs_reopen(&mut self, format: IntegerPcmFormat) -> Result<bool, Box<dyn Error>> {
        self.route_checks += 1;
        if self.fail_route_check == Some(self.route_checks) {
            self.consumed
                .set(self.consume_before_failure.min(self.stream_frames));
            return Err("selected native device ID changed".into());
        }
        if self.refuse_bits == Some(format.bits_per_sample()) {
            return Err("native route does not support the next source precision".into());
        }
        Ok(self.source.is_some_and(|held| held != format))
    }
    fn prepare_exact(
        &mut self,
        format: IntegerPcmFormat,
    ) -> Result<ExactOutputFormat, Box<dyn Error>> {
        if self.source != Some(format) || self.closed {
            assert!(
                self.source.is_none() || self.closed,
                "format changes must drain"
            );
            self.source = Some(format);
            self.opens += 1;
            self.stream_frames = 0;
            self.consumed.set(0);
            self.closed = false;
        }
        Ok(ExactOutputFormat::new(
            format.sample_rate(),
            format.layout(),
            ExactSampleRepresentation::Signed32Le,
            Some(24),
        )?)
    }
    fn ensure_started(&mut self) -> Res {
        if self.fail_lookahead {
            self.stalled_lookahead_polls.set(Some(0));
        } else {
            self.consumed.set(self.stream_frames);
        }
        Ok(())
    }
    fn begin_drain(&mut self) -> Res {
        self.closed = true;
        self.consumed.set(if self.fail_drain {
            self.consume_before_failure.min(self.stream_frames)
        } else {
            self.stream_frames
        });
        Ok(())
    }
    fn drain_progress(&mut self) -> Result<output::DrainProgress, Box<dyn Error>> {
        if self.fail_drain {
            return Err("simulated strict host failure".into());
        }
        Ok(output::DrainProgress {
            drained: self.closed,
            consumed_frames: Some(self.consumed.get()),
        })
    }
    fn host_tail(&self) -> Duration {
        Duration::ZERO
    }
    fn finish(&mut self) -> Res {
        assert_eq!(self.consumed.get(), self.stream_frames);
        self.finished += 1;
        Ok(())
    }
    fn abort(&mut self) -> Res {
        self.aborted = true;
        self.consumed.set(0);
        if self.fail_abort {
            Err("simulated strict host stop failure".into())
        } else {
            Ok(())
        }
    }
}

pub(super) fn drive<O: SessionOutput>(
    paths: &[PathBuf],
    sink: &mut O,
    options: crate::args::PlaybackOptions,
) -> (Res, Vec<HistoryItem>) {
    drive_controlled(paths, sink, options, None)
}

fn drive_controlled<O: SessionOutput>(
    paths: &[PathBuf],
    sink: &mut O,
    options: crate::args::PlaybackOptions,
    controls: Option<&Controls>,
) -> (Res, Vec<HistoryItem>) {
    let directory = Path::new("unused-strict-normalization-cache");
    let mut normalization =
        ReadyNormalization::new(paths, false, None, directory, NormalizationMode::Off).unwrap();
    let mut order = PlaybackOrder::new(paths, None, &options).unwrap();
    let (sender, receiver) = mpsc::sync_channel(paths.len().max(64) + 1);
    let result = play_selection_with(
        paths,
        None,
        &mut normalization,
        controls,
        sink,
        &sender,
        SelectionSettings {
            album_dsp: Default::default(),
            profile: None,
            normalization_mode: NormalizationMode::Off,
            tone: ToneControls::FLAT,
            order: &mut order,
            options,
        },
    );
    drop(sender);
    let records = receiver
        .into_iter()
        .map(|record| match record {
            PlaybackRecord::History(history) => history,
            PlaybackRecord::Loudness(_) => panic!("strict playback must not cache loudness"),
        })
        .collect();
    (result, records)
}

#[test]
fn the_single_driver_preserves_compatible_occurrences_and_partial_writes() {
    let path = fixture("playback-real24.flac");
    let expected = reference(&path).repeat(3);
    let mut sink = EligibleSink {
        maximum_frames: 37,
        ..Default::default()
    };
    let (result, records) = drive(
        &[path.clone(), path.clone(), path.clone()],
        &mut sink,
        Default::default(),
    );
    result.unwrap();
    assert_eq!(sink.samples, expected);
    assert_eq!(sink.opens, 1);
    assert_eq!(sink.finished, 1);
    assert_eq!(records.len(), 3);
    assert!(
        records
            .iter()
            .all(|record| record.path == path && record.completed && record.played_ms > 0)
    );
    assert!(!sink.aborted);
}

#[test]
fn the_driver_drains_previous_occurrences_before_reopening_a_different_format() {
    let paths = [fixture("playback-real24.flac"), fixture("track.wav")];
    let expected = [reference(&paths[0]), reference(&paths[1])].concat();
    let mut sink = EligibleSink::default();
    let (result, records) = drive(&paths, &mut sink, Default::default());
    result.unwrap();
    assert_eq!(sink.samples, expected);
    assert_eq!(sink.opens, 2);
    assert_eq!(sink.finished, 2);
    assert_eq!(records.len(), 2);
    assert!(records.iter().all(|record| record.completed));
}

#[test]
fn an_unsupported_later_source_is_refused_after_valid_prior_audio_drains() {
    let paths = [fixture("track.wav"), fixture("track.mp3")];
    let expected = reference(&paths[0]);
    let mut sink = EligibleSink::default();
    let (result, records) = drive(&paths, &mut sink, Default::default());
    assert!(result.is_err());
    assert_eq!(sink.samples, expected);
    assert_eq!(sink.finished, 1);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].path, paths[0]);
    assert!(records[0].completed);
}

#[test]
fn strict_seek_keeps_the_exact_suffix_and_never_claims_a_complete_listen() {
    let path = fixture("track.wav");
    let mut sink = EligibleSink::default();
    let (result, records) = drive(
        std::slice::from_ref(&path),
        &mut sink,
        crate::args::PlaybackOptions {
            seek_ms: 100,
            ..Default::default()
        },
    );
    result.unwrap();
    assert_eq!(sink.samples, reference(&path)[4410..]);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].played_ms, 150);
    assert!(!records[0].completed);
}

#[test]
fn decoded_duration_after_a_seek_rounds_total_source_frames_once() {
    let path = fixture("track.wav");
    for strict in [false, true] {
        let mut track = SourceTrack::open(&path, strict).unwrap();
        let rate = track.source_format().sample_rate();
        assert_eq!(rate, 44_100);
        let seek = track
            .seek_from_start(Duration::from_millis(1), || false)
            .unwrap();
        assert_eq!(seek.frames, 44);
        let mut decoded_frames = 0;
        while let Some(block) = track.read_block_observed(|_, _| {}).unwrap() {
            decoded_frames += block.frames() as u64;
        }
        assert_eq!(decoded_frames, 10_981);
        assert_eq!(source_duration_ms(seek.frames, decoded_frames, rate), 250);
    }
}

#[test]
fn strict_output_failure_records_only_consumed_audio_before_abort_resets_the_clock() {
    let path = fixture("track.wav");
    let mut sink = EligibleSink {
        fail_drain: true,
        consume_before_failure: 4410,
        ..Default::default()
    };
    let (result, records) = drive(&[path], &mut sink, Default::default());
    assert!(result.is_err());
    assert!(sink.aborted);
    assert_eq!(sink.consumed.get(), 0);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].played_ms, 100);
    assert!(!records[0].completed);
}

#[test]
fn strict_output_failure_survives_a_closed_history_channel() {
    let paths = [fixture("track.wav")];
    let options = crate::args::PlaybackOptions::default();
    let mut normalization = ReadyNormalization::new(
        &paths,
        false,
        None,
        Path::new("unused-strict-normalization-cache"),
        NormalizationMode::Off,
    )
    .unwrap();
    let mut order = PlaybackOrder::new(&paths, None, &options).unwrap();
    let (sender, receiver) = mpsc::sync_channel(1);
    drop(receiver);
    let mut sink = EligibleSink {
        fail_drain: true,
        consume_before_failure: 4410,
        ..Default::default()
    };

    let error = play_selection_with(
        &paths,
        None,
        &mut normalization,
        None,
        &mut sink,
        &sender,
        SelectionSettings {
            album_dsp: Default::default(),
            profile: None,
            normalization_mode: NormalizationMode::Off,
            tone: ToneControls::FLAT,
            order: &mut order,
            options,
        },
    )
    .unwrap_err()
    .to_string();

    assert!(sink.aborted);
    assert!(error.starts_with("simulated strict host failure"));
    assert!(error.contains("listening history worker stopped"));
}

#[cfg(unix)]
#[test]
fn m3_audit_failed_strict_stop_preserves_consumed_history_and_the_host_error() {
    let path = fixture("track.wav");
    let mut failures = Vec::new();
    for consumed in [4410_u64, 0] {
        let (actions, receiver) = mpsc::sync_channel(1);
        let controls = Controls::from_actions_for_test(receiver);
        let mut sink = EligibleSink {
            fail_abort: true,
            stop_after_frames: Some((consumed, actions)),
            ..Default::default()
        };
        let (result, records) = drive_controlled(
            std::slice::from_ref(&path),
            &mut sink,
            Default::default(),
            Some(&controls),
        );
        assert!(sink.stop_after_frames.is_none(), "the sink must emit Stop");
        assert!(sink.aborted);
        assert_eq!(sink.finished, 0);
        assert_eq!(sink.consumed_frames(), None, "abort retires its counter");
        let message = result.err().map(|error| error.to_string());
        if message.as_deref() != Some("simulated strict host stop failure") {
            failures.push(format!("consumed={consumed}: wrong failure {message:?}"));
        }
        let expected = usize::from(consumed > 0);
        if records.len() != expected {
            failures.push(format!(
                "consumed={consumed}: expected {expected} listening record, got {}",
                records.len()
            ));
        }
        if let Some(record) = records.first() {
            assert_eq!(record.path, path);
            assert_eq!(record.played_ms, 100);
            assert!(!record.completed);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn strict_effect_conflicts_are_refused_before_opening_a_source_or_sink() {
    for (mode, tone) in [
        (NormalizationMode::Track, ToneControls::FLAT),
        (NormalizationMode::Off, ToneControls::new(1.0, 0.0).unwrap()),
    ] {
        let paths = [PathBuf::from("missing.flac")];
        let options = crate::args::PlaybackOptions::default();
        let mut normalization = ReadyNormalization::new(
            &paths,
            false,
            None,
            Path::new("unused-strict-normalization-cache"),
            NormalizationMode::Off,
        )
        .unwrap();
        let mut order = PlaybackOrder::new(&paths, None, &options).unwrap();
        let (sender, receiver) = mpsc::sync_channel(64);
        let mut sink = EligibleSink::default();
        let result = play_selection_with(
            &paths,
            None,
            &mut normalization,
            None,
            &mut sink,
            &sender,
            SelectionSettings {
                album_dsp: Default::default(),
                profile: None,
                normalization_mode: mode,
                tone,
                order: &mut order,
                options,
            },
        );
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("normalization off and flat tone")
        );
        assert_eq!(sink.opens, 0);
        assert!(sink.samples.is_empty());
        assert!(receiver.try_recv().is_err());
    }
}

#[test]
fn strict_lookahead_starts_buffered_output_without_restarting_compatible_tracks() {
    let path = fixture("track.flac");
    let paths = vec![path.clone(); 65];
    let mut sink = EligibleSink::default();
    let (result, records) = drive(&paths, &mut sink, Default::default());
    result.unwrap();
    assert_eq!(sink.samples, reference(&path).repeat(65));
    assert_eq!(sink.opens, 1);
    assert_eq!(sink.finished, 1);
    assert_eq!(records.len(), 65);
    assert!(records.iter().all(|record| record.completed));
}

#[test]
fn a_device_failure_during_full_lookahead_stops_the_driver() {
    let path = fixture("track.flac");
    let paths = vec![path.clone(); timeline::MAX_PENDING + 1];
    let mut sink = EligibleSink {
        fail_lookahead: true,
        ..Default::default()
    };
    let (result, records) = drive(&paths, &mut sink, Default::default());
    assert_eq!(
        result.unwrap_err().to_string(),
        "simulated native device failure during lookahead"
    );
    assert!(sink.aborted);
    assert_eq!(sink.finished, 0);
    assert_eq!(sink.samples, reference(&path).repeat(timeline::MAX_PENDING));
    assert!(records.is_empty());
}

#[derive(Default)]
struct ProcessedSink {
    write_delay: Duration,
    bytes: Vec<u8>,
    format: Option<PcmFormat>,
    closed: bool,
    integer_output: Option<(&'static str, &'static str)>,
}

impl Write for ProcessedSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.bytes.extend_from_slice(bytes);
        if !self.write_delay.is_zero() {
            std::thread::sleep(self.write_delay);
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl PlaybackOutput for ProcessedSink {
    fn pause(&self) -> Res {
        Ok(())
    }
    fn resume(&self) -> Res {
        Ok(())
    }
}

impl SessionOutput for ProcessedSink {
    fn stage_description(&self) -> &'static str {
        self.integer_output
            .map_or("test output", |(_, stage)| stage)
    }
    fn integer_description(&self) -> Option<&'static str> {
        self.integer_output.map(|(description, _)| description)
    }
    fn needs_reopen(&mut self, format: PcmFormat) -> Result<bool, Box<dyn Error>> {
        Ok(self.format.is_some_and(|held| held != format))
    }
    fn prepare(&mut self, format: PcmFormat) -> Result<PcmFormat, Box<dyn Error>> {
        self.format = Some(format);
        self.closed = false;
        Ok(format)
    }
    fn begin_drain(&mut self) -> Res {
        self.closed = true;
        Ok(())
    }
    fn drain_progress(&mut self) -> Result<output::DrainProgress, Box<dyn Error>> {
        Ok(output::DrainProgress {
            drained: self.closed,
            consumed_frames: None,
        })
    }
    fn host_tail(&self) -> Duration {
        Duration::ZERO
    }
    fn finish(&mut self) -> Res {
        Ok(())
    }
}

#[test]
fn integer_output_description_matches_the_admitted_dither_policy() {
    const CHILD: &str = "AEDE_M3_INTEGER_DESCRIPTION_CHILD";
    const DONE: &str = "INTEGER_DESCRIPTION_CHILD_COMPLETED";
    let cases = [
        (
            "without-effects",
            "native integer; exact mapping when representable, otherwise TPDF quantization",
        ),
        ("dsp-profile", "native integer with TPDF dither"),
    ];
    let path = fixture("track.wav");
    let original = std::fs::read(&path).unwrap();
    if let Ok(mode) = std::env::var(CHILD) {
        let (_, stage) = cases
            .iter()
            .find(|(name, _)| *name == mode.as_str())
            .expect("a known isolated description scenario");
        let integer = IntegerFileDecoder::open(&path).unwrap();
        assert_eq!(integer.format().bits_per_sample(), 16);
        let track = SourceTrack::open(&path, false).unwrap();
        let sink = ProcessedSink {
            integer_output: Some(("signed 16-bit PCM", stage)),
            ..Default::default()
        };
        let profile = (mode == "dsp-profile").then(aede_audio::playback::PlaybackProfile::neutral);
        assert_eq!(
            describe_track(
                &track,
                track.format(),
                &sink,
                &PlaybackSettings {
                    normalization_mode: NormalizationMode::Off,
                    selected_gain: None,
                    tone: ToneControls::FLAT,
                },
                false,
                TrackDisplay {
                    label: "16-bit source",
                    spectrum: false,
                    profile: profile.as_ref(),
                },
            )
            .unwrap(),
            0.
        );
        assert!(sink.bytes.is_empty());
        assert!(sink.format.is_none());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        println!("{DONE}");
        return;
    }
    let mut failures = Vec::new();
    for (mode, stage) in cases {
        let sink = ProcessedSink {
            integer_output: Some(("signed 16-bit PCM", stage)),
            ..Default::default()
        };
        let output = crate::commands::fetch_test_capture::current_test(CHILD, mode);
        let stdout = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() || !stdout.contains(DONE) {
            failures.push(format!(
                "{mode}: child did not complete: {}\n{stdout}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let actual = stdout
            .lines()
            .find_map(|line| line.find("Output: ").map(|at| &line[at..]));
        let expected = format!(
            "Output: {} ({})",
            sink.integer_description().unwrap(),
            sink.stage_description()
        );
        if actual != Some(expected.as_str()) {
            failures.push(format!("{mode}: expected {expected:?}, got {actual:?}"));
        }
    }
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_same_driver_preserves_existing_processed_playback_and_history() {
    let path = fixture("playback-stereo.flac");
    let mut decoder = aede_core::playback::decoder::FileDecoder::open(&path).unwrap();
    let mut raw = vec![0.0; usize::from(decoder.channels()) * 31];
    let mut expected = Vec::new();
    loop {
        let frames = decoder.read_frames(&mut raw).unwrap();
        if frames == 0 {
            break;
        }
        for sample in &raw[..frames * usize::from(decoder.channels())] {
            expected.extend_from_slice(&sample.to_le_bytes());
        }
    }
    let paths = [path.clone(), path.clone()];
    let options = crate::args::PlaybackOptions::default();
    let mut normalization = ReadyNormalization::new(
        &paths,
        false,
        None,
        Path::new("unused-strict-normalization-cache"),
        NormalizationMode::Off,
    )
    .unwrap();
    let mut order = PlaybackOrder::new(&paths, None, &options).unwrap();
    let (sender, receiver) = mpsc::sync_channel(64);
    let mut sink = ProcessedSink::default();
    play_selection_with(
        &paths,
        None,
        &mut normalization,
        None,
        &mut sink,
        &sender,
        SelectionSettings {
            album_dsp: Default::default(),
            profile: None,
            normalization_mode: NormalizationMode::Off,
            tone: ToneControls::FLAT,
            order: &mut order,
            options,
        },
    )
    .unwrap();
    assert_eq!(sink.bytes, expected.repeat(2));
    drop(sender);
    let histories = receiver.into_iter().collect::<Vec<_>>();
    assert_eq!(histories.len(), 2);
    assert!(histories.iter().all(|record| matches!(record, PlaybackRecord::History(history) if history.path == path && history.completed && history.played_ms > 0)));
}

#[test]
fn the_driver_refuses_a_strict_sink_accepting_only_one_channel_of_a_frame() {
    let path = fixture("playback-stereo.flac");
    let mut sink = EligibleSink {
        incomplete_frame: true,
        ..Default::default()
    };
    let (result, records) = drive(&[path], &mut sink, Default::default());
    assert!(result.unwrap_err().to_string().contains("incomplete frame"));
    assert!(sink.aborted);
    assert_eq!(sink.samples.len(), 1);
    assert!(records.is_empty());
}

#[test]
fn compatible_next_occurrences_revalidate_the_selected_route_before_submission() {
    let path = fixture("track.wav");
    let mut sink = EligibleSink {
        fail_route_check: Some(2),
        consume_before_failure: 4410,
        ..Default::default()
    };
    let (result, records) = drive(&[path.clone(), path.clone()], &mut sink, Default::default());
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("device ID changed")
    );
    assert_eq!(sink.route_checks, 2);
    assert_eq!(sink.samples, reference(&path));
    assert!(sink.aborted);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].played_ms, 100);
    assert!(!records[0].completed);
}

#[test]
fn a_later_route_refusal_drains_valid_prior_pcm_without_skipping_or_fallback() {
    let paths = [fixture("playback-real24.flac"), fixture("track.wav")];
    let mut sink = EligibleSink {
        refuse_bits: Some(16),
        ..Default::default()
    };
    let (result, records) = drive(&paths, &mut sink, Default::default());
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("next source precision")
    );
    assert_eq!(sink.samples, reference(&paths[0]));
    assert_eq!(sink.opens, 1);
    assert_eq!(sink.finished, 1);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].path, paths[0]);
    assert!(records[0].completed);
}

#[test]
fn strict_failure_retains_an_earlier_completed_visit_and_only_the_later_consumed_prefix() {
    let path = fixture("track.wav");
    let mut sink = EligibleSink {
        fail_drain: true,
        consume_before_failure: 11025 + 4410,
        ..Default::default()
    };
    let (result, records) = drive(&[path.clone(), path], &mut sink, Default::default());
    assert!(result.is_err());
    assert!(sink.aborted);
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].played_ms, 250);
    assert!(records[0].completed);
    assert_eq!(records[1].played_ms, 100);
    assert!(!records[1].completed);
}

struct DigestFiles {
    root: PathBuf,
    good: PathBuf,
    bad: PathBuf,
    later: PathBuf,
    data: PathBuf,
}

impl DigestFiles {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "aede_policy_digest_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        let good = root.join("good.flac");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/normalization.flac"),
            &good,
        )
        .unwrap();
        let mut bytes = std::fs::read(&good).unwrap();
        assert_eq!(&bytes[..4], b"fLaC");
        assert_eq!(bytes[4] & 0x7f, 0);
        assert_eq!(&bytes[5..8], &[0, 0, 34]);
        assert!(bytes[26..42].iter().any(|&byte| byte != 0));
        // Preserve every encoded frame and its CRC; only the reference digest
        // changes. DSP and gain must never obscure this source verification.
        bytes[26] ^= 1;
        let bad = root.join("bad.flac");
        std::fs::write(&bad, bytes).unwrap();
        let later = root.join("later.flac");
        std::fs::copy(&good, &later).unwrap();
        let data = root.join("data");
        Self {
            root,
            good,
            bad,
            later,
            data,
        }
    }
}

impl Drop for DigestFiles {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn assert_digest_failure<O: SessionOutput>(
    files: &DigestFiles,
    sink: &mut O,
    normalization_mode: NormalizationMode,
    tone: ToneControls,
) {
    let paths = [files.good.clone(), files.bad.clone(), files.later.clone()];
    let options = crate::args::PlaybackOptions::default();
    let mut normalization =
        ReadyNormalization::new(&paths, false, None, &files.data, normalization_mode).unwrap();
    let mut order = PlaybackOrder::new(&paths, None, &options).unwrap();
    let (sender, receiver) = mpsc::sync_channel(64);
    let result = play_selection_with(
        &paths,
        None,
        &mut normalization,
        None,
        sink,
        &sender,
        SelectionSettings {
            album_dsp: Default::default(),
            profile: None,
            normalization_mode,
            tone,
            order: &mut order,
            options,
        },
    );
    assert!(result.unwrap_err().to_string().contains("MD5"));
    drop(sender);
    let histories = receiver
        .into_iter()
        .map(|record| match record {
            PlaybackRecord::History(history) => history,
            PlaybackRecord::Loudness(_) => panic!(
                "matching gain tags and an invalid source must not produce loudness captures"
            ),
        })
        .collect::<Vec<_>>();
    assert_eq!(histories.len(), 2);
    assert_eq!(histories[0].path, files.good);
    assert!(histories[0].completed);
    assert_eq!(histories[0].played_ms, 250);
    assert_eq!(histories[1].path, files.bad);
    assert!(!histories[1].completed);
    assert!(histories[1].played_ms > 0 && histories[1].played_ms <= 250);
    assert_eq!(
        order.current(),
        Some(1),
        "the later source was never visited"
    );
    assert!(
        aede_core::conclusions::load(&aede_core::conclusions::conclusions_path(&files.data))
            .unwrap()
            .is_none()
    );
}

#[test]
fn all_three_driver_paths_verify_original_flac_md5_before_accepting_source_completion() {
    let files = DigestFiles::new();
    let mut without_effects = ProcessedSink {
        write_delay: Duration::from_millis(1),
        ..Default::default()
    };
    assert_digest_failure(
        &files,
        &mut without_effects,
        NormalizationMode::Off,
        ToneControls::FLAT,
    );
    let mut dsp = ProcessedSink {
        write_delay: Duration::from_millis(1),
        ..Default::default()
    };
    assert_digest_failure(
        &files,
        &mut dsp,
        NormalizationMode::Track,
        ToneControls::new(3.0, -2.0).unwrap(),
    );
    assert!(!without_effects.bytes.is_empty());
    assert!(!dsp.bytes.is_empty());
    assert_ne!(
        without_effects.bytes, dsp.bytes,
        "nonzero metadata gain and tone actually ran"
    );
    let mut strict = EligibleSink {
        consume_writes: true,
        ..Default::default()
    };
    assert_digest_failure(
        &files,
        &mut strict,
        NormalizationMode::Off,
        ToneControls::FLAT,
    );
    assert!(strict.aborted);
    let expected = reference(&files.good);
    assert_eq!(&strict.samples[..expected.len()], expected);
    assert!(strict.samples.len() > expected.len());
    assert!(strict.samples.len() <= expected.len() * 2);
}

#[test]
fn catalogue_sacd_selection_keeps_track_coordinates_through_cli_decode_and_history() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../aede-audio/tests/fixtures/sacd/dst-stereo.iso")
        .canonicalize()
        .unwrap();
    let metadata = std::fs::metadata(&path).unwrap();
    let catalog = aede_core::model::build(
        vec![aede_core::model::ScannedFile {
            path: path.to_str().unwrap().into(),
            size: metadata.len(),
            mtime: aede_core::clock::mtime_seconds(&metadata),
            tags: aede_core::tags::read(&path).unwrap(),
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![],
        0,
        &[],
    );
    let album = resolve("Generated SACD fixture", Some(&catalog), None).unwrap();
    assert_eq!(album.paths, vec![path.clone(), path.clone()]);
    assert_ne!(album.selections[0], album.selections[1]);
    let selected = resolve("Generated track 2", Some(&catalog), None).unwrap();
    assert_eq!(selected.paths, vec![path.clone()]);
    assert_eq!(selected.selections, vec![catalog.tracks[1].sacd]);
    let labels = playing_labels_selected(&selected.paths, &selected.selections, Some(&catalog));
    assert_eq!(labels, vec!["Generated SACD fixture — Generated track 2"]);
    let paths = &selected.paths;
    for seek_ms in [0, 10] {
        let options = crate::args::PlaybackOptions {
            seek_ms,
            ..Default::default()
        };
        let mut normalization = ReadyNormalization::new(
            paths,
            false,
            Some(&catalog),
            Path::new("unused-sacd-cache"),
            NormalizationMode::Off,
        )
        .unwrap()
        .with_selections(&selected.selections)
        .unwrap();
        let mut order =
            PlaybackOrder::new_selected(paths, &selected.selections, Some(&catalog), &options)
                .unwrap();
        let (sender, receiver) = mpsc::sync_channel(64);
        let mut sink = ProcessedSink::default();
        play_selection_with(
            paths,
            Some(&catalog),
            &mut normalization,
            None,
            &mut sink,
            &sender,
            SelectionSettings {
                album_dsp: Default::default(),
                profile: None,
                normalization_mode: NormalizationMode::Off,
                tone: ToneControls::FLAT,
                order: &mut order,
                options,
            },
        )
        .unwrap();
        assert_eq!(
            sink.bytes.len(),
            (4704 - seek_ms as usize * 88200 / 1000) * 2 * 8
        );
        drop(sender);
        let records = receiver.into_iter().collect::<Vec<_>>();
        assert_eq!(records.len(), 1);
        let PlaybackRecord::History(history) = &records[0] else {
            panic!("history")
        };
        assert_eq!(history.selection, catalog.tracks[1].sacd);
        assert_eq!(history.path, path);
        assert_eq!(
            history.completed,
            seek_ms == 0,
            "seeking does not count as a complete track listen"
        );
    }
}

#[test]
fn m3_audit_image_member_lyrics_follow_the_selected_track_without_container_fallback() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory =
        std::env::temp_dir().join(format!("aede_image_lyrics_{}_{nonce}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("disc.iso");
    std::fs::copy(fixture("../data-images/bridge.iso"), &path).unwrap();
    let sidecar = directory.join("disc.lrc");
    std::fs::write(&sidecar, "[00:00]Container words must not leak").unwrap();
    let mut tags = aede_core::tags::read(&path).unwrap();
    let members = &mut tags.data_image.as_mut().unwrap().entries;
    assert_eq!(members.len(), 2);
    for (index, member) in members.iter_mut().enumerate() {
        // RawTags::insert appends values; replace this fixture's textual metadata.
        member.tags.fields.clear();
        member
            .tags
            .insert("title", format!("Image lyric member {index}"));
        member.tags.insert("album", "Image lyric selection");
        member.tags.insert("albumartist", "Image ensemble");
        member.tags.insert("artist", "Image ensemble");
        member.tags.insert("tracknumber", (index + 1).to_string());
        member
            .tags
            .insert("lyrics", format!("[00:00]Member {index} words"));
    }
    let metadata = std::fs::metadata(&path).unwrap();
    let mut catalog = aede_core::model::build(
        vec![aede_core::model::ScannedFile {
            path: path.to_str().unwrap().into(),
            size: metadata.len(),
            mtime: aede_core::clock::mtime_seconds(&metadata),
            tags,
            folder_cover: None,
            sidecar: Some(sidecar.to_str().unwrap().into()),
            integrity: None,
            fingerprint: None,
        }],
        vec![],
        0,
        &[],
    );
    catalog.file_mtime_subseconds.insert(
        path.to_str().unwrap().into(),
        aede_core::clock::mtime_subseconds(&metadata),
    );
    let shape = |catalog: &Catalog| {
        catalog
            .tracks
            .iter()
            .map(|track| {
                (
                    track.title.clone(),
                    track
                        .release_id
                        .and_then(|id| catalog.release(id))
                        .map(|release| release.title.clone()),
                    track.image_member.is_some(),
                    catalog
                        .image_entry(track)
                        .and_then(|member| member.tags.first("lyrics"))
                        .map(str::to_owned),
                )
            })
            .collect::<Vec<_>>()
    };
    let expected_shape = (0..2)
        .map(|index| {
            (
                format!("Image lyric member {index}"),
                Some("Image lyric selection".to_owned()),
                true,
                Some(format!("[00:00]Member {index} words")),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        shape(&catalog),
        expected_shape,
        "built graph must retain the fixture member metadata: {:?}",
        catalog.files[0].data_image
    );
    let catalog = store::from_json(&store::to_json(&catalog)).unwrap();
    assert_eq!(
        shape(&catalog),
        expected_shape,
        "roundtrip must retain the fixture member metadata: {:?}",
        catalog.files[0].data_image
    );
    for include_lyrics in [true, false] {
        let mut catalog = catalog.clone();
        if !include_lyrics {
            for entry in &mut catalog.files[0].data_image.as_mut().unwrap().entries {
                entry.tags.fields.remove("lyrics");
            }
        }
        let files = catalog
            .files
            .iter()
            .map(|file| (Path::new(&file.path), file))
            .collect();
        for index in 0..2 {
            let title = format!("Image lyric member {index}");
            let selection = resolve(&title, Some(&catalog), None).unwrap();
            assert_eq!(selection.paths.as_slice(), std::slice::from_ref(&path));
            assert_eq!(selection.image_members.len(), 1);
            assert!(
                selection.image_members[0]
                    .as_ref()
                    .unwrap()
                    .tags
                    .first("lyrics")
                    .is_none()
            );
            let normalization = ReadyNormalization::new(
                &selection.paths,
                false,
                Some(&catalog),
                &directory,
                NormalizationMode::Off,
            )
            .unwrap()
            .with_selections(&selection.selections)
            .unwrap()
            .with_image_members(&selection.image_members)
            .unwrap();
            let current = current_lyrics_source(
                0,
                &selection.paths[0],
                &normalization,
                Some(&catalog),
                Some(&files),
            )
            .current
            .unwrap();
            let actual = aede_core::lyrics::read_current(current)
                .unwrap()
                .map(|lyrics| lyrics.text());
            assert_eq!(
                actual,
                include_lyrics.then(|| format!("Member {index} words"))
            );
            let track = catalog
                .tracks
                .iter()
                .find(|track| track.title == title)
                .unwrap();
            assert_eq!(
                catalog
                    .lyrics_of_track(track.id)
                    .map(|lyrics| lyrics.text()),
                include_lyrics.then(|| format!("Member {index} words"))
            );
        }
    }
    for precise in [true, false] {
        for include_lyrics in [true, false] {
            let mut catalog = catalog.clone();
            if !precise {
                catalog.file_mtime_subseconds.clear();
            }
            if !include_lyrics {
                for entry in &mut catalog.files[0].data_image.as_mut().unwrap().entries {
                    entry.tags.fields.remove("lyrics");
                }
            }
            let catalog = store::from_json(&store::to_json(&catalog)).unwrap();
            let files = catalog
                .files
                .iter()
                .map(|file| (Path::new(&file.path), file))
                .collect();
            let mut display = lyrics::PlaybackLyrics::new();
            for index in 0..2 {
                let title = format!("Image lyric member {index}");
                let selection = resolve(&title, Some(&catalog), None).unwrap();
                assert_eq!(selection.paths.as_slice(), std::slice::from_ref(&path));
                let normalization = ReadyNormalization::new(
                    &selection.paths,
                    false,
                    Some(&catalog),
                    &directory,
                    NormalizationMode::Off,
                )
                .unwrap()
                .with_selections(&selection.selections)
                .unwrap()
                .with_image_members(&selection.image_members)
                .unwrap();
                let current = current_lyrics_source(
                    0,
                    &selection.paths[0],
                    &normalization,
                    Some(&catalog),
                    Some(&files),
                );
                display
                    .begin(index + 1, &selection.paths[0], current)
                    .unwrap();
                let rows = display.rows_at_start_for_test(index + 1, &title);
                assert!(
                    rows.iter().all(|row| !row.contains("Container words")),
                    "precise={precise} lyrics={include_lyrics} member={index}: {rows:?}"
                );
                if precise && include_lyrics {
                    assert!(
                        rows.iter()
                            .any(|row| row.contains(&format!("Member {index} words"))),
                        "{rows:?}"
                    );
                } else {
                    assert!(
                        rows.iter().any(|row| row.contains("No local lyrics")),
                        "{rows:?}"
                    );
                }
            }
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn m3_audit_sacd_lyric_display_never_uses_physical_image_words() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory =
        std::env::temp_dir().join(format!("aede_sacd_lyrics_{}_{nonce}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("disc.iso");
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../aede-audio/tests/fixtures/sacd/dst-stereo.iso"),
        &path,
    )
    .unwrap();
    let sidecar = directory.join("disc.lrc");
    std::fs::write(&sidecar, "[00:00]Container SACD words must not leak").unwrap();
    let metadata = std::fs::metadata(&path).unwrap();
    let mut catalog = aede_core::model::build(
        vec![aede_core::model::ScannedFile {
            path: path.to_str().unwrap().into(),
            size: metadata.len(),
            mtime: aede_core::clock::mtime_seconds(&metadata),
            tags: aede_core::tags::read(&path).unwrap(),
            folder_cover: None,
            sidecar: Some(sidecar.to_str().unwrap().into()),
            integrity: None,
            fingerprint: None,
        }],
        vec![],
        0,
        &[],
    );
    catalog.file_mtime_subseconds.insert(
        path.to_str().unwrap().into(),
        aede_core::clock::mtime_subseconds(&metadata),
    );
    let ordinary = directory.join("ordinary.wav");
    std::fs::copy(fixture("track.wav"), &ordinary).unwrap();
    std::fs::write(
        directory.join("ordinary.lrc"),
        "[00:00]Ordinary local words",
    )
    .unwrap();
    let mut display = lyrics::PlaybackLyrics::new();
    let ordinary_paths = [ordinary.clone()];
    let normalization = ReadyNormalization::new(
        &ordinary_paths,
        false,
        None,
        &directory,
        NormalizationMode::Off,
    )
    .unwrap();
    let source = current_lyrics_source(0, &ordinary, &normalization, None, None);
    display.begin(1, &ordinary, source).unwrap();
    let rows = display.rows_at_start_for_test(1, "ordinary source");
    assert!(
        rows.iter().any(|row| row.contains("Ordinary local words")),
        "{rows:?}"
    );

    for (index, precise) in [true, false].into_iter().enumerate() {
        let mut catalog = catalog.clone();
        if !precise {
            catalog.file_mtime_subseconds.clear();
        }
        let catalog = store::from_json(&store::to_json(&catalog)).unwrap();
        assert_eq!(
            catalog
                .file_mtime_subseconds
                .contains_key(path.to_str().unwrap()),
            precise
        );
        let selection = resolve("Generated track 2", Some(&catalog), None).unwrap();
        assert_eq!(selection.paths.as_slice(), std::slice::from_ref(&path));
        assert_eq!(selection.selections, vec![catalog.tracks[1].sacd]);
        assert!(selection.selections[0].is_some());
        assert!(catalog.lyrics_of_track(catalog.tracks[1].id).is_none());
        let files = catalog
            .files
            .iter()
            .map(|file| (Path::new(&file.path), file))
            .collect();
        let normalization = ReadyNormalization::new(
            &selection.paths,
            false,
            Some(&catalog),
            &directory,
            NormalizationMode::Off,
        )
        .unwrap()
        .with_selections(&selection.selections)
        .unwrap()
        .with_image_members(&selection.image_members)
        .unwrap();
        let current = current_lyrics_source(
            0,
            &selection.paths[0],
            &normalization,
            Some(&catalog),
            Some(&files),
        );
        display
            .begin(index + 2, &selection.paths[0], current)
            .unwrap();
        let rows = display.rows_at_start_for_test(index + 2, "selected SACD track");
        assert!(
            rows.iter().all(|row| !row.contains("Container SACD words")),
            "precise={precise}: {rows:?}"
        );
        assert!(
            rows.iter().any(|row| row.contains("No local lyrics")),
            "{rows:?}"
        );
        assert!(
            rows.iter().all(|row| !row.contains("Ordinary local words")),
            "{rows:?}"
        );
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn catalogue_data_image_selection_decodes_only_the_named_member_and_keeps_its_history_key() {
    let path = fixture("../data-images/bridge.iso").canonicalize().unwrap();
    let metadata = std::fs::metadata(&path).unwrap();
    let catalog = aede_core::model::build(
        vec![aede_core::model::ScannedFile {
            path: path.to_str().unwrap().into(),
            size: metadata.len(),
            mtime: aede_core::clock::mtime_seconds(&metadata),
            tags: aede_core::tags::read(&path).unwrap(),
            folder_cover: None,
            sidecar: None,
            integrity: None,
            fingerprint: None,
        }],
        vec![],
        0,
        &[],
    );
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
    let selection = resolve(&track.title, Some(&catalog), None).unwrap();
    assert_eq!(selection.paths, vec![path.clone()]);
    assert_eq!(
        selection.image_members[0].as_ref().unwrap().path,
        "Album/02 Été.wav"
    );
    let mut normalization = ReadyNormalization::new(
        &selection.paths,
        false,
        Some(&catalog),
        Path::new("unused-image-cache"),
        NormalizationMode::Off,
    )
    .unwrap()
    .with_image_members(&selection.image_members)
    .unwrap();
    let options = crate::args::PlaybackOptions::default();
    let mut order = PlaybackOrder::new_sources(
        &selection.paths,
        &selection.selections,
        &selection.image_members,
        Some(&catalog),
        &options,
    )
    .unwrap();
    let (sender, receiver) = mpsc::sync_channel(64);
    let mut sink = ProcessedSink::default();
    play_selection_with(
        &selection.paths,
        Some(&catalog),
        &mut normalization,
        None,
        &mut sink,
        &sender,
        SelectionSettings {
            album_dsp: Default::default(),
            profile: None,
            normalization_mode: NormalizationMode::Off,
            tone: ToneControls::FLAT,
            order: &mut order,
            options,
        },
    )
    .unwrap();
    assert_eq!(sink.bytes.len(), 441 * 2 * 8);
    drop(sender);
    let records = receiver.into_iter().collect::<Vec<_>>();
    assert_eq!(records.len(), 1);
    let PlaybackRecord::History(history) = &records[0] else {
        panic!("history");
    };
    assert_eq!(
        history.path.to_str().unwrap(),
        track.source_key(path.to_str().unwrap())
    );
    assert!(history.selection.is_none());
    assert!(history.completed);
}

#[test]
fn an_album_offset_without_loudness_evidence_is_independent_of_requested_target() {
    let paths = vec![fixture("playback-stereo.flac")];
    let mut correction = aede_audio::playback::PlaybackProfile::neutral();
    correction.preamp = -6.;
    let album =
        std::sync::Arc::new(aede_audio::playback::AlbumProfile::from_profile(&correction).unwrap());
    let render = |target| {
        let options = crate::args::PlaybackOptions::default();
        let mut profile = aede_audio::playback::PlaybackProfile::neutral();
        profile.normalize = aede_audio::playback::Normalization::Album;
        profile.render.target_lufs = target;
        let mut normalization = ReadyNormalization::new(
            &paths,
            false,
            None,
            Path::new("unused-album-gain-cache"),
            NormalizationMode::Off,
        )
        .unwrap();
        let mut order =
            PlaybackOrder::new_sources(&paths, &[None], &[None], None, &options).unwrap();
        let (sender, _receiver) = mpsc::sync_channel(64);
        let mut sink = ProcessedSink::default();
        play_selection_with(
            &paths,
            None,
            &mut normalization,
            None,
            &mut sink,
            &sender,
            SelectionSettings {
                album_dsp: [(paths[0].to_str().unwrap().to_string(), album.clone())].into(),
                profile: Some(profile),
                normalization_mode: NormalizationMode::Off,
                tone: ToneControls::FLAT,
                order: &mut order,
                options,
            },
        )
        .unwrap();
        sink.bytes
    };
    assert_eq!(render(-18.), render(-23.));
}

#[cfg(unix)]
struct LookaheadOccurrenceOutput {
    format: Option<PcmFormat>,
    accepted_frames: u64,
    consumed: u64,
    first_source_frames: u64,
    next: Option<mpsc::SyncSender<Action>>,
    command_position: Option<(u64, u64)>,
    aborts: usize,
    closed: bool,
}

#[cfg(unix)]
impl Write for LookaheadOccurrenceOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let frame_bytes = usize::from(self.format.unwrap().channels()) * 8;
        assert!(bytes.len().is_multiple_of(frame_bytes));
        self.accepted_frames += (bytes.len() / frame_bytes) as u64;
        if self.next.is_some() {
            self.consumed = self.accepted_frames.min(4410);
            if self.accepted_frames > self.first_source_frames {
                self.command_position = Some((self.accepted_frames, self.consumed));
                self.next.take().unwrap().send(Action::Next).unwrap();
            }
        } else {
            self.consumed = self.accepted_frames;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(unix)]
impl PlaybackOutput for LookaheadOccurrenceOutput {
    fn consumed_frames(&self) -> Option<u64> {
        Some(self.consumed)
    }

    fn pause(&self) -> Res {
        Ok(())
    }

    fn resume(&self) -> Res {
        Ok(())
    }
}

#[cfg(unix)]
impl SessionOutput for LookaheadOccurrenceOutput {
    fn needs_reopen(&mut self, format: PcmFormat) -> Result<bool, Box<dyn Error>> {
        Ok(self.format.is_some_and(|held| held != format))
    }

    fn prepare(&mut self, format: PcmFormat) -> Result<PcmFormat, Box<dyn Error>> {
        self.format = Some(format);
        self.closed = false;
        Ok(format)
    }

    fn begin_drain(&mut self) -> Res {
        self.closed = true;
        self.consumed = self.accepted_frames;
        Ok(())
    }

    fn drain_progress(&mut self) -> Result<output::DrainProgress, Box<dyn Error>> {
        Ok(output::DrainProgress {
            drained: self.closed,
            consumed_frames: Some(self.consumed),
        })
    }

    fn host_tail(&self) -> Duration {
        Duration::ZERO
    }

    fn finish(&mut self) -> Res {
        assert!(self.closed);
        Ok(())
    }

    fn abort(&mut self) -> Res {
        self.aborts += 1;
        self.accepted_frames = 0;
        self.consumed = 0;
        self.format = None;
        self.closed = false;
        Ok(())
    }
}

#[cfg(unix)]
#[test]
fn m3_audit_next_targets_the_heard_occurrence_after_the_successor_submits_pcm() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "aede_lookahead_occurrence_{}_{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&directory).unwrap();
    let paths = ["first.wav", "second.wav", "third.wav"].map(|name| directory.join(name));
    for path in &paths {
        std::fs::copy(fixture("track.wav"), path).unwrap();
    }
    let format = IntegerFileDecoder::open(&paths[0]).unwrap().format();
    assert_eq!(format.sample_rate(), 44_100);
    assert_eq!(format.channels(), 1);
    let first_source_frames = reference(&paths[0]).len() as u64;
    assert_eq!(first_source_frames, 11_025);
    let (actions, receiver) = mpsc::sync_channel(1);
    let controls = Controls::from_actions_for_test(receiver);
    let mut output = LookaheadOccurrenceOutput {
        format: None,
        accepted_frames: 0,
        consumed: 0,
        first_source_frames,
        next: Some(actions),
        command_position: None,
        aborts: 0,
        closed: false,
    };
    let (result, records) =
        drive_controlled(&paths, &mut output, Default::default(), Some(&controls));
    result.unwrap();
    let (submitted, consumed) = output.command_position.unwrap();
    assert!(
        submitted > first_source_frames,
        "the second occurrence must have submitted PCM"
    );
    assert_eq!(
        consumed, 4410,
        "the listener is still 100 ms into the first occurrence"
    );
    assert!(
        submitted - consumed <= 22_050,
        "native lookahead stays within 500 ms"
    );
    assert_eq!(output.aborts, 1, "the actual driver must handle Next");
    let completed = records
        .iter()
        .filter(|record| record.completed)
        .map(|record| record.path.clone())
        .collect::<Vec<_>>();
    std::fs::remove_dir_all(directory).unwrap();
    assert!(
        completed.contains(&paths[2]),
        "the remaining queue must finish: {completed:?}"
    );
    assert!(
        completed.contains(&paths[1]),
        "Next from the heard first occurrence must restart its queued successor, not skip it: {completed:?}"
    );
    assert_eq!(
        records
            .iter()
            .filter(|record| record.path == paths[1])
            .count(),
        1,
        "the unconsumed prefetch must not create a second listening event when replayed"
    );
}
