//! Collision and undo policies for private catalogue records.
//! The caller resolves references and takes snapshots for a single trusted owner.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

/// The caller filters candidates using its own content evidence.
pub fn unique_candidate<T>(candidates: impl IntoIterator<Item = T>) -> Option<T> {
    let mut matching = candidates.into_iter();
    let candidate = matching.next()?;
    matching.next().is_none().then_some(candidate)
}

/// A unique match in one direction may still have several competing sources.
pub fn retain_uncontested<O: Ord + Clone, K: Ord + Clone>(moves: &mut BTreeMap<(O, K), K>) {
    let mut destinations = BTreeMap::new();
    for ((owner, _), to) in &*moves {
        *destinations
            .entry((owner.clone(), to.clone()))
            .or_insert(0usize) += 1;
    }
    moves.retain(|(owner, _), to| destinations.get(&(owner.clone(), to.clone())) == Some(&1));
}

/// Optimistic edit guard for a reviewed operation. Never use as an integrity digest.
pub fn revision(
    owner: &str,
    from: &str,
    to: &str,
    snapshots: impl IntoIterator<Item = impl AsRef<str>>,
) -> String {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for token in [owner, from, to] {
        token.hash(&mut hash);
    }
    for snapshot in snapshots {
        snapshot.as_ref().hash(&mut hash);
    }
    format!("{:016x}", hash.finish())
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Decision {
    Add,
    Replace,
    Keep,
}

/// A tied timestamp never displaces a local edit, including on repeated imports.
pub fn decide(local: Option<u64>, incoming: u64) -> Decision {
    match local {
        None => Decision::Add,
        Some(stamp) if stamp < incoming => Decision::Replace,
        Some(_) => Decision::Keep,
    }
}

/// Check eligibility before resolving the affected records.
pub fn check_targets<K: PartialEq>(
    from: K,
    to: K,
    source_exists: bool,
    destination_exists: bool,
) -> Result<(), &'static str> {
    if from != to {
        return Err("reattachment requires two references of the same kind");
    }
    if source_exists {
        return Err("the source still exists; only waiting references can be reattached");
    }
    if !destination_exists {
        return Err("the destination is not in the catalog");
    }
    Ok(())
}

pub fn check_records(has_source: bool, destination_occupied: bool) -> Result<(), &'static str> {
    if !has_source {
        return Err("no personal record for this owner uses the source reference");
    }
    if destination_occupied {
        return Err(
            "the destination already has personal data; reattachment would merge or overwrite it",
        );
    }
    Ok(())
}

/// Defer snapshot work until the audit entry is eligible for undo.
pub fn check_undo(
    undone_at: Option<u64>,
    source_occupied: impl FnOnce() -> bool,
    destination_unchanged: impl FnOnce() -> bool,
) -> Result<(), &'static str> {
    if undone_at.is_some() {
        return Err("this reattachment has already been undone");
    }
    if source_occupied() {
        return Err("the original reference now has personal data; undo would overwrite it");
    }
    if !destination_unchanged() {
        return Err("the reattached records have changed; undo would discard newer personal data");
    }
    Ok(())
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
