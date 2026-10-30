//! Precise local source identity shared by album evidence and profiled seek.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Identity {
    len: u64,
    modified: Option<std::time::SystemTime>,
    revision: String,
}
impl Identity {
    pub fn capture(path: &std::path::Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        metadata.is_file().then(|| Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            revision: file_revision(&metadata),
        })
    }
    #[cfg(feature = "loudness")]
    pub fn has_modified_time(&self) -> bool {
        self.modified.is_some()
    }
    pub fn check(&self, path: &std::path::Path) -> Result<(), String> {
        if Self::capture(path).as_ref() != Some(self) {
            return Err(
                "Audio source changed; start playback again to refresh profile evidence.".into(),
            );
        }
        Ok(())
    }
}

/// Supplemental platform file-change evidence, to pair with size and mtime.
///
/// Unix includes device, inode and metadata change time, so restoring mtime
/// after an in-place edit does not restore an old measurement's identity.
/// Elsewhere, creation time distinguishes replacements when available. This
/// opaque, versioned token is metadata evidence, not a digest of audio bytes.
pub fn file_revision(metadata: &std::fs::Metadata) -> String {
    let created =
        metadata
            .created()
            .ok()
            .map(|time| match time.duration_since(std::time::UNIX_EPOCH) {
                Ok(duration) => format!("+{}", duration.as_nanos()),
                Err(error) => format!("-{}", error.duration().as_nanos()),
            });
    let created = created.as_deref().unwrap_or("unknown");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format!(
            "unix-v1:{}:{}:{}:{}:{created}",
            metadata.dev(),
            metadata.ino(),
            metadata.ctime(),
            metadata.ctime_nsec()
        )
    }
    #[cfg(not(unix))]
    {
        format!("portable-v1:{created}")
    }
}
#[cfg(test)]
#[path = "source_identity_tests.rs"]
mod tests;
