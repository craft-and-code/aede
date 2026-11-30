//! Stage metadata separately, compare encoded media, then publish with an original backup.
use super::*;
use crate::copy::TemporaryOutput;
use std::{fs::File, io::ErrorKind, path::PathBuf};
use symphonia::core::{
    formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
};
pub(super) fn audio(path: &Path) -> Result<String, String> {
    if let Some(digest) = super::native_video::digest(path)? {
        return Ok(digest);
    }
    if open(path)?.0.file_type() == lofty::file::FileType::Mp4 {
        return super::mp4::digest(path);
    }
    let source = File::open(path).map_err(|e| e.to_string())?;
    let mut format = symphonia::default::get_probe()
        .format(
            &Hint::new(),
            MediaSourceStream::new(Box::new(source), Default::default()),
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| e.to_string())?
        .format;
    if format.tracks().len() != 1 {
        return Err("tag editing requires one whole audio stream".into());
    }
    let track = format
        .default_track()
        .ok_or("audio stream is unavailable")?;
    let id = track.id;
    let p = &track.codec_params;
    let facts = format!(
        "{:?}:{:?}:{:?}:{:?}:{:?}:{:?}:{:?}:{:?}:{:?}:{:?}:{:?}",
        p.codec,
        p.sample_rate,
        p.bits_per_sample,
        p.bits_per_coded_sample,
        p.channels,
        p.channel_layout,
        p.n_frames,
        p.time_base,
        p.delay,
        p.padding,
        p.extra_data
    );
    let mut hash = aede_audio::integrity::TransportDigest::new(0, 1)?;
    loop {
        match format.next_packet() {
            Ok(packet) => {
                if packet.track_id() != id {
                    return Err("unexpected secondary stream".into());
                }
                hash.push(0, &packet.ts().to_le_bytes())?;
                hash.push(0, &packet.dur().to_le_bytes())?;
                hash.push(0, &packet.data)?;
            }
            Err(symphonia::core::errors::Error::IoError(e))
                if e.kind() == ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    if hash.frames() == 0 {
        return Err("empty audio payload".into());
    }
    Ok(format!("{facts}:{}:{}", hash.frames(), hash.digest()))
}
/// A prepared file owns its temporary copy until explicit publication; dropping it cancels safely.
pub struct Prepared {
    path: PathBuf,
    revision: String,
    output: TemporaryOutput,
    snapshot: Snapshot,
}
impl Prepared {
    /// Build a copy, write supported text only, verify round-trip and identical encoded media.
    pub fn new(path: &Path, expected: &str, fields: &Fields) -> Result<Self, String> {
        if revision(path)? != expected {
            return Err("file changed; reload and review tags".into());
        }
        let before = audio(path)?;
        let output = TemporaryOutput::new(path)?;
        std::fs::copy(path, output.path()).map_err(|e| e.to_string())?;
        save(output.path(), fields)?;
        let after = read(output.path())?;
        for (key, values) in fields {
            if after.fields.get(key).cloned().unwrap_or_default() != *values {
                return Err(format!(
                    "field {key} did not round-trip; original file kept"
                ));
            }
        }
        if before != audio(output.path())? || revision(path)? != expected {
            return Err("encoded media or original file changed; original kept".into());
        }
        File::options()
            .write(true)
            .open(output.path())
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(Self {
            path: path.to_owned(),
            revision: expected.into(),
            output,
            snapshot: after,
        })
    }
    /// Recheck the original and caller admission, retain a private byte-exact backup, then atomically replace.
    pub fn publish(
        self,
        backup: &Path,
        mut admit: impl FnMut() -> Result<(), String>,
    ) -> Result<Snapshot, String> {
        admit()?;
        if revision(&self.path)? != self.revision {
            return Err("file changed before publication".into());
        }
        if !backup.exists() {
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(backup).map_err(|e| e.to_string())?;
        }
        if std::fs::symlink_metadata(backup)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink()
        {
            return Err("backup directory cannot be a symlink".into());
        }
        let backup = backup.canonicalize().map_err(|e| e.to_string())?;
        let original = backup.join(&self.revision);
        if original.exists() {
            if revision(&original)? != self.revision {
                return Err("original backup failed verification".into());
            }
        } else {
            let staged = TemporaryOutput::new(&original)?;
            std::fs::copy(&self.path, staged.path()).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(staged.path(), std::fs::Permissions::from_mode(0o600))
                    .map_err(|e| e.to_string())?;
            }
            if revision(staged.path())? != self.revision {
                return Err("original changed during backup".into());
            }
            File::options()
                .write(true)
                .open(staged.path())
                .and_then(|f| f.sync_all())
                .map_err(|e| e.to_string())?;
            staged.publish()?;
        }
        let mut path_hash = aede_audio::integrity::TransportDigest::new(0, 1)?;
        path_hash.push(0, self.path.as_os_str().as_encoded_bytes())?;
        let recovery = serde_json::json!({
            "version":1, "original_path":self.path,
            "original_sha256":self.revision, "proposed_sha256":self.snapshot.revision,
            "publication":"prepared",
        });
        let receipt = backup.join(format!(
            "{}-{}-{}.json",
            path_hash.digest(),
            self.revision,
            self.snapshot.revision
        ));
        crate::atomic_file::write(
            &receipt,
            &serde_json::to_vec_pretty(&recovery).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        admit()?;
        if revision(&self.path)? != self.revision {
            return Err("file changed before replacement".into());
        }
        self.output.publish()?;
        Ok(self.snapshot)
    }
}
