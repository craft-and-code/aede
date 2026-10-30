//! Shared isolated files for encoded playback and waveform regressions.
use std::path::{Path, PathBuf};
pub(super) struct TemporarySource {
    directory: PathBuf,
    path: PathBuf,
}

impl TemporarySource {
    pub(super) fn new(bytes: &[u8]) -> Self {
        Self::with_extension(bytes, "flac")
    }
    pub(super) fn wav(bytes: &[u8]) -> Self {
        Self::with_extension(bytes, "wav")
    }
    fn with_extension(bytes: &[u8], extension: &str) -> Self {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        for attempt in 0..100 {
            let directory = std::env::temp_dir().join(format!(
                "aede_float_decoder_{}_{nonce}_{attempt}",
                std::process::id()
            ));
            match std::fs::create_dir(&directory) {
                Ok(()) => {
                    let source = Self {
                        path: directory.join(format!("source.{extension}")),
                        directory,
                    };
                    std::fs::write(&source.path, bytes).unwrap();
                    return source;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("isolated decoder fixture: {error}"),
            }
        }
        panic!("could not reserve an isolated decoder fixture directory");
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TemporarySource {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
