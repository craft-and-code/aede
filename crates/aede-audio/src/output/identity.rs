//! Keep profile source evidence bound to the same local file across seek/reopen.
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
#[path = "identity_tests.rs"]
mod tests;
