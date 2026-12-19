//! Thin authenticated-source adapter; codec, framing and digest rules belong to aede-audio.
use super::*;
use aede_audio::{
    integer::{Error as IntegerDecodeError, IntegerFileDecoder},
    integer_transport::{Context, ENCODING, Encoder},
};

fn seek_source(
    source: &TrackSource,
    reader: &mut IntegerFileDecoder,
    position_ms: u64,
    cancelled: impl FnMut() -> bool,
) -> Result<SourcePosition, ProducerStop> {
    let sample_rate = reader.format().sample_rate();
    let requested = position_ms
        .checked_mul(u64::from(sample_rate))
        .ok_or(ProducerStop::Failed(StreamFailure::INVALID_SEEK))?
        / 1000;
    let position = reader
        .skip_frames(requested, cancelled)
        .map_err(|failure| match failure {
            IntegerDecodeError::SeekCancelled => ProducerStop::Cancelled,
            _ => ProducerStop::Failed(StreamFailure::DECODE_FAILED),
        })?;
    if requested != 0 {
        // The discarded prefix can take substantial time to decode. Recheck
        // the catalogued source before announcing a new epoch's media format.
        validate_source(source).map_err(ProducerStop::Failed)?;
    }
    if position.frames != requested {
        return Err(ProducerStop::Failed(StreamFailure::INVALID_SEEK));
    }
    Ok(SourcePosition {
        frames: position.frames,
        sample_rate,
    })
}

pub(super) fn produce(
    sources: &[TrackSource],
    settings: &ProducerSettings,
    sender: &mpsc::Sender<ProducerEvent>,
    cancelled: &AtomicBool,
) -> Result<(), ProducerStop> {
    let source = sources
        .first()
        .filter(|_| sources.len() == 1)
        .ok_or(ProducerStop::Failed(StreamFailure::INVALID_START))?;
    if source.sacd.is_some() || source.image_member.is_some() {
        return Err(ProducerStop::Failed(StreamFailure::SOURCE_UNAVAILABLE));
    }
    validate_source(source).map_err(ProducerStop::Failed)?;
    let mut reader = IntegerFileDecoder::open(&source.path)
        .map_err(|_| ProducerStop::Failed(StreamFailure::DECODE_FAILED))?;
    validate_source(source).map_err(ProducerStop::Failed)?;
    let format = reader.format();
    let source_position = seek_source(source, &mut reader, settings.first_position_ms, || {
        cancelled.load(AtomicOrdering::Acquire)
    })?;
    let position_ms = settings.interactive.then(|| source_position.milliseconds());
    let context = Context::new(
        &source.reference.to_token(),
        settings.transport_epoch,
        source_position.frames,
        format,
    )
    .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
    let mut encoder = Encoder::new(context)
        .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
    producer::emit(
        sender,
        cancelled,
        ProducerEvent::Format(FormatFrame {
            source_precision: None,
            album_normalization: None,
            album_dsp: None,
            channel_mask: None,
            integer_pcm: Some(encoder.context().document()),
            pcm_integrity: Some("integer_sha256_v1"),
            normalization_reference_lufs: None,
            dsd_pcm_rate: None,
            client_dsp: None,
            assume_alac_layout: None,
            pcm_peak: None,
            kind: "format",
            track: source.reference.to_token(),
            encoding: ENCODING,
            original: None,
            sample_rate: format.sample_rate(),
            channels: format.channels(),
            duration_ms: source.file.properties.duration_ms,
            position_ms,
            max_unacknowledged_frames: u64::from(format.sample_rate())
                * u64::from(settings.pcm_window_ms)
                / 1000,
            index: settings.queue.then_some(0),
            start_frame: settings.queue.then_some(0),
        }),
    )?;
    producer::emit(
        sender,
        cancelled,
        ProducerEvent::Track(TrackFrame {
            kind: "track",
            index: 0,
            track: source.reference.to_token(),
            start_frame: 0,
            duration_ms: source.file.properties.duration_ms,
            position_ms,
            source_position: Some(source_position),
        }),
    )?;
    let mut buffer = vec![0; encoder.max_frames() * usize::from(format.channels())];
    loop {
        if cancelled.load(AtomicOrdering::Acquire) {
            return Err(ProducerStop::Cancelled);
        }
        let frames = reader
            .read_frames(&mut buffer)
            .map_err(|_| ProducerStop::Failed(StreamFailure::DECODE_FAILED))?;
        if frames == 0 {
            break;
        }
        let packet = encoder
            .encode(&buffer[..frames * usize::from(format.channels())])
            .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
        producer::emit(
            sender,
            cancelled,
            ProducerEvent::Audio {
                bytes: packet,
                frames: frames as u64,
            },
        )?;
    }
    validate_source(source).map_err(ProducerStop::Failed)?;
    producer::emit(
        sender,
        cancelled,
        ProducerEvent::TrackEnd(TrackEndFrame {
            source_end: None,
            programme_end_frame: None,
            kind: "track_end",
            index: 0,
            track: source.reference.to_token(),
            end_frame: encoder.frames(),
            source_integrity: reader
                .source_integrity()
                .as_ref()
                .map(aede_audio::integrity::source_report_json),
        }),
    )?;
    let footer = encoder
        .finish()
        .map_err(|_| ProducerStop::Failed(StreamFailure::PROCESSING_FAILED))?;
    producer::emit(
        sender,
        cancelled,
        ProducerEvent::Eof {
            integer_pcm: Some(footer),
            frames: encoder.frames(),
            source_integrity: reader.source_integrity(),
        },
    )
}

#[cfg(test)]
#[path = "playback_integer_tests.rs"]
mod tests;
