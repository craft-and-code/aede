//! Edits to the personal fields shared by music and book catalogues.
//!
//! The application resolves the owner and target, then lends just these fields
//! to the edit. Identity, persistence and unrelated preferences stay with it.
#![forbid(unsafe_code)]

use std::collections::BTreeSet;

/// A single change. Clearing is always explicit.
pub enum Edit<'a> {
    /// Set or unset a direct favourite.
    Favourite(bool),
    /// Assign one to five stars, or remove a rating.
    Rating(Option<u8>),
    /// Replace or append nonblank text, preserving the original whitespace.
    Note { text: String, append: bool },
    /// Remove only the note.
    ClearNote,
    /// Add or remove specific labels using their stored spelling.
    Tags { labels: &'a [String], remove: bool },
    /// Remove every personal tag.
    ClearTags,
}

/// Borrow just the four editable fields, preserving host-specific record layouts.
pub struct Fields<'a> {
    pub loved: &'a mut bool,
    pub rating: &'a mut Option<u8>,
    pub note: &'a mut Option<String>,
    pub tags: &'a mut BTreeSet<String>,
}

/// Actual changes, for deciding whether to save and for reporting individual labels.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub changed: bool,
    pub labels: Vec<String>,
}

impl Fields<'_> {
    /// Invalid input leaves every field unchanged. Repeating an assignment is a no-op.
    pub fn apply(self, edit: Edit<'_>) -> Result<Change, &'static str> {
        let mut labels = Vec::new();
        let changed = match edit {
            Edit::Favourite(wanted) => replace(self.loved, wanted),
            Edit::Rating(Some(0 | 6..)) => return Err("a rating must be between 1 and 5 stars"),
            Edit::Rating(stars) => replace(self.rating, stars),
            Edit::ClearNote => NoteEdit::Clear.apply(self.note)?,
            Edit::Note { text, append } => NoteEdit::Write { text, append }.apply(self.note)?,
            Edit::Tags {
                labels: requested,
                remove,
            } => {
                labels = TagEdit::Change {
                    labels: requested,
                    remove,
                }
                .apply(self.tags)?;
                !labels.is_empty()
            }
            Edit::ClearTags => {
                labels = TagEdit::Clear.apply(self.tags)?;
                !labels.is_empty()
            }
        };
        Ok(Change { changed, labels })
    }
}

/// A note can belong to a passage without any rating or favourite fields.
pub enum NoteEdit {
    Write { text: String, append: bool },
    Clear,
}

impl NoteEdit {
    /// Returns whether the stored text changed. Blank writes are always errors.
    pub fn apply(self, note: &mut Option<String>) -> Result<bool, &'static str> {
        let Self::Write { text, append } = self else {
            return Ok(note.take().is_some());
        };
        if text.trim().is_empty() {
            return Err(
                "a note with nothing written in it is not a note: pass real text, or --remove to take one away",
            );
        }
        let value = match (append, note.as_deref()) {
            (true, Some(existing)) if !existing.trim().is_empty() => {
                format!("{existing}\n\n{text}")
            }
            _ => text,
        };
        Ok(replace(note, Some(value)))
    }
}

/// A label edit independent of the kind of resource being annotated.
pub enum TagEdit<'a> {
    Change { labels: &'a [String], remove: bool },
    Clear,
}

impl TagEdit<'_> {
    /// Validate the whole batch first, then report only the labels that changed.
    pub fn apply(self, tags: &mut BTreeSet<String>) -> Result<Vec<String>, &'static str> {
        let Self::Change { labels, remove } = self else {
            return Ok(std::mem::take(tags).into_iter().collect());
        };
        if labels.is_empty() || labels.iter().any(|label| label.trim().is_empty()) {
            return Err("give a nonblank tag");
        }
        let mut changes = Vec::new();
        for label in labels {
            let label = label.trim();
            let changed = if remove {
                tags.remove(label)
            } else {
                tags.insert(label.to_owned())
            };
            if changed {
                changes.push(label.to_owned());
            }
        }
        Ok(changes)
    }
}

fn replace<T: PartialEq>(current: &mut T, value: T) -> bool {
    if *current == value {
        return false;
    }
    *current = value;
    true
}

/// Read comma-separated CLI labels, retaining spaces inside a label.
pub fn labels_of(words: &[String]) -> Vec<String> {
    words
        .join(" ")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Whether the shared fields can be discarded after an edit.
pub fn is_empty(
    loved: bool,
    rating: Option<u8>,
    note: Option<&str>,
    tags: &BTreeSet<String>,
) -> bool {
    !loved
        && rating.is_none()
        && note.is_none_or(|value| value.trim().is_empty())
        && tags.is_empty()
}

/// Preserve timestamp ordering even after the clock moves backwards.
pub fn updated_at(created: u64, previous: u64, now: u64) -> u64 {
    previous.max(created).max(now)
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
