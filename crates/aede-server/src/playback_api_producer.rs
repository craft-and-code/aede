//! Blocking PCM/DSP or original-bit production for a finite, occurrence-preserving queue.

use std::convert::Infallible;

use aede_core::playback::gain_plan::GainPlan;
use aede_core::playback::session::{PcmSession, SessionBlock};
use aede_core::playback::stream::PcmTrack;
use aede_dsp::{PcmFormat, gain_with_headroom_db};

use super::*;

pub(super) fn emit(
    sender: &mpsc::Sender<ProducerEvent>,
    cancelled: &AtomicBool,
    event: ProducerEvent,
) -> Result<(), ProducerStop> {
    if cancelled.load(AtomicOrdering::Acquire) {
        return Err(ProducerStop::Cancelled);
    }
    sender
        .blocking_send(event)
        .map_err(|_| ProducerStop::Cancelled)
}

struct Output<'a> {
    album_normalization: Option<serde_json::Value>,
    programme_frames: Vec<Option<u64>>,
    start_frames: Vec<u64>,
    pcm_window_ms: u32,
    sender: &'a mpsc::Sender<ProducerEvent>,
    cancelled: &'a AtomicBool,
    sources: &'a [TrackSource],
    started: Vec<bool>,
    sent: u64,
    interactive: bool,
    first_source_position: Option<SourcePosition>,
    client_dsp: bool,
    float64: bool,
    album_client: bool,
    assume_alac_layout: bool,
    dsd_pcm_rate: u32,
    pcm_peak: Option<f64>,
    normalization_reference_lufs: Option<f64>,
    source_reports: Vec<Option<aede_audio::integrity::SourceReport>>,
    source_ends: Vec<Option<SourcePosition>>,
}

