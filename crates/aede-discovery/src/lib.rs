//! Offline discovery across attributed catalogues.
#![forbid(unsafe_code)]
use aede_query::SearchText;
use std::collections::BTreeSet;

/// Aède's stable, ordered relation token. Components must not contain NUL.
pub fn relation_id(
    from: &str,
    kind: &str,
    to: &str,
    source: &str,
    source_id: Option<&str>,
) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for part in [from, kind, to, source, source_id.unwrap_or_default()] {
        for byte in part.bytes().chain(std::iter::once(0)) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    format!("{hash:016x}")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SelectionError {
    Empty,
    Missing,
    Ambiguous,
}

/// Only missing live IDs allow a fallback to a retained annotation.
pub fn select<T>(
    items: impl IntoIterator<Item = T>,
    selector: &str,
    id: impl Fn(&T) -> String,
) -> Result<T, SelectionError> {
    let needle = selector.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return Err(SelectionError::Empty);
    }
    let mut found = items
        .into_iter()
        .filter(|item| id(item).starts_with(&needle));
    let first = found.next().ok_or(SelectionError::Missing)?;
    if found.next().is_some() {
        return Err(SelectionError::Ambiguous);
    }
    Ok(first)
}

pub fn matches_edge(
    query: &SearchText<'_>,
    from: &str,
    kind: &str,
    to: &str,
    id: impl FnOnce() -> String,
) -> bool {
    query.occurs_in(from)
        || query.occurs_in(to)
        || query.occurs_in(kind)
        || id().starts_with(query.needle())
}

pub fn labels(value: &str) -> Result<BTreeSet<String>, String> {
    let tags: BTreeSet<_> = value
        .split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .collect();
    if tags.is_empty() {
        return Err("--tag expects one or more comma-separated labels".into());
    }
    Ok(tags)
}

/// Keep editorial exclusions and personal choices independently visible.
pub fn held_back(reason: Option<String>, set_aside: bool) -> Option<String> {
    match (reason, set_aside) {
        (Some(reason), true) => Some(format!("{reason}, set aside")),
        (None, true) => Some("set aside".into()),
        (other, false) => other,
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
