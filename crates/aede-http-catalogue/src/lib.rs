//! Shared HTTP conventions for operator edits of a catalogue.
#![forbid(unsafe_code)]
use aede_sources::ReviewDecision;
use std::hash::{Hash, Hasher};

/// Preserve the original Aède string stamp. Use for optimistic comparisons
/// inside a running installation, never as an authorization or permanent ID.
pub fn stamp(value: &str) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// A terminal prefix is insufficient for a remote decision.
pub fn full_hex(value: &str, width: usize) -> bool {
    width > 0 && value.len() == width && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn valid_label(value: &str, max_bytes: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max_bytes && !value.chars().any(char::is_control)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Accept,
    Reject,
    Undo,
}

// Derived unit enums also accept external tags such as {"undo": null}.
// A decision must be a single explicit JSON string on both servers.
impl<'de> serde::Deserialize<'de> for Action {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        match String::deserialize(input)?.as_str() {
            "accept" => Ok(Self::Accept),
            "reject" => Ok(Self::Reject),
            "undo" => Ok(Self::Undo),
            other => Err(serde::de::Error::unknown_variant(
                other,
                &["accept", "reject", "undo"],
            )),
        }
    }
}

impl Action {
    /// Undo removes the decision while retaining its evidence.
    pub fn decision(self) -> Option<ReviewDecision> {
        match self {
            Self::Accept => Some(ReviewDecision::Accepted),
            Self::Reject => Some(ReviewDecision::Rejected),
            Self::Undo => None,
        }
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
