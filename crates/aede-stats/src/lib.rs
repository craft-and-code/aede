//! Deterministic catalogue statistics. Hosts choose the counting unit and
//! resolve identities before recording observations.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

/// One labelled row of a count and disk usage breakdown.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Bucket {
    /// Display name supplied by the host.
    pub label: String,
    /// Number of observations.
    pub count: usize,
    /// Sum of their sizes, saturating at the largest unsigned byte count.
    pub bytes: u64,
}

/// Count observations and accumulate their byte sizes by key.
#[derive(Debug, Default)]
pub struct Breakdown<K>(BTreeMap<K, (usize, u64)>);

impl<K: Ord> Breakdown<K> {
    /// Record one observation. Pass zero for an unweighted count.
    pub fn record(&mut self, key: K, bytes: u64) {
        let entry = self.0.entry(key).or_default();
        entry.0 = entry.0.saturating_add(1);
        entry.1 = entry.1.saturating_add(bytes);
    }

    /// Keep the native order of the keys, e.g. numeric sample rates or decades.
    pub fn ordered(self, label: impl Fn(K) -> String) -> Vec<Bucket> {
        self.0
            .into_iter()
            .map(|(key, (count, bytes))| Bucket {
                label: label(key),
                count,
                bytes,
            })
            .collect()
    }
}

impl<K: Ord + Into<String>> Breakdown<K> {
    /// Most frequent first, with ties in ascending label order.
    pub fn ranked(self) -> Vec<Bucket> {
        let mut rows = self.ordered(Into::into);
        rows.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));
        rows
    }
}

/// Rank already deduplicated counts. Break ties by the host's stable key.
pub fn top<K: Ord>(counts: BTreeMap<K, usize>, limit: usize) -> Vec<(K, usize)> {
    let mut list: Vec<_> = counts.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list.truncate(limit);
    list
}

/// Fraction of an eligible population, zero for an empty selection.
pub fn ratio(part: usize, total: usize) -> f64 {
    if total == 0 {
        0.0
    } else {
        part as f64 / total as f64
    }
}

/// Sort decades numerically, with missing and zero years last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Decade {
    /// Start of a decade.
    Known(u32),
    /// No usable year.
    #[default]
    Undated,
}

impl Decade {
    /// Group a calendar year under its decade.
    pub fn of(year: Option<u32>) -> Self {
        match year {
            None | Some(0) => Self::Undated,
            Some(year) => Self::Known(year / 10 * 10),
        }
    }

    /// Shared label in the catalogue reports.
    pub fn label(self) -> String {
        match self {
            Self::Known(year) => year.to_string(),
            Self::Undated => "No year".into(),
        }
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
