//! Catalogue-neutral verdicts and file verification for Aède and Zénodote.
#![forbid(unsafe_code)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Result of comparing a digest with an independent reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pending,
    Verified,
    MissingReference,
    Unsupported,
    Failed,
    Partial,
}
impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Verified => "verified",
            Self::MissingReference => "missing_reference",
            Self::Unsupported => "unsupported",
            Self::Failed => "failed",
            Self::Partial => "partial",
        }
    }
}

/// What is known about the integrity of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContainerVerdict {
    /// This verifier has no supported checksum for the container. Repeating
    /// the same check gives no integrity evidence; other checks may exist.
    NothingToCheck,
    /// Every checksum matched.
    Intact,
    /// At least one did not: the file has been damaged since it was written.
    Damaged {
        /// Where it went wrong, in plain words, so a report can name it.
        detail: String,
    },
}

impl ContainerVerdict {
    /// Short lowercase name, for a report line.
    pub fn label(&self) -> &'static str {
        match self {
            ContainerVerdict::NothingToCheck => "nothing to check",
            ContainerVerdict::Intact => "intact",
            ContainerVerdict::Damaged { .. } => "damaged",
        }
    }

    /// Key used in the catalog file and in the SQL schema.
    pub fn key(&self) -> &'static str {
        match self {
            ContainerVerdict::NothingToCheck => "nothing_to_check",
            ContainerVerdict::Intact => "intact",
            ContainerVerdict::Damaged { .. } => "damaged",
        }
    }
}

/// The outcome of one verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// What was concluded.
    pub verdict: ContainerVerdict,
    /// How it was reached, kept so a stored verdict can be read later knowing
    /// what it was worth: a frame checksum is not an MD5 of the decoded audio.
    pub method: &'static str,
    /// Number of frames, members or pages verified.
    pub units: usize,
}

impl Report {
    pub fn nothing() -> Report {
        Report {
            verdict: ContainerVerdict::NothingToCheck,
            method: "none",
            units: 0,
        }
    }
}

pub fn reference(value: &str) -> Result<String, String> {
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("SHA-256 reference must contain 64 hexadecimal digits.".into());
    }
    Ok(value.to_ascii_lowercase())
}

#[cfg(feature = "sha256")]
mod file;
#[cfg(feature = "sha256")]
pub use file::{FileAudit, Source, audit_file};

#[cfg(all(feature = "sha256", feature = "json"))]
pub fn file_audit_json(a: &FileAudit) -> serde_json::Value {
    serde_json::json!({"version":1,"scope":"whole_file_bytes","algorithm":"sha256","status":a.verdict.as_str(),"bytes":a.bytes,"actual":a.sha256,"expected":a.expected})
}

/// Each completed group can be committed before starting the next one.
pub const SAVE_EVERY: usize = 250;

/// Zero selects the available parallelism.
pub fn resolve_threads(requested: usize) -> usize {
    if requested > 0 {
        requested
    } else {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
    }
}

/// Run a bounded batch with dynamic scheduling. Return rows in input order,
/// including individual failures. Publication belongs to the calling thread.
pub fn run_batch<T: Sync, R: Send>(
    items: &[T],
    threads: usize,
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let count = resolve_threads(threads).min(items.len());
    if count <= 1 {
        return items.iter().map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let results = Mutex::new(Vec::with_capacity(items.len()));
    let worker = || loop {
        let index = next.fetch_add(1, Ordering::Relaxed);
        let Some(item) = items.get(index) else { break };
        let row = work(item);
        results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((index, row));
    };
    std::thread::scope(|scope| {
        for _ in 1..count {
            // The caller can finish the queue if the OS limits new workers.
            if std::thread::Builder::new()
                .spawn_scoped(scope, worker)
                .is_err()
            {
                break;
            }
        }
        worker();
    });
    let mut rows = results.into_inner().unwrap_or_else(|e| e.into_inner());
    rows.sort_unstable_by_key(|(index, _)| *index);
    rows.into_iter().map(|(_, row)| row).collect()
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
