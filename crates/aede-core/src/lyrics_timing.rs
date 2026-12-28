use super::{
    CurrentTrack, Metadata, Path, ReadError, adjacent_name, audio_matches, confined, fs,
    preferred_sidecar, read_current, sidecar_missing,
};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

const CAPACITY: usize = 4096;

#[derive(PartialEq, Eq)]
struct FileStamp {
    length: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

impl FileStamp {
    fn of(metadata: &Metadata) -> Option<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            length: metadata.len(),
            modified: metadata.modified().ok()?,
            created: metadata.created().ok(),
            #[cfg(unix)]
            identity: (
                metadata.dev(),
                metadata.ino(),
                metadata.ctime(),
                metadata.ctime_nsec(),
            ),
        })
    }
}

#[derive(PartialEq, Eq)]
struct Stamp {
    audio: FileStamp,
    tag: u64,
    sidecar: Option<(PathBuf, FileStamp)>,
}

fn stamp(source: &CurrentTrack<'_>) -> Option<Stamp> {
    let audio = fs::symlink_metadata(source.path).ok()?;
    if !audio_matches(source, &audio) {
        return None;
    }
    let sidecar = if let Some(path) = source.sidecar {
        // Reapply the complete reader's confinement rules even on cache hits.
        confined(source.path, path).ok()?;
        let metadata = fs::symlink_metadata(path).ok()?;
        if !super::regular(&metadata) {
            return None;
        }
        Some((path.to_path_buf(), FileStamp::of(&metadata)?))
    } else {
        None
    };
    let mut tag = DefaultHasher::new();
    source.tag.hash(&mut tag);
    Some(Stamp {
        audio: FileStamp::of(&audio)?,
        sidecar,
        tag: tag.finish(),
    })
}

/// Bounded process-local timing cache. Stores neither lyrics nor read failures.
#[derive(Default)]
pub struct TimingCache {
    entries: Mutex<BTreeMap<PathBuf, (Stamp, Option<bool>)>>,
}

impl TimingCache {
    /// Check current file metadata before reusing the parsed timing decision.
    pub fn read(&self, mut source: CurrentTrack<'_>) -> Result<Option<bool>, ReadError> {
        if source
            .sidecar
            .is_some_and(|path| adjacent_name(source.path, path) && sidecar_missing(path))
        {
            source.sidecar = None;
        }
        self.read_with(source, |source| {
            Ok(read_current(source)?.map(|lyrics| lyrics.synced()))
        })
    }

    /// Also discover an adjacent LRC when a whole file's catalogued sidecar is absent.
    pub fn read_with_adjacent(&self, source: CurrentTrack<'_>) -> Result<Option<bool>, ReadError> {
        let adjacent = match preferred_sidecar(source.path, source.sidecar) {
            Ok(path) => path,
            Err(error) => {
                // A failed probe must not hide valid embedded words.
                return match read_current(source)? {
                    Some(lyrics) => Ok(Some(lyrics.synced())),
                    None => Err(error),
                };
            }
        };
        self.read(CurrentTrack {
            sidecar: adjacent.as_deref(),
            ..source
        })
    }

    pub(super) fn read_with(
        &self,
        source: CurrentTrack<'_>,
        read: impl FnOnce(CurrentTrack<'_>) -> Result<Option<bool>, ReadError>,
    ) -> Result<Option<bool>, ReadError> {
        let before = stamp(&source);
        if let Some(before) = &before
            && let Ok(entries) = self.entries.lock()
            && let Some((previous, synced)) = entries.get(source.path)
            && previous == before
        {
            return Ok(*synced);
        }
        let evidence = CurrentTrack { ..source };
        let synced = read(source)?;
        if let Some(before) = before
            && stamp(&evidence).as_ref() == Some(&before)
        {
            self.remember(evidence.path, before, synced);
        }
        Ok(synced)
    }

    fn remember(&self, path: &Path, stamp: Stamp, synced: Option<bool>) {
        if let Ok(mut entries) = self.entries.lock() {
            if entries.len() >= CAPACITY && !entries.contains_key(path) {
                entries.pop_first();
            }
            entries.insert(path.to_path_buf(), (stamp, synced));
        }
    }
}
