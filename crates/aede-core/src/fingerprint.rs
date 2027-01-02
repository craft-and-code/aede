//! The acoustic fingerprint of a file: what the audio *is*, not what it says.
//!
//! # Why this exists
//!
//! Every other identifier in this program comes out of the tags, and a badly
//! tagged file therefore cannot be identified at all: `track03.mp3` with no
//! title and no artist is invisible to MusicBrainz, because there is nothing
//! to ask about. A fingerprint is computed from the **decoded audio**, so it
//! answers for a file whose tags say nothing, and it disagrees with a file
//! whose tags say the wrong thing.
//!
//! # It is computed, not fetched — and stored beside the checksum
//!
//! A fingerprint is Aède's own conclusion about the bytes, like
//! [`crate::audit::integrity`] and unlike anything in `sources.json`: nobody
//! told us, we worked it out. So it lives on [`crate::model::AudioFile`] and
//! is carried across a rescan by the same size-and-mtime rule the integrity
//! verdict uses. What **AcoustID** answers when shown one is a different
//! thing entirely, and goes in the attributed layer where every other
//! source's claim goes.
//!
//! Chromaprint's `fpcalc` measures the complete input with `-length 0`.
//! Its default algorithm is compatible with AcoustID. The same helper reports
//! the duration required for identification, including for unindexed files.

use std::process::Command;

/// What one file's audio amounts to, for a service that identifies audio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    /// The base64 compressed fingerprint, as emitted by fpcalc.
    pub data: String,
    /// The track's length in whole seconds, which the lookup also needs.
    pub seconds: u32,
}

/// Find fpcalc on PATH or in a standard macOS Homebrew installation.
pub fn find() -> Option<std::path::PathBuf> {
    let candidates = [std::path::Path::new("fpcalc")];
    #[cfg(target_os = "macos")]
    let candidates = candidates.into_iter().chain([
        std::path::Path::new("/opt/homebrew/bin/fpcalc"),
        std::path::Path::new("/usr/local/bin/fpcalc"),
    ]);
    for program in candidates {
        if Command::new(program)
            .arg("-version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
        {
            return Some(program.to_owned());
        }
    }
    None
}

/// Compute a complete fingerprint of one regular local file.
pub fn of(program: &std::path::Path, path: &std::path::Path) -> Result<Fingerprint, String> {
    let path = local_file(path)?;
    run_fpcalc(program, &path)
}

/// Compute an observation only while the source matches its scanned file.
pub fn of_catalogued(
    program: &std::path::Path,
    catalog: &crate::model::Catalog,
    file: &crate::model::AudioFile,
) -> Result<Fingerprint, String> {
    of_catalogued_with_snapshot(program, catalog, file).map(|(fingerprint, _)| fingerprint)
}

/// Retain the checked file metadata so a deferred publication can verify it again.
pub fn of_catalogued_with_snapshot(
    program: &std::path::Path,
    catalog: &crate::model::Catalog,
    file: &crate::model::AudioFile,
) -> Result<(Fingerprint, std::fs::Metadata), String> {
    let path = std::path::Path::new(&file.path);
    let resolved = local_file(path)?;
    let before = std::fs::metadata(&resolved).map_err(|error| error.to_string())?;
    let matches_snapshot = |path| {
        std::fs::metadata(path)
            .is_ok_and(|current| crate::scan::same_file_snapshot(&before, &current))
    };
    if !crate::user::PlaybackSource::from_catalog(catalog, file).matches_metadata(&before)
        || !matches_snapshot(path)
    {
        return Err("file changed since the scan; run aede scan before fingerprinting it".into());
    }
    let result = run_fpcalc(program, &resolved);
    if !matches_snapshot(path) || !matches_snapshot(&resolved) {
        return Err("file changed during fingerprinting; run aede scan before retrying".into());
    }
    result.map(|fingerprint| (fingerprint, before))
}

fn run_fpcalc(program: &std::path::Path, path: &std::path::Path) -> Result<Fingerprint, String> {
    let out = Command::new(program)
        .args(["-length", "0"])
        .arg(path)
        .output()
        .map_err(|error| format!("fpcalc could not be run: {error}"))?;
    if !out.status.success() {
        return Err(said(&out.stderr));
    }
    read_fpcalc(&String::from_utf8_lossy(&out.stdout))
}

fn local_file(path: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let fail = |detail: &dyn std::fmt::Display| {
        format!(
            "a local regular file is required for fingerprinting: {}: {detail}",
            path.display()
        )
    };
    let resolved = std::fs::canonicalize(path).map_err(|error| fail(&error))?;
    crate::copy::validate_source(&resolved).map_err(|error| fail(&error))?;
    Ok(resolved)
}

/// The last thing a failed program said, for a message worth reading.
fn said(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    text.lines()
        .rfind(|line| !line.trim().is_empty())
        .unwrap_or("it failed without saying why")
        .to_string()
}

/// Reads `fpcalc`'s two lines: `DURATION=` and `FINGERPRINT=`.
///
/// Decimal fractions are truncated to whole seconds. Reject duplicate fields
/// and durations with malformed fractions, signs or values outside `u32`.
pub fn read_fpcalc(stdout: &str) -> Result<Fingerprint, String> {
    let mut data = None;
    let mut seconds = None;
    for line in stdout.lines() {
        match line.split_once('=') {
            Some(("FINGERPRINT", value)) if data.is_none() => data = Some(value.trim()),
            Some(("DURATION", value)) if seconds.is_none() => {
                seconds = Some(parse_seconds(value.trim())?);
            }
            Some(("FINGERPRINT" | "DURATION", _)) => {
                return Err("fpcalc returned duplicate fields".to_string());
            }
            _ => {}
        }
    }
    usable(data.unwrap_or_default(), seconds.unwrap_or_default())
}

fn parse_seconds(value: &str) -> Result<u32, String> {
    let (whole, fraction) = value
        .split_once('.')
        .map_or((value, None), |(whole, fraction)| (whole, Some(fraction)));
    if whole.is_empty()
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
        || fraction
            .is_some_and(|part| part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return Err("fpcalc returned an invalid duration".to_string());
    }
    whole
        .parse()
        .map_err(|_| "fpcalc returned a duration outside the supported range".to_string())
}

/// An empty fingerprint and a zero length are each refused, because either
/// makes a lookup that cannot mean anything: AcoustID needs both, and sending
/// a blank one asks the service to match silence against its whole index.
fn usable(data: &str, seconds: u32) -> Result<Fingerprint, String> {
    if data.is_empty() {
        return Err("no fingerprint came back: the audio may be too short".to_string());
    }
    if seconds == 0 {
        return Err("no duration is known for this file, and a lookup needs one".to_string());
    }
    Ok(Fingerprint {
        data: data.to_owned(),
        seconds,
    })
}

/// Installation guidance when the fingerprint helper is unavailable.
pub fn missing() -> &'static str {
    "Chromaprint fingerprinting needs fpcalc on the machine running Aède.

  macOS          brew install chromaprint
  Debian/Ubuntu  apt install libchromaprint-tools
  Other systems  https://acoustid.org/chromaprint"
}

#[cfg(test)]
#[path = "fingerprint_test_support.rs"]
mod test_support;
#[cfg(test)]
#[path = "fingerprint_tests.rs"]
mod tests;

#[path = "fingerprint_process.rs"]
mod process;
pub use process::{of_checked, of_first_seconds};
