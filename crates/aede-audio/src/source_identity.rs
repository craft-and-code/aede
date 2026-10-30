//! Precise local source identity shared by album evidence and profiled seek.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Identity {
    len: u64,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
}
impl Identity {
    pub fn capture(path: &std::path::Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        metadata.is_file().then(|| Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(unix)]
            inode: metadata.ino(),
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
#[cfg(test)]
#[path = "source_identity_tests.rs"]
mod tests;
