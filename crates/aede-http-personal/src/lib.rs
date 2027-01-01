//! Partial HTTP updates for owner-scoped data. The application resolves
//! the resource and authorizes the operation before committing it.
#![forbid(unsafe_code)]
use serde::{Deserialize, Deserializer};
use std::collections::BTreeSet;

pub const MAX_BODY: usize = 16 * 1024;
const MAX_TAGS: usize = 100;
const MAX_TAG_BYTES: usize = 256;

/// Distinguishes an omitted field from an explicit JSON null.
#[derive(Debug, Default, PartialEq, Eq)]
pub enum Field<T> {
    #[default]
    Missing,
    Value(Option<T>),
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Field<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Option::<T>::deserialize(deserializer).map(Self::Value)
    }
}

/// Check common fields independently of the application's other patch fields.
pub fn validate_annotation(
    loved: &Field<bool>,
    rating: &Field<u8>,
    note: &Field<String>,
    tags: &Field<Vec<String>>,
) -> Result<(), &'static str> {
    if matches!(loved, Field::Value(None)) {
        return Err("loved must be true or false");
    }
    if matches!(rating, Field::Value(Some(0 | 6..))) {
        return Err("rating must be from 1 to 5, or null to remove it");
    }
    if let Field::Value(Some(note)) = note
        && note.trim().is_empty()
    {
        return Err("note must contain text, or be null to remove it");
    }
    if let Field::Value(Some(tags)) = tags {
        validate_tags(tags)?;
    }
    Ok(())
}

pub fn validate_tags(tags: &[String]) -> Result<(), &'static str> {
    if tags.len() > MAX_TAGS
        || tags
            .iter()
            .any(|tag| tag.trim().is_empty() || tag.len() > MAX_TAG_BYTES || tag.contains('\0'))
    {
        return Err(
            "tags must contain at most 100 nonempty values of at most 256 bytes without NUL",
        );
    }
    let unique: BTreeSet<_> = tags.iter().map(|tag| tag.as_str()).collect();
    if unique.len() != tags.len() {
        return Err("tags must not contain duplicates");
    }
    Ok(())
}

#[cfg(test)]
#[path = "patch_tests.rs"]
mod tests;
