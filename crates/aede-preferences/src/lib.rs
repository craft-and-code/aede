//! Owner-private application settings and selection policies.
//! Hosts supply JSON parsing, the catalogue group and the storage transaction.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

pub const MAX_PREFERENCES: usize = 8192;
pub const OWNER_PREFERENCES: usize = 64;
pub const PATCH_LIMIT: usize = 32;
pub const VALUE_BYTES: usize = 8192;
pub const MAX_PENDING: usize = 1024;
pub const OWNER_PENDING: usize = 256;

/// One bounded application document. Credentials belong in a separate store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientPreference {
    pub owner: String,
    pub key: String,
    /// Keep unknown application fields and the host's JSON representation.
    pub value: String,
}

pub fn valid_owner(owner: &str) -> bool {
    !owner.is_empty() && owner.len() <= 256
}

pub fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_:".contains(&b))
}

pub fn valid_preference(key: &str, value: &str, valid_json: impl Fn(&str) -> bool) -> bool {
    valid_key(key) && value.len() <= VALUE_BYTES && valid_json(value)
}

/// Existing engine-private rows count toward storage, but not toward a client quota.
pub fn validate(
    rows: &[ClientPreference],
    valid_json: impl Fn(&str) -> bool,
) -> Result<(), &'static str> {
    if rows.len() > MAX_PREFERENCES {
        return Err("too many client preferences");
    }
    let mut known = BTreeSet::new();
    for row in rows {
        if !valid_owner(&row.owner)
            || !valid_preference(&row.key, &row.value, &valid_json)
            || !known.insert((&row.owner, &row.key))
        {
            return Err("invalid or duplicate client preference");
        }
    }
    Ok(())
}

/// A validated set of changes. Removing a key is distinct from storing JSON null.
pub struct Patch {
    namespace: &'static str,
    changes: BTreeMap<String, Option<String>>,
}

impl Patch {
    pub fn new(
        namespace: &'static str,
        changes: impl IntoIterator<Item = (String, Option<String>)>,
        valid_json: impl Fn(&str) -> bool,
    ) -> Result<Self, &'static str> {
        let mut unique = BTreeMap::new();
        for (key, value) in changes {
            if unique.len() == PATCH_LIMIT
                || namespace.is_empty()
                || !key.starts_with(namespace)
                || !valid_key(&key)
                || value
                    .as_deref()
                    .is_some_and(|v| v.len() > VALUE_BYTES || !valid_json(v))
            {
                return Err("invalid application preferences");
            }
            if unique.insert(key, value).is_some() {
                return Err("duplicate preference key");
            }
        }
        if unique.is_empty() {
            return Err("empty preference patch");
        }
        Ok(Self {
            namespace,
            changes: unique,
        })
    }

    /// Apply to validated rows under the writer lock. SQL clients may load a
    /// private slice and count the omitted rows in the same transaction.
    pub fn apply(
        self,
        owner: &str,
        rows: &mut Vec<ClientPreference>,
        omitted: usize,
    ) -> Result<bool, &'static str> {
        if !valid_owner(owner) {
            return Err("invalid preference owner");
        }
        let current: BTreeMap<_, _> = rows
            .iter()
            .filter(|row| row.owner == owner && row.key.starts_with(self.namespace))
            .map(|row| (row.key.as_str(), row.value.as_str()))
            .collect();
        let mut count = 0;
        let mut changes = self.changes;
        changes.retain(|key, proposed| {
            let previous = current.get(key.as_str()).copied();
            if previous.is_none() && proposed.is_some() {
                count += 1;
            }
            previous != proposed.as_deref()
        });
        let removed = changes.values().filter(|v| v.is_none()).count();
        if current.len() - removed + count > OWNER_PREFERENCES
            || omitted.saturating_add(rows.len() - removed + count) > MAX_PREFERENCES
        {
            return Err("too many preferences");
        }
        if changes.is_empty() {
            return Ok(false);
        }
        rows.retain_mut(|row| {
            if row.owner == owner
                && let Some(value) = changes.remove(&row.key)
            {
                match value {
                    Some(value) => row.value = value,
                    None => return false,
                }
            }
            true
        });
        for (key, value) in changes {
            if let Some(value) = value {
                rows.push(ClientPreference {
                    owner: owner.to_owned(),
                    key,
                    value,
                });
            }
        }
        Ok(true)
    }
}

/// A conflict must stay visible for explicit repair. Repeated evidence for
/// the same edition counts once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice<T> {
    Unset,
    Preferred(T),
    Conflict,
}

pub fn choice<T: Eq>(available_preferences: impl IntoIterator<Item = T>) -> Choice<T> {
    let mut ids = available_preferences.into_iter();
    let Some(first) = ids.next() else {
        return Choice::Unset;
    };
    if ids.any(|id| id != first) {
        Choice::Conflict
    } else {
        Choice::Preferred(first)
    }
}

/// Preserve the first requested occurrence and never reset a pending selection on retry.
pub fn additions<T: Ord + Clone>(
    mut pending: BTreeSet<T>,
    selection: impl IntoIterator<Item = T>,
) -> impl Iterator<Item = T> {
    selection
        .into_iter()
        .filter(move |id| pending.insert(id.clone()))
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
