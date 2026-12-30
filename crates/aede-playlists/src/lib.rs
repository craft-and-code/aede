//! Ordered private selections. The host resolves references and checks ownership.
#![forbid(unsafe_code)]

use std::collections::BTreeSet;

pub const MAX_PER_OWNER: usize = 128;
pub const MAX_ENTRIES: usize = 2000;

/// Names and comments are bounded in UTF-8 bytes, including any whitespace.
pub fn validate(name: &str, comment: Option<&str>, count: usize) -> Result<(), &'static str> {
    if name.trim().is_empty() || name.len() > 256 || name.contains('\0') {
        return Err("A list name needs 1 to 256 bytes without NUL");
    }
    if comment.is_some_and(|text| text.len() > 2048 || text.contains('\0')) {
        return Err("A list comment allows up to 2048 bytes without NUL");
    }
    if count > MAX_ENTRIES {
        return Err("A list allows up to 2000 entries including repetitions");
    }
    Ok(())
}

/// Absent fields are retained. An empty comment clears it. An explicit empty
/// selection replaces every entry. Only the host knows which references are valid.
#[derive(Default)]
pub struct Update<'a, T> {
    pub name: Option<&'a str>,
    pub comment: Option<&'a str>,
    pub entries: Option<Vec<T>>,
}

impl<T> Update<'_, T> {
    pub fn apply(
        self,
        name: &mut String,
        comment: &mut Option<String>,
        entries: &mut Vec<T>,
    ) -> Result<(), &'static str> {
        validate(
            self.name.unwrap_or(name),
            self.comment.or(comment.as_deref()),
            self.entries.as_ref().unwrap_or(entries).len(),
        )?;
        if let Some(value) = self.name {
            *name = value.to_owned();
        }
        if let Some(value) = self.comment {
            *comment = (!value.is_empty()).then(|| value.to_owned());
        }
        if let Some(value) = self.entries {
            *entries = value;
        }
        Ok(())
    }
}

/// Positions are zero-based in the original sequence. Equal entries are distinct.
pub fn without<T: Clone>(entries: &[T], positions: &[usize]) -> Result<Vec<T>, &'static str> {
    try_without(
        entries,
        positions.iter().copied().map(Ok),
        std::convert::identity,
    )
}

/// Check each parsed position before asking the caller for the next one.
/// A later parse error must not mask an earlier duplicate or invalid index.
pub fn try_without<T: Clone, E>(
    entries: &[T],
    positions: impl IntoIterator<Item = Result<usize, E>>,
    invalid: impl FnOnce(&'static str) -> E,
) -> Result<Vec<T>, E> {
    let mut removed = BTreeSet::new();
    for position in positions {
        let position = position?;
        if position >= entries.len() || !removed.insert(position) {
            return Err(invalid("invalid or duplicate playlist removal index"));
        }
    }
    Ok(entries
        .iter()
        .enumerate()
        .filter(|(index, _)| !removed.contains(index))
        .map(|(_, item)| item.clone())
        .collect())
}

/// Insert a complete block before a zero-based index, or append at len.
pub fn insert<T>(entries: &mut Vec<T>, at: usize, block: Vec<T>) -> Result<(), &'static str> {
    if at > entries.len() {
        return Err("Insertion position is outside the list");
    }
    if entries.len().saturating_add(block.len()) > MAX_ENTRIES {
        return Err("A list allows up to 2000 entries including repetitions");
    }
    entries.splice(at..at, block);
    Ok(())
}

/// Both positions are zero-based. The destination is the final index.
pub fn move_entry<T>(entries: &mut [T], from: usize, to: usize) -> Result<(), &'static str> {
    if from >= entries.len() || to >= entries.len() {
        return Err("Move position is outside the list");
    }
    if from < to {
        entries[from..=to].rotate_left(1);
    } else if from > to {
        entries[to..=from].rotate_right(1);
    }
    Ok(())
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
