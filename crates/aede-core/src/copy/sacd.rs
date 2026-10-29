//! Native original-bit track extraction, without source modifications or child processes.
use crate::sacd::Selection;
use std::{
    fs::{File, OpenOptions},
    io,
    path::Path,
};
/// Exact uncompressed DFF size for the selected original SACD frames.
pub fn sacd_size(selection: Selection, channels: Option<u16>) -> Result<u64, String> {
    aede_audio::dsd::sacd_export::size(
        usize::from(channels.ok_or("missing SACD channel count")?),
        u64::from(selection.frames) * 37632,
    )
    .map_err(|e| e.to_string())
}
/// Write a newly created derivative; the caller owns atomic publication.
pub fn export_sacd(source: &Path, selection: Selection, destination: &Path) -> Result<u64, String> {
    super::validate_source(source)?;
    let file = File::open(source).map_err(|e| e.to_string())?;
    let mut reader = aede_audio::dsd::sacd_export::Reader::new(file, selection.native())
        .map_err(|e| e.to_string())?;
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
