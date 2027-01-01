//! Selection and grouping for local fingerprints. The host decides which
//! identifiers, names and measurements are usable for its media.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Unidentified,
    Missing,
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Measure,
    Stored,
    Identified,
    Named,
}

impl Selection {
    /// A stored result takes precedence over either form of identification.
    /// Full runs bypass the cache, missing-only runs ignore catalogue tags.
    pub fn decide(self, stored: bool, identified: bool, named: bool) -> Decision {
        match self {
            Self::Full => Decision::Measure,
            _ if stored => Decision::Stored,
            Self::Unidentified if identified => Decision::Identified,
            Self::Unidentified if named => Decision::Named,
            _ => Decision::Measure,
        }
    }
}

/// Group comparable evidence in key order, preserving input order within
/// each group. Supply only usable keys, with one entry per file.
pub fn groups<K: Ord, T>(items: impl IntoIterator<Item = (K, T)>) -> BTreeMap<K, Vec<T>> {
    let mut groups = BTreeMap::<K, Vec<T>>::new();
    for (key, item) in items {
        groups.entry(key).or_default().push(item);
    }
    groups.retain(|_, items| items.len() > 1);
    groups
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
