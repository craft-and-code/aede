//! Shared review semantics for evidence supplied by independent catalogues.
#![forbid(unsafe_code)]

pub mod walkthrough;

/// How the provider found the candidate, independent of the reader's decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    /// Reached by identifier.
    Identified,
    /// Reached by comparing names or metadata, scored from 0 to 100.
    Matched(u8),
}

impl Confidence {
    /// A comparison never becomes an identifier lookup, even at 100.
    pub fn matched(score: u8) -> Self {
        Self::Matched(score.min(100))
    }

    /// Whether this was an identifier lookup.
    pub fn is_certain(self) -> bool {
        matches!(self, Self::Identified)
    }

    /// Apply a decision only after the caller has resolved the exact identity.
    /// Conflict checks can be expensive and are only needed for unreviewed IDs.
    pub fn trusted(
        self,
        decision: Option<ReviewDecision>,
        conflict: impl FnOnce() -> bool,
    ) -> bool {
        match decision {
            Some(ReviewDecision::Accepted) => true,
            Some(ReviewDecision::Rejected) => false,
            None => self.is_certain() && !conflict(),
        }
    }
}

/// A reversible decision about one specific claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "lowercase")
)]
pub enum ReviewDecision {
    /// Allow this evidence to participate in navigation.
    Accepted,
    /// Retain the evidence while excluding its link.
    Rejected,
}

/// Aède's original compact selector. Use full keys for persistence and
/// reject ambiguous selections, even if a whole selector collides.
pub fn review_id<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for part in parts {
        for byte in part.bytes().chain(std::iter::once(0)) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    format!("{hash:016x}")
}

/// Select by a full ID or a unique prefix across the entire review set.
pub fn select<T>(
    items: impl IntoIterator<Item = T>,
    selector: &str,
    id: impl Fn(&T) -> &str,
    program: &str,
) -> Result<T, String> {
    let selector = selector.trim().to_ascii_lowercase();
    if selector.is_empty() {
        return Err(format!(
            "a review ID is required; run {program} review to list them"
        ));
    }
    let mut matches = items
        .into_iter()
        .filter(|item| id(item).starts_with(&selector));
    let Some(item) = matches.next() else {
        return Err(format!(
            "no review starts with \"{selector}\"; run {program} review --all for the current list"
        ));
    };
    if matches.next().is_some() {
        return Err(format!(
            "review ID \"{selector}\" is ambiguous; copy more characters from {program} review --all"
        ));
    }
    Ok(item)
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
