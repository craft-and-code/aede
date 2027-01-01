//! Offline diagnostics shared by Aède and Zénodote. Each catalogue decides
//! what constitutes evidence and which observations belong to the caller.
#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::collections::BTreeMap;

/// Default CLI detail count. Summaries always include all matching rows.
pub const DEFAULT_LIMIT: usize = 25;

/// Declaration order puts errors first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "lowercase")
)]
pub enum Severity {
    /// Prevents normal use.
    Error,
    /// Degrades navigation or calls for review.
    Warning,
    /// Informational observation.
    Info,
}

impl Severity {
    /// Stable spelling for the CLI and the wire.
    pub fn label(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }

    /// Accept the singular and plural CLI spellings.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "error" | "errors" => Some(Self::Error),
            "warning" | "warnings" => Some(Self::Warning),
            "info" | "infos" => Some(Self::Info),
            _ => None,
        }
    }
}

/// A host-specific observation. Keep its original type and JSON shape.
pub trait Diagnostic {
    /// Level used for filtering, ordering and counts.
    fn severity(&self) -> Severity;
    /// Grouping label in the human summary.
    fn category(&self) -> &str;
    /// Stable domain ordering within each severity.
    fn compare_details(&self, other: &Self) -> Ordering;
}

/// Count the issues at each observed severity.
pub fn summary(issues: &[impl Diagnostic]) -> BTreeMap<Severity, usize> {
    let mut out = BTreeMap::new();
    for issue in issues {
        *out.entry(issue.severity()).or_insert(0) += 1;
    }
    out
}

/// The same filtered snapshot feeds both the summary and the detail window.
pub struct Report<T> {
    issues: Vec<T>,
}

impl<T: Diagnostic> Report<T> {
    /// Apply the severity filter before counting or paginating.
    pub fn new(mut issues: Vec<T>, severity: Option<Severity>) -> Self {
        if let Some(level) = severity {
            issues.retain(|i| i.severity() == level);
        }
        issues.sort_by(|a, b| {
            a.severity()
                .cmp(&b.severity())
                .then_with(|| a.compare_details(b))
        });
        Self { issues }
    }

    /// Number of findings before pagination.
    pub fn total(&self) -> usize {
        self.issues.len()
    }

    /// All retained issues in report order.
    pub fn into_issues(self) -> Vec<T> {
        self.issues
    }

    /// A zero-based window. Use usize::MAX for all remaining rows.
    pub fn page(&self, offset: usize, limit: usize) -> &[T] {
        let start = offset.min(self.total());
        &self.issues[start..start.saturating_add(limit).min(self.total())]
    }

    /// Counts in severity order.
    pub fn summary(&self) -> BTreeMap<Severity, usize> {
        summary(&self.issues)
    }

    /// Highest count first, with alphabetical ties.
    pub fn categories(&self) -> Vec<(&str, usize)> {
        let mut counts = BTreeMap::<&str, usize>::new();
        for issue in &self.issues {
            *counts.entry(issue.category()).or_default() += 1;
        }
        let mut rows: Vec<_> = counts.into_iter().collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        rows
    }
}

/// Format a bounded sample of absent positions from a lazy sequence.
/// Even a bogus total in the billions only needs thirteen missing numbers.
pub fn missing_numbers(numbers: impl IntoIterator<Item = u32>) -> Option<String> {
    let mut numbers = numbers.into_iter().peekable();
    numbers.peek()?;
    let mut list = numbers
        .by_ref()
        .take(12)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    if numbers.next().is_some() {
        list.push('…');
    }
    Some(list)
}

/// `true` when two normalised names differ only by a first name reduced to its
/// initial: `o osbourne` and `ozzy osbourne`.
///
/// At least one earlier word must be abbreviated, and every abbreviation
/// must run in the same direction for the shorter spelling to be a variant.
pub fn initialism(one: &str, other: &str) -> bool {
    let (a, b): (Vec<&str>, Vec<&str>) = (
        one.split_whitespace().collect(),
        other.split_whitespace().collect(),
    );
    let (Some((last_a, first_a)), Some((last_b, first_b))) = (a.split_last(), b.split_last())
    else {
        return false;
    };
    let abbreviates = |short: &[&str], full: &[&str]| {
        short.iter().zip(full).all(|(&short, &full)| {
            short == full || (short.chars().count() == 1 && full.starts_with(short))
        })
    };
    last_a == last_b
        && first_a.len() == first_b.len()
        && first_a != first_b
        && (abbreviates(first_a, first_b) || abbreviates(first_b, first_a))
}

/// `true` when one name's words are the tail of the other's: `osbourne` inside
/// `ozzy osbourne`.
///
/// Whole words, never a substring, because a substring match is what merges
/// `Young` into everybody. On its own this is far too loose to act on, which is
/// why callers must also require a shared release or book.
pub fn shortened(one: &str, other: &str) -> bool {
    let (a, b): (Vec<&str>, Vec<&str>) = (one.split(' ').collect(), other.split(' ').collect());
    let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
    !short.is_empty() && short.len() < long.len() && long.ends_with(&short[..])
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
