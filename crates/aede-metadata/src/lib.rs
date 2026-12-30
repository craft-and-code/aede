//! Text edit limits and read-back verification, independent of file formats and storage.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

/// Text values retain their multiplicity. An empty list removes the field.
pub type Fields = BTreeMap<String, Vec<String>>;

/// A patch selects between one and 128 fields.
pub fn valid_field_count(count: usize) -> bool {
    (1..=128).contains(&count)
}

/// A field can hold up to 32 values of 16 KiB each, without embedded NULs.
pub fn valid_text_values(values: &[String]) -> bool {
    values.len() <= 32
        && values
            .iter()
            .all(|text| text.len() <= 16_384 && !text.contains('\0'))
}

/// Verify only the requested fields. A missing field confirms a clear.
pub fn first_mismatch<'a>(requested: &'a Fields, observed: &Fields) -> Option<&'a str> {
    requested.iter().find_map(|(field, values)| {
        let actual = observed.get(field).map(Vec::as_slice).unwrap_or_default();
        (actual != values.as_slice()).then_some(field.as_str())
    })
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
