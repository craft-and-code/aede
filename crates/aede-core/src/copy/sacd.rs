//! Native original-bit track extraction, without source modifications or child processes.
use crate::sacd::Selection;
use std::{
    fs::{File, Metadata, OpenOptions},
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
/// Validate the selected track against the current image before using its DFF size.
pub fn current_sacd_size(source: &Path, selection: Selection) -> Result<u64, String> {
    Ok(Source::open(source, selection)?.reader.len())
}

struct Source {
    file: File,
    snapshot: Metadata,
    reader: aede_audio::dsd::sacd_export::Reader,
}

impl Source {
    fn open(path: &Path, selection: Selection) -> Result<Self, String> {
        let file = crate::tags::bytes::open_regular(path).map_err(|error| error.to_string())?;
        let snapshot = file.metadata().map_err(|error| error.to_string())?;
        let input = file.try_clone().map_err(|error| error.to_string())?;
        let reader = aede_audio::dsd::sacd_export::Reader::new(input, selection.native())
            .map_err(|error| error.to_string())?;
        let source = Self {
            file,
            snapshot,
            reader,
        };
        source.confirm(path)?;
        Ok(source)
    }

    fn confirm(&self, path: &Path) -> Result<(), String> {
        let after = self.file.metadata().map_err(|error| error.to_string())?;
        if !crate::scan::same_file_snapshot(&self.snapshot, &after) {
            return Err(format!(
                "{}: source changed during DFF export",
                path.display()
            ));
        }
        super::output::validate_source_snapshot(path, &self.snapshot)
    }
}

/// Write a newly created derivative; the caller owns atomic publication.
pub fn export_sacd(source: &Path, selection: Selection, destination: &Path) -> Result<u64, String> {
    export_sacd_with_sync(source, selection, destination, File::sync_all)
}

fn export_sacd_with_sync(
    source: &Path,
    selection: Selection,
    destination: &Path,
    sync: impl FnOnce(&File) -> io::Result<()>,
) -> Result<u64, String> {
    let mut input = Source::open(source, selection)?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|e| e.to_string())?;
    let bytes = io::copy(&mut input.reader, &mut output).map_err(|e| e.to_string())?;
    if bytes != input.reader.len() {
        return Err("incomplete selected SACD export".into());
    }
    sync(&output).map_err(|e| e.to_string())?;
    input.confirm(source)?;
    Ok(bytes)
}

#[cfg(test)]
#[path = "sacd_tests.rs"]
mod tests;
