//! One bounded, in-memory programme result; every member participates in freshness checks.
use super::{Measurement, measure_readers, native::NativeReader};
use crate::{
    playback::{Normalization, PlaybackProfile, SourceGain, SourceLevels},
    source_identity::Identity,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
/// A successful complete decode, bound to ordered membership and precise local file identities.
#[derive(Debug)]
pub struct MeasuredProgramme {
    pub(super) files: Vec<(PathBuf, Identity)>,
    pub(super) measurement: Option<Measurement>,
}
impl MeasuredProgramme {
    /// Original integrated programme LUFS/peak; silence has no invented LUFS.
    pub fn measurement(&self) -> Option<Measurement> {
        self.measurement
    }
    /// Revalidate the complete programme before reusing its gain or seeking an active member.
    pub fn check_current(&self, current: impl Fn() -> Result<(), String>) -> Result<(), String> {
        for (path, identity) in &self.files {
            current()?;
            identity.check(path)?;
        }
        current()
    }
    fn reusable(&self, current: &dyn Fn() -> Result<(), String>) -> Result<bool, String> {
        for (path, identity) in &self.files {
            current()?;
            if identity.check(path).is_err() {
                return Ok(false);
            }
        }
        current()?;
        Ok(true)
    }
}
/// Cache one programme per renderer; no persisted or cross-account measurement state.
#[derive(Default)]
pub struct ProgrammeCache {
    pub(super) entry: Option<Arc<MeasuredProgramme>>,
}
impl ProgrammeCache {
    /// Measure all original sources before publishing a result; reuse only matching current membership.
    pub fn measure(
        &mut self,
        paths: &[PathBuf],
        current: impl Fn() -> Result<(), String>,
    ) -> Result<Arc<MeasuredProgramme>, String> {
        current()?;
        if paths.is_empty() || paths.len() > 4096 {
            return Err("An album programme requires 1 to 4096 source entries.".into());
        }
        if let Some(entry) = &self.entry
            && entry.files.iter().map(|(path, _)| path).eq(paths.iter())
            && entry.reusable(&current)?
        {
            current()?;
            return Ok(entry.clone());
        }
        let mut files = Vec::with_capacity(paths.len());
        for path in paths {
            current()?;
            let identity = Identity::capture(path)
                .ok_or("Album source is unavailable or is not a regular file.")?;
            if !identity.has_modified_time() {
                return Err("Album source modification time is unavailable.".into());
            }
            files.push((path.clone(), identity));
        }
        let measurement = measure_readers(paths, |path| NativeReader::open(path), &current)?;
        let result = Arc::new(MeasuredProgramme { files, measurement });
        result.check_current(&current)?;
        self.entry = Some(result.clone());
        Ok(result)
    }
    /// Resolve one common album gain/peak for every member, without relying on per-track analyses.
    pub fn source_gain(
        &mut self,
        profile: &PlaybackProfile,
        path: &Path,
        paths: &[PathBuf],
        current: impl Fn() -> Result<(), String>,
    ) -> Result<(SourceGain, Arc<MeasuredProgramme>), String> {
        profile.validate()?;
        if profile.normalize != Normalization::Album || !paths.iter().any(|member| member == path) {
            return Err("The current track must belong to the captured album programme.".into());
        }
        let programme = self.measure(paths, &current)?;
        let measurement = programme.measurement();
        let source = profile.source_gain(SourceLevels {
            album_lufs: measurement.map(|value| value.integrated_lufs),
            peak: measurement.and_then(|value| value.true_peak),
            ..Default::default()
        })?;
        Ok((source, programme))
    }
}
