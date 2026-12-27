//! Use the same checked PCM reader for catalogue previews and 32-bit FLAC exports.
use crate::playback::decoder::FileDecoder;
use flaccompagnon_core::{
    BasicInfo,
    spectrogram::{AnalysisOptions, Spectrogram},
};
use std::path::Path;
pub(super) fn analyze(
    path: &Path,
    options: &AnalysisOptions,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Spectrogram, BasicInfo), String> {
    measure(
        options,
        cancelled,
        || FileDecoder::open_native(path).map_err(|e| e.to_string()),
        Some(32),
        "FLAC",
    )
}

/// In-memory listening overview. Use the same non-overlapping 2048-point
/// windows as the Fast inspector, on the exact selected playback programme.
pub fn preview(
    path: &Path,
    selection: Option<crate::sacd::Selection>,
    member: Option<&crate::data_image::Entry>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<u8>, String> {
    let options = AnalysisOptions {
        width: 960,
        height: 310,
        fft_size: Some(2048),
        hop_size: Some(2048),
        ..Default::default()
    };
    let (data, _) = measure(
        &options,
        cancelled,
        || {
            match (selection, member) {
                (Some(_), Some(_)) => return Err("conflicting preview sources".into()),
                (None, Some(entry)) => FileDecoder::open_image_member_cancellable(
                    path,
                    entry,
                    Default::default(),
                    Default::default(),
                    cancelled,
                ),
                (Some(track), None) => FileDecoder::open_selected(path, Some(track)),
                (None, None) => FileDecoder::open_native(path),
            }
            .map_err(|e| e.to_string())
        },
        None,
        "PCM",
    )?;
    super::admit(cancelled)?;
    super::engine::render_png(&data, &Default::default(), &Default::default())
        .map_err(|e| e.to_string())
}

fn measure(
    options: &AnalysisOptions,
    cancelled: &dyn Fn() -> bool,
    open: impl Fn() -> Result<FileDecoder, String>,
    bits: Option<u32>,
    format: &str,
) -> Result<(Spectrogram, BasicInfo), String> {
    super::measure::analyze(options, cancelled, |sink| {
        super::admit(cancelled)?;
        let mut decoder = open()?;
        let channels = usize::from(decoder.channels());
        let info = BasicInfo {
            sample_rate: decoder.sample_rate(),
            channels,
            bits,
            format: format.into(),
        };
        let mut packet = vec![0.0; 4096 * channels];
        let mut frames = 0u64;
        loop {
            super::admit(cancelled)?;
            let read = decoder
                .read_frames(&mut packet)
                .map_err(|e| e.to_string())?;
            super::admit(cancelled)?;
            if read == 0 {
                break;
            }
            sink(
                &packet[..read * channels]
                    .iter()
                    .map(|v| *v as f32)
                    .collect::<Vec<_>>(),
            )?;
            frames = frames
                .checked_add(read as u64)
                .ok_or("spectrogram frame count overflow")?;
        }
        if frames == 0 {
            return Err("no audio decoded".into());
        }
        Ok((info, frames))
    })
}