impl Output<'_> {
    fn source_position(&self, index: usize) -> Option<SourcePosition> {
        self.first_source_position.filter(|_| index == 0)
    }

    fn position(&self, index: usize) -> Option<u64> {
        self.interactive.then(|| {
            self.source_position(index)
                .map_or(0, SourcePosition::milliseconds)
        })
    }

    fn format(&self, format: PcmFormat, index: usize, queue: bool) -> Result<(), ProducerStop> {
        let source = self
            .sources
            .get(index)
            .ok_or(ProducerStop::Failed(StreamFailure::STREAM_FAILED))?;
        emit(
            self.sender,
            self.cancelled,
            ProducerEvent::Format(FormatFrame {
                source_precision: Some(
                    serde_json::json!({"bit_depth":source.file.properties.bit_depth,"floating":matches!(source.file.properties.codec.as_str(), "pcm_float" | "fl32" | "fl64"), "lossless":source.file.properties.lossless}),
                ),
                album_normalization: self.album_normalization.clone(),
                album_dsp: (self.album_client && self.client_dsp)
                    .then(|| source.album_dsp.as_ref().map(|p| p.document()))
                    .flatten(),
                channel_mask: format
                    .layout()
                    .mask()
                    .filter(|&mask| format.channels() > 2 || mask == 0x4),
                integer_pcm: None,
                pcm_integrity: (!queue).then_some("sha256"),
                normalization_reference_lufs: self.normalization_reference_lufs,
                client_dsp: self.client_dsp.then_some(true),
                assume_alac_layout: self.assume_alac_layout.then_some(true),
                dsd_pcm_rate: Some(self.dsd_pcm_rate),
                pcm_peak: self.pcm_peak,
                kind: "format",
                track: source.reference.to_token(),
                encoding: if self.float64 { "f64le" } else { "f32le" },
                original: None,
                sample_rate: format.sample_rate(),
                channels: format.channels(),
                duration_ms: source.file.properties.duration_ms,
                max_unacknowledged_frames: u64::from(format.sample_rate())
                    * u64::from(self.pcm_window_ms)
                    / 1_000,
                index: queue.then_some(index),
                start_frame: queue.then_some(self.sent),
                position_ms: self.position(index),
            }),
        )
    }

    fn block(&mut self, block: SessionBlock<'_>, format: PcmFormat) -> Result<(), ProducerStop> {
        let channels = usize::from(format.channels());
        let sample_bytes = if self.float64 { 8 } else { 4 };
        if !self.float64
            && block
                .samples
                .iter()
                .any(|sample| !(*sample as f32).is_finite())
        {
            return Err(ProducerStop::Failed(StreamFailure::PROCESSING_FAILED));
        }
        let legacy: Vec<u8> = if self.float64 {
            Vec::new()
        } else {
            block
                .samples
                .iter()
                .flat_map(|sample| (*sample as f32).to_le_bytes())
                .collect()
        };
        let encoded = if self.float64 { block.f64le } else { &legacy };
        let frame_bytes = channels
            .checked_mul(sample_bytes)
            .filter(|width| *width > 0)
            .ok_or(ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
        let max_frames = (MAX_AUDIO_BYTES / frame_bytes).min(format.sample_rate() as usize);
        if max_frames == 0 {
            return Err(ProducerStop::Failed(StreamFailure::PROCESSING_FAILED));
        }
        for span in block.spans {
            let position_ms = self.position(span.token);
            let source_position = self.source_position(span.token);
            let source = self
                .sources
                .get(span.token)
                .ok_or(ProducerStop::Failed(StreamFailure::STREAM_FAILED))?;
            let started = self
                .started
                .get_mut(span.token)
                .ok_or(ProducerStop::Failed(StreamFailure::STREAM_FAILED))?;
            if !*started {
                emit(
                    self.sender,
                    self.cancelled,
                    ProducerEvent::Track(TrackFrame {
                        kind: "track",
                        index: span.token,
                        track: source.reference.to_token(),
                        start_frame: self.sent,
                        duration_ms: source.file.properties.duration_ms,
                        position_ms,
                        source_position,
                    }),
                )?;
                self.start_frames[span.token] = self.sent;
                *started = true;
            }
            if !span.samples.start.is_multiple_of(channels)
                || !span.samples.end.is_multiple_of(channels)
            {
                return Err(ProducerStop::Failed(StreamFailure::PROCESSING_FAILED));
            }
            let start = span
                .samples
                .start
                .checked_mul(sample_bytes)
                .ok_or(ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
            let end = span
                .samples
                .end
                .checked_mul(sample_bytes)
                .ok_or(ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
            let bytes = encoded
                .get(start..end)
                .ok_or(ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
            for chunk in bytes.chunks(max_frames * frame_bytes) {
                let frames = u64::try_from(chunk.len() / frame_bytes)
                    .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
                self.sent = self
                    .sent
                    .checked_add(frames)
                    .ok_or(ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
                emit(
                    self.sender,
                    self.cancelled,
                    ProducerEvent::Audio {
                        bytes: chunk.to_vec(),
                        frames,
                    },
                )?;
            }
            if span.complete {
                // Sealed sources can remain buffered in the converter while a
                // following file decodes. Recheck before announcing completion.
                validate_playback_source(source).map_err(ProducerStop::Failed)?;
                emit(
                    self.sender,
                    self.cancelled,
                    ProducerEvent::TrackEnd(TrackEndFrame {
                        source_end: self.source_ends[span.token],
                        programme_end_frame: self.programme_frames[span.token]
                            .map(|frames| self.start_frames[span.token].saturating_add(frames)),
                        kind: "track_end",
                        index: span.token,
                        track: source.reference.to_token(),
                        end_frame: self.sent,
                        source_integrity: self
                            .source_reports
                            .get(span.token)
                            .and_then(|r| r.as_ref())
                            .map(aede_audio::integrity::source_report_json),
                    }),
                )?;
            }
        }
        Ok(())
    }
}

struct PreparedTrack {
    track: PcmTrack,
    gain: f64,
    album_filter: Option<aede_dsp::multichannel::Profile>,
}

fn seek_source(
    source: &TrackSource,
    track: &mut PcmTrack,
    position_ms: u64,
    cancelled: impl FnMut() -> bool,
) -> Result<SourcePosition, ProducerStop> {
    let seek = track
        .seek_for_playback(Duration::from_millis(position_ms), cancelled)
        .map_err(|failure| match failure {
            aede_core::playback::decoder::Error::SeekCancelled => ProducerStop::Cancelled,
            aede_core::playback::decoder::Error::InvalidPosition => {
                ProducerStop::Failed(StreamFailure::INVALID_SEEK)
            }
            _ => ProducerStop::Failed(StreamFailure::DECODE_FAILED),
        })?;
    // The CUE decoder retains the range captured when it opened the audio.
    // Recheck the live sheet as well as the physical file before publishing PCM.
    validate_playback_source(source).map_err(ProducerStop::Failed)?;
    if seek.reached_eof {
        return Err(ProducerStop::Failed(StreamFailure::INVALID_SEEK));
    }
    Ok(SourcePosition {
        frames: seek.frames,
        sample_rate: track.source_format().sample_rate(),
    })
}

fn prepare_track(
    source: &TrackSource,
    sources: &[TrackSource],
    index: usize,
    settings: &ProducerSettings,
    normalization: &mut ReadyNormalization,
    cancelled: &AtomicBool,
) -> Result<PreparedTrack, ProducerStop> {
    validate_source(source).map_err(ProducerStop::Failed)?;
    let mut track = PcmTrack::open_catalogue_stereo_cancellable(
        &source.path,
        source.sacd,
        source.image_member.as_ref(),
        aede_audio::decode::DecodeOptions {
            assume_alac_layout: settings.assume_alac_layout,
        },
        aede_audio::dsd::ListeningRate::from_hz(settings.dsd_pcm_rate)
            .map_err(|_| ProducerStop::Failed(StreamFailure::INVALID_START))?,
        || cancelled.load(AtomicOrdering::Acquire),
    )
    .map_err(|_| {
        if cancelled.load(AtomicOrdering::Acquire) {
            ProducerStop::Cancelled
        } else {
            ProducerStop::Failed(StreamFailure::DECODE_FAILED)
        }
    })?;
    track
        .set_source_channels(settings.pre_downmix.as_deref())
        .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
    if settings.native_channels {
        if track.source_format().channels() > 8
            || track.source_format().layout().ffmpeg_name().is_none()
        {
            return Err(ProducerStop::Failed(StreamFailure::PROCESSING_FAILED));
        }
        track
            .retain_source_channels()
            .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
    }
    let album_filter = match source.album_dsp.as_deref() {
        Some(profile) if settings.album_client => {
            // The wire layout may already be stereo after downmix. Independent
            // corrections still require two channels in the decoded source.
            profile
                .validate_source(track.source_format())
                .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
            None
        }
        Some(profile) => {
            let filter = profile
                .for_bus(track.source_format().layout(), track.format().layout())
                .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
            PcmSession::validate_source_filter(track.format(), filter.as_ref())
                .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
            filter
        }
        None => None,
    };
    validate_source(source).map_err(ProducerStop::Failed)?;
    if settings.normalize == Mode::Album && index == 0 {
        // Album gain preparation can inspect every member of the exact queue
        // programme. Apply the same source policy before any future tag read.
        for source in sources {
            validate_source(source).map_err(ProducerStop::Failed)?;
        }
    }
    let gain = if let Some(prepared) = &settings.prepared_album {
        prepared.gain().map_err(ProducerStop::Failed)?
    } else {
        normalization
            .prepare(index)
            .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?
    };
    validate_source(source).map_err(ProducerStop::Failed)?;
    if settings.normalize == Mode::Album && index == 0 {
        for source in sources {
            validate_source(source).map_err(ProducerStop::Failed)?;
        }
    }
    let normalization_available = gain.is_some();
    let gain = aede_core::playback::gain_plan::with_album_profile(
        gain,
        if settings.album_client {
            None
        } else {
            source.album_dsp.as_deref()
        },
    );
    // An intentional album offset is not evidence for a loudness target adjustment.
    let target = if normalization_available {
        settings.target_lufs
    } else {
        aede_audio::playback::TARGET_LUFS
    };
    let gain = output_gain_at_target(gain, settings.tone, target)?;
    Ok(PreparedTrack {
        track,
        gain,
        album_filter,
    })
}

fn output_gain(gain: Option<GainPlan>, tone: ToneControls) -> Result<f64, ProducerStop> {
    let normalization = gain_with_headroom_db(
        gain.map_or(0.0, |gain| gain.gain_db),
        gain.and_then(|gain| gain.source_peak),
    )
    .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
    // Reserve tone headroom after capping normalization: applying the cap to
    // their sum could cancel the reserve when normalization requests a boost.
    Ok(normalization + tone.safe_preamp_db())
}

pub(super) fn produce(
    sources: Vec<TrackSource>,
    settings: ProducerSettings,
    sender: mpsc::Sender<ProducerEvent>,
    cancelled: std::sync::Arc<AtomicBool>,
) -> Result<(), ProducerStop> {
    if settings.integer_pcm {
        return super::integer_transport::produce(&sources, &settings, &sender, &cancelled);
    }
    if settings.dsd_output == DsdOutput::Dop {
        return dsd_transport::produce(&sources, &settings, &sender, &cancelled);
    }
    // Existing measurements and tags are reused without observing or saving a
    // new measurement. An arbitrary queue is not declared to be a whole album.
    let paths: Vec<_> = sources.iter().map(|source| source.path.clone()).collect();
    let mut normalization = ReadyNormalization::new(
        &paths,
        false,
        Some(&settings.normalization_catalog),
        &settings.data_dir,
        settings.normalize,
    )
    .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?
    .with_selections(&sources.iter().map(|s| s.sacd).collect::<Vec<_>>())
    .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?
    .with_image_members(
        &sources
            .iter()
            .map(|s| s.image_member.clone())
            .collect::<Vec<_>>(),
    )
    .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?
    .with_decode_options(aede_audio::decode::DecodeOptions {
        assume_alac_layout: settings.assume_alac_layout,
    })
    .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?
    .with_dsd_rate(
        aede_audio::dsd::ListeningRate::from_hz(settings.dsd_pcm_rate)
            .map_err(|_| ProducerStop::Failed(StreamFailure::INVALID_START))?,
    )
    .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?
    .without_capture();
    let mut output = Output {
        album_normalization: None,
        programme_frames: vec![None; sources.len()],
        start_frames: vec![0; sources.len()],
        pcm_window_ms: settings.pcm_window_ms,
        sender: &sender,
        cancelled: &cancelled,
        sources: &sources,
        started: vec![false; sources.len()],
        sent: 0,
        interactive: settings.interactive,
        first_source_position: None,
        client_dsp: settings.client_dsp,
        float64: settings.float64,
        album_client: settings.album_client,
        assume_alac_layout: settings.assume_alac_layout,
        dsd_pcm_rate: settings.dsd_pcm_rate,
        pcm_peak: None,
        normalization_reference_lufs: (settings.normalize
            != aede_core::playback::normalization::Mode::Off)
            .then_some(settings.target_lufs),
        source_reports: vec![None; sources.len()],
        source_ends: vec![None; sources.len()],
    };
    let peak_cache = if settings.client_dsp {
        aede_core::conclusions::load(&aede_core::conclusions::conclusions_path(
            &settings.data_dir,
        ))
        .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?
        .unwrap_or_default()
    } else {
        aede_core::conclusions::Conclusions::default()
    };
    let mut session: Option<PcmSession> = None;
    let mut fixed_rate = settings.output_rate;
    let native_clock = settings.native_channels || settings.client_dsp || settings.album_client;
    let mut output_format = None;
    for (index, source) in sources.iter().enumerate() {
        if cancelled.load(AtomicOrdering::Acquire) {
            return Err(ProducerStop::Cancelled);
        }
        let prepared = prepare_track(
            source,
            &sources,
            index,
            &settings,
            &mut normalization,
            &cancelled,
        );
        let PreparedTrack {
            mut track,
            gain,
            album_filter,
        } = match prepared {
            Ok(prepared) => prepared,
            Err(failure) => {
                // A completed preceding source keeps its valid converter tail
                // even when the next occurrence cannot be prepared.
                if let Some(session) = &mut session {
                    let format = session.output_format();
                    let tail = session
                        .finish()
                        .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
                    output.block(tail, format)?;
                }
                return Err(failure);
            }
        };
        output.album_normalization = settings
            .prepared_album
            .as_ref()
            .map(|prepared| prepared.evidence(gain));
        if index == 0 && settings.first_position_ms > 0 {
            output.first_source_position = Some(seek_source(
                source,
                &mut track,
                settings.first_position_ms,
                || cancelled.load(AtomicOrdering::Acquire),
            )?);
        }
        let decoded_rate = track.format().sample_rate();
        let rate = if native_clock {
            decoded_rate
        } else {
            *fixed_rate.get_or_insert(decoded_rate.min(MAX_SAMPLE_RATE))
        };
        if session
            .as_ref()
            .is_some_and(|session| !session.compatible(track.format(), rate, settings.tone))
        {
            if let Some(session) = &mut session {
                let format = session.output_format();
                let tail = session
                    .finish()
                    .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
                output.block(tail, format)?;
            }
            session = None;
        }
        if session.is_none() {
            session = Some(
                (if settings.client_dsp {
                    PcmSession::unclipped
                } else {
                    PcmSession::new
                })(track.format(), rate, settings.tone)
                .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?,
            );
        }
        let session = session
            .as_mut()
            .ok_or(ProducerStop::Failed(StreamFailure::STREAM_FAILED))?;
        let has_server_filters = album_filter.is_some()
            || !settings.tone.is_flat()
            || settings
                .pre_downmix
                .as_ref()
                .is_some_and(|profile| profile.enabled);
        session
            .set_source_filter(album_filter)
            .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
        session
            .begin_track(index, gain)
            .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
        let format = session.output_format();
        if output_format != Some(format) {
            // This catalogue contains only selected analyses. An isolated
            // track report cannot confirm an entire album's peak.
            let peak = if has_server_filters || rate != track.format().sample_rate() {
                None
            } else if let Some(prepared) = &settings.prepared_album {
                prepared
                    .gain()
                    .map_err(ProducerStop::Failed)?
                    .and_then(|plan| plan.source_peak)
            } else if settings.client_dsp
                && (settings.normalize != Mode::Album || source.album.is_none())
                && track.source_format().layout() == track.format().layout()
                && source.sacd.is_none()
                && source.image_member.is_none()
                && !settings.assume_alac_layout
                && (source.file.properties.codec != "dsd" || settings.dsd_pcm_rate == 88200)
            {
                aede_core::playback::preventive::source_peak(
                    &settings.normalization_catalog,
                    &peak_cache,
                    &source.file,
                    false,
                )
            } else {
                None
            };
            output.pcm_peak = peak
                .map(|peak| peak * 10_f64.powf(gain / 20.))
                .filter(|peak| peak.is_finite());
            output.format(format, index, settings.queue)?;
            output_format = Some(format);
        }
        loop {
            if cancelled.load(AtomicOrdering::Acquire) {
                return Err(ProducerStop::Cancelled);
            }
            let raw = track
                .read_block(|_| Ok::<(), Infallible>(()))
                .map_err(|_| ProducerStop::Failed(StreamFailure::DECODE_FAILED))?;
            let Some(raw) = raw else {
                let source_frames = track.original_frames();
                let source_rate = track.source_format().sample_rate();
                let skipped = output
                    .source_position(index)
                    .map_or(0, |start| start.frames);
                output.source_ends[index] = Some(SourcePosition {
                    frames: skipped
                        .checked_add(source_frames)
                        .ok_or(ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?,
                    sample_rate: source_rate,
                });
                if settings.pre_downmix.as_ref().is_some_and(|p| p.enabled) {
                    output.programme_frames[index] = Some(
                        u64::try_from(
                            (u128::from(source_frames) * u128::from(format.sample_rate()))
                                .div_ceil(u128::from(source_rate)),
                        )
                        .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?,
                    );
                }
                output.source_reports[index] = track.integrity();
                validate_source(source).map_err(ProducerStop::Failed)?;
                let block = session
                    .end_track()
                    .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
                output.block(block, format)?;
                break;
            };
            let block = session
                .push_source(raw.samples)
                .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
            output.block(block, format)?;
        }
    }
    if let Some(session) = &mut session {
        let format = session.output_format();
        let tail = session
            .finish()
            .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
        output.block(tail, format)?;
    }
    emit(
        &sender,
        &cancelled,
        ProducerEvent::Eof {
            integer_pcm: None,
            source_integrity: if settings.queue {
                None
            } else {
                output.source_reports.into_iter().next().flatten()
            },
            frames: output.sent,
        },
    )
}

pub(super) fn spawn_producer(
    sources: Vec<TrackSource>,
    settings: ProducerSettings,
    cancelled: std::sync::Arc<AtomicBool>,
) -> (mpsc::Receiver<ProducerEvent>, tokio::task::JoinHandle<()>) {
    let (sender, receiver) = mpsc::channel(PRODUCER_EVENTS);
    let worker = tokio::task::spawn_blocking(move || {
        match produce(sources, settings, sender.clone(), cancelled) {
            Ok(()) | Err(ProducerStop::Cancelled) => {}
            Err(ProducerStop::Failed(failure)) => {
                let _ = sender.blocking_send(ProducerEvent::Error(failure));
            }
        }
    });
    (receiver, worker)
}

#[cfg(test)]
#[path = "playback_api_producer_tests.rs"]
mod tests;

pub(super) fn output_gain_at_target(
    gain: Option<GainPlan>,
    tone: ToneControls,
    target: f64,
) -> Result<f64, ProducerStop> {
    let gain = gain
        .map(|mut plan| {
            let mut profile = aede_audio::playback::PlaybackProfile::default();
            profile.render.target_lufs = target;
            let source = profile
                .reference_gain(
                    Some(plan.gain_db),
                    plan.source_peak,
                    aede_audio::playback::TARGET_LUFS,
                )
                .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
            let aede_audio::playback::SourceGain::Unprocessed { gain_db, .. } = source else {
                return Err(ProducerStop::Failed(StreamFailure::PROCESSING_FAILED));
            };
            plan.gain_db = gain_db;
            Ok(plan)
        })
        .transpose()?;
    let gain = output_gain(gain, tone)?;
    Ok(gain)
}
