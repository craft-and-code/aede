//! Common policy for explicit, progressively saved catalogue requests.
#![forbid(unsafe_code)]
use std::time::Duration;

pub const CONFIRM_ABOVE: usize = 20;
pub const RETRY_AFTER: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(15),
];

/// The host distinguishes transient overload from hard limits and permanent errors.
pub fn with_backoff<T, E>(
    mut request: impl FnMut() -> Result<T, E>,
    backoff: &[Duration],
    transient: impl Fn(&E) -> bool,
) -> Result<T, E> {
    let mut attempt = 0;
    loop {
        match request() {
            Err(ref error) if attempt < backoff.len() && transient(error) => {
                std::thread::sleep(backoff[attempt]);
                attempt += 1;
            }
            other => return other,
        }
    }
}

/// A complete, ordered provider listing. A short page advances by the
/// observed count. Callers only get rows after the whole walk succeeds.
#[derive(Debug, PartialEq, Eq)]
pub enum PageError<E> {
    Request(E),
    ChangedTotal,
    Duplicate,
    Incomplete,
    Limit,
}

/// The reader checks provider-specific offsets, identifiers and row bounds.
/// A complete empty result is cacheable. An interrupted list never is.
pub fn complete_pages<T, K: Ord, E>(
    limit: usize,
    mut read: impl FnMut(usize) -> Result<(Vec<T>, usize), E>,
    key: impl Fn(&T) -> K,
) -> Result<Vec<T>, PageError<E>> {
    let mut all = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut expected = None;
    for _ in 0..limit {
        let (rows, total) = read(all.len()).map_err(PageError::Request)?;
        if *expected.get_or_insert(total) != total {
            return Err(PageError::ChangedTotal);
        }
        let count = rows.len();
        for row in rows {
            if !seen.insert(key(&row)) {
                return Err(PageError::Duplicate);
            }
            all.push(row);
        }
        if all.len() == total {
            return Ok(all);
        }
        if count == 0 || all.len() > total {
            return Err(PageError::Incomplete);
        }
    }
    Err(PageError::Limit)
}

#[cfg(feature = "http")]
pub mod http;

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
