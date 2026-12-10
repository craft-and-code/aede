//! Native original-bit track extraction, without source modifications or child processes.
use crate::sacd::Selection;
use std::{fs::OpenOptions, io, path::Path};
/// Exact uncompressed DFF size for the selected original SACD frames.
pub fn sacd_size(selection: Selection, channels: Option<u16>) -> Result<u64, String> {
    aede_audio::dsd::sacd_export::size(
        usize::from(channels.ok_or("missing SACD channel count")?),
        u64::from(selection.frames) * 37632,
    )
    .map_err(|e| e.to_string())
}
/// Validate the selected track against the current image before using its DFF size.
pub fn current_sacd_size(source: &Path, selection: Selection) -> Result<u64, String> {
    Ok(open_source(source, selection)?.len())
}

fn open_source(
    source: &Path,
    selection: Selection,
) -> Result<aede_audio::dsd::sacd_export::Reader, String> {
    let file = crate::tags::bytes::open_regular(source).map_err(|error| error.to_string())?;
    aede_audio::dsd::sacd_export::Reader::new(file, selection.native())
        .map_err(|error| error.to_string())
}

/// Write a newly created derivative; the caller owns atomic publication.
pub fn export_sacd(source: &Path, selection: Selection, destination: &Path) -> Result<u64, String> {
    let mut reader = open_source(source, selection)?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|e| e.to_string())?;
    let bytes = io::copy(&mut reader, &mut output).map_err(|e| e.to_string())?;
    if bytes != reader.len() {
        return Err("incomplete selected SACD export".into());
    }
    output.sync_all().map_err(|e| e.to_string())?;
    Ok(bytes)
}
