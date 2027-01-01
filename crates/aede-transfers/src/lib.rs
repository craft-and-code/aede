//! Shared bounds and optimistic concurrency for library and account transfers.
#![forbid(unsafe_code)]

pub const MAX_DOCUMENT: usize = 64 * 1024 * 1024;
pub const MAX_ENVELOPE: usize = 2 * MAX_DOCUMENT + 1024;
pub const UPLOAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// The host computes both stamps from trusted state. This is a freshness
/// check, independent of the access checks required at publication.
pub fn matches_preview(
    supplied_revision: Option<&str>,
    supplied_document: Option<&str>,
    revision: &str,
    document_revision: &str,
) -> bool {
    !revision.is_empty()
        && !document_revision.is_empty()
        && supplied_revision == Some(revision)
        && supplied_document == Some(document_revision)
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
