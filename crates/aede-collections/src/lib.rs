//! Collection rules shared by Aède and Zénodote. Each catalogue supplies its
//! own query evaluator, member identities and versioned document fields.
#![forbid(unsafe_code)]

use serde::{Serialize, de::DeserializeOwned};
use std::collections::BTreeSet;

/// Reserved discriminator for a manual definition in a saved expression.
pub const PREFIX: &str = "manual-v1:";
pub const MAX_MEMBERS: usize = 4096;
pub const MAX_EDIT_REFERENCES: usize = MAX_MEMBERS;
pub const MAX_GROUPS: usize = 128;
pub const MAX_DEFINITION_BYTES: usize = 512 * 1024;

/// Stored definitions without a manual envelope are live queries.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Smart,
    Manual,
}

impl Mode {
    pub fn of(expression: &str) -> Self {
        if expression.starts_with(PREFIX) {
            Self::Manual
        } else {
            Self::Smart
        }
    }
}

/// Name lookup and uniqueness use the host's query spelling, retaining symbols.
pub fn name_key(name: &str) -> String {
    let key = aede_query::normalize(name);
    if key.is_empty() {
        name.trim().to_owned()
    } else {
        key
    }
}

/// Apply current creation limits independently of legacy lookups.
pub fn validate_name(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() || name.len() > 256 {
        return Err("name must contain 1 to 256 bytes");
    }
    Ok(())
}

/// Accept current opaque IDs and the deterministic legacy format.
pub fn valid_collection_id(id: &str) -> bool {
    let digits = id
        .strip_prefix("collection-")
        .filter(|s| s.len() == 64)
        .or_else(|| {
            id.strip_prefix("collection-legacy-")
                .filter(|s| s.len() == 32)
        });
    digits.is_some_and(|s| {
        s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// Feed the stable ID, length-delimited name and complete definition into the
/// host's revision digest. Favourites and timestamps are independent of content.
pub fn write_revision(id: &str, name: &str, expression: &str, mut update: impl FnMut(&[u8])) {
    update(id.as_bytes());
    update(&(name.len() as u64).to_le_bytes());
    update(name.as_bytes());
    update(expression.as_bytes());
}

/// Validate a saved rule before delegating field resolution to the host.
pub fn parse_rule<T, E: std::fmt::Display>(
    rule: &str,
    parse: impl FnOnce(&str) -> Result<T, E>,
) -> Result<T, String> {
    if rule.trim().is_empty() || rule.len() > 8192 || rule.starts_with(PREFIX) {
        return Err("An intelligent rule must contain 1 to 8192 bytes.".into());
    }
    parse(rule).map_err(|error| error.to_string())
}

/// Editing a live rule requires explicitly restoring any frozen snapshot first.
pub fn replace_rule<T, E: std::fmt::Display>(
    current: &str,
    replacement: &str,
    parse: impl FnOnce(&str) -> Result<T, E>,
) -> Result<String, String> {
    if Mode::of(current) == Mode::Manual {
        return Err("Restore the original rule before editing a manual collection's rule.".into());
    }
    parse_rule(replacement, parse)?;
    Ok(replacement.to_owned())
}

/// A complete snapshot, including the unmodified source expression.
pub struct Frozen<T> {
    pub members: BTreeSet<T>,
    pub rule: String,
}

/// Evaluate once under the caller's lock. Empty results still retain the rule.
pub fn freeze<T: Ord>(
    rule: &str,
    select: impl FnOnce(&str) -> Result<BTreeSet<T>, String>,
) -> Result<Frozen<T>, String> {
    let members = parse_rule(rule, select)?;
    check_count(members.len())?;
    Ok(Frozen {
        members,
        rule: rule.to_owned(),
    })
}

/// Discard manual changes and return to the exact rule retained during freeze.
pub fn reactivate(rule: Option<String>) -> Result<String, String> {
    rule.ok_or_else(|| "This manual collection has no retained intelligent rule.".into())
}

pub fn check_count(count: usize) -> Result<(), String> {
    if count > MAX_MEMBERS {
        return Err("Manual collection exceeds 4096 members.".into());
    }
    Ok(())
}

/// Apply resolved references to a candidate set. Validate the final combined
/// count (including any host-specific member types) before publishing it.
pub fn edit_members<T: Ord>(
    members: &mut BTreeSet<T>,
    add: bool,
    changes: impl IntoIterator<Item = T>,
) {
    if add {
        members.extend(changes);
    } else {
        for member in changes {
            members.remove(&member);
        }
    }
}

/// Preserve each application's member representation inside the bounded envelope.
pub fn encode_manual(value: &impl Serialize) -> Result<String, String> {
    let encoded = format!(
        "{PREFIX}{}",
        serde_json::to_string(value).map_err(|e| e.to_string())?
    );
    check_bytes(&encoded)?;
    Ok(encoded)
}

/// The caller validates the decoded member types, uniqueness and retained rule.
pub fn decode_manual<D: DeserializeOwned>(expression: &str) -> Result<D, String> {
    check_bytes(expression)?;
    let text = expression
        .strip_prefix(PREFIX)
        .ok_or("Not a manual collection.")?;
    serde_json::from_str(text).map_err(|_| "Invalid manual collection document.".into())
}

fn check_bytes(expression: &str) -> Result<(), String> {
    if expression.len() > MAX_DEFINITION_BYTES {
        return Err("Manual collection exceeds its byte budget.".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
