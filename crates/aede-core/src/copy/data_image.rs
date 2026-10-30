//! Exact original-byte exports over the shared read-only image filesystem.
use std::{io, path::Path};

/// Create one complete encoded member; the caller owns atomic publication.
pub fn export_image_member(
    source: &Path,
    member: &crate::data_image::Selection,
    destination: &Path,
) -> Result<u64, String> {
    super::validate_source(source)?;
    let mut reader = crate::data_image::Reader::open(source, member).map_err(|e| e.to_string())?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut output = options.open(destination).map_err(|e| e.to_string())?;
    let bytes = io::copy(&mut reader, &mut output).map_err(|e| e.to_string())?;
    if bytes != reader.len() {
        return Err("incomplete data-image member export".into());
    }
    output.sync_all().map_err(|e| e.to_string())?;
    reader.validate_source(source).map_err(|e| e.to_string())?;
    Ok(bytes)
}
