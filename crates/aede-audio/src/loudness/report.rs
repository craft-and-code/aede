//! Portable complete-programme evidence. Historical reports stay readable;
//! only exact current membership/decoder/policy evidence admits playback gain.
use super::{MeasuredProgramme, Measurement, ProgrammeCache};
use crate::source_identity::{Identity, file_revision};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::UNIX_EPOCH,
};
const METHOD: &str = "ebu-r128-native-listening-88200-stereo-v1";
const MAX_BYTES: usize = 4 * 1024 * 1024;
fn stamp(path: &Path) -> Option<Value> {
    let canonical = std::fs::canonicalize(path).ok()?;
    let metadata = std::fs::metadata(path).ok()?;
    let time = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    if !metadata.is_file() || !canonical.is_absolute() {
        return None;
    }
    Some(
        json!({"path":canonical.to_str()?,"size":metadata.len(),"mtime":time.as_secs(),"nanos":time.subsec_nanos(),"revision":file_revision(&metadata)}),
    )
}
impl MeasuredProgramme {
    /// Export complete original listening-PCM evidence after revalidating every member.
    /// The decoder token belongs to the analysis owner and must match at reuse.
    pub fn report(
        &self,
        decoder: &str,
        current: impl Fn() -> Result<(), String>,
    ) -> Result<Value, String> {
        current()?;
        if decoder.is_empty() || decoder.len() > 1024 {
            return Err("Invalid album decoder provenance.".into());
        }
        let mut files = Vec::with_capacity(self.files.len());
        let mut source_paths = Vec::with_capacity(self.files.len());
        for (path, _) in &self.files {
            current()?;
            source_paths.push(
                std::path::absolute(path)
                    .map_err(|e| e.to_string())?
                    .into_os_string()
                    .into_string()
                    .map_err(|_| "Album source path is not UTF-8.")?,
            );
            files.push(
                stamp(path).ok_or("Album report requires precise absolute source identities.")?,
            );
        }
        self.check_current(&current)?;
        let value = json!({"version":1,"method":METHOD,"decoder":decoder,"files":files,"source_paths":source_paths,"measurement":self.measurement.map(|m|json!({"integrated_lufs":m.integrated_lufs,"true_peak":m.true_peak}))});
        if value.to_string().len() > MAX_BYTES {
            return Err("Album evidence exceeds 4 MiB.".into());
        }
        Ok(value)
    }
}
impl ProgrammeCache {
    /// Admit a report only for the exact ordered current sources and decoder contract.
    /// Malformed, old, incomplete or stale evidence is a cache miss; cancellation is an error.
    pub fn import_report(
        &mut self,
        paths: &[PathBuf],
        value: &Value,
        decoder: &str,
        current: impl Fn() -> Result<(), String>,
    ) -> Result<Option<Arc<MeasuredProgramme>>, String> {
        current()?;
        let admitted: Result<Option<Arc<MeasuredProgramme>>, String> = (|| {
            if value.as_object().is_none_or(|map| {
                map.keys().any(|key| {
                    ![
                        "version",
                        "method",
                        "decoder",
                        "files",
                        "source_paths",
                        "measurement",
                    ]
                    .contains(&key.as_str())
                })
            }) {
                return Ok(None);
            }
            if paths.is_empty()
                || paths.len() > 4096
                || value.to_string().len() > MAX_BYTES
                || value["version"].as_u64() != Some(1)
                || value["method"].as_str() != Some(METHOD)
                || value["decoder"].as_str() != Some(decoder)
            {
                return Ok(None);
            }
            let Some(members) = value["files"]
                .as_array()
                .filter(|files| files.len() == paths.len())
            else {
                return Ok(None);
            };
            // Original absolute spellings are display-only aliases, not freshness evidence.
            if value.get("source_paths").is_some_and(|aliases| {
                !aliases.as_array().is_some_and(|a| {
                    a.len() == members.len()
                        && a.iter()
                            .all(|v| v.as_str().is_some_and(|p| Path::new(p).is_absolute()))
                })
            }) {
                return Ok(None);
            }
            let measurement = if value.get("measurement") == Some(&Value::Null) {
                None
            } else {
                let Some(lufs) = value["measurement"]["integrated_lufs"]
                    .as_f64()
                    .filter(|v| v.is_finite() && v.abs() <= f32::MAX as f64)
                else {
                    return Ok(None);
                };
                let peak = match value["measurement"].get("true_peak") {
                    Some(Value::Null) => None,
                    Some(v) => match v
                        .as_f64()
                        .filter(|n| n.is_finite() && (*n as f32) > 0. && *n <= f32::MAX as f64)
                    {
                        Some(n) => Some(n as f32),
                        None => return Ok(None),
                    },
                    None => return Ok(None),
                };
                Some(Measurement {
                    integrated_lufs: lufs as f32,
                    true_peak: peak,
                })
            };
            let mut files = Vec::with_capacity(paths.len());
            for (path, saved) in paths.iter().zip(members) {
                current()?;
                let Some(identity) = Identity::capture(path) else {
                    return Ok(None);
                };
                if stamp(path).as_ref() != Some(saved) {
                    return Ok(None);
                }
                files.push((path.clone(), identity));
            }
            let result = Arc::new(MeasuredProgramme { files, measurement });
            // A change during admission invalidates evidence instead of manufacturing freshness.
            for (path, identity) in &result.files {
                current()?;
                if identity.check(path).is_err() {
                    return Ok(None);
                }
            }
            Ok(Some(result))
        })();
        current()?;
        let admitted = admitted?;
        if let Some(entry) = &admitted {
            self.entry = Some(entry.clone());
        }
        Ok(admitted)
    }
}
#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
