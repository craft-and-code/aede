//! Bounded client preferences, private to an immutable account owner.
use super::UserData;
use crate::{json::Json, store::StoreError};
pub use aede_preferences::ClientPreference;

fn valid_json(value: &str) -> bool {
    crate::json::parse(value).is_ok()
}

/// Validate storage bounds independently of any HTTP/frontend schema.
pub fn valid_preference(key: &str, value: &str) -> bool {
    aede_preferences::valid_preference(key, value, valid_json)
}

pub(super) fn validate(rows: &[ClientPreference]) -> Result<(), StoreError> {
    aede_preferences::validate(rows, valid_json).map_err(StoreError::Invalid)
}

pub(super) fn write(data: &UserData, root: &mut Json) {
    if data.client_preferences.is_empty() {
        return;
    }
    root.set(
        "client_preferences",
        Json::Arr(
            data.client_preferences
                .iter()
                .map(|entry| {
                    let mut row = Json::obj();
                    row.set("owner", entry.owner.as_str().into());
                    row.set("key", entry.key.as_str().into());
                    row.set("value", entry.value.as_str().into());
                    row
                })
                .collect(),
        ),
    );
}
pub(super) fn read(root: &Json) -> Result<Vec<ClientPreference>, StoreError> {
    let Some(table) = root.get("client_preferences") else {
        return Ok(vec![]);
    };
    let rows = table
        .as_arr()
        .ok_or(StoreError::Invalid("client preferences must be an array"))?;
    if rows.len() > aede_preferences::MAX_PREFERENCES {
        return Err(StoreError::Invalid("too many client preferences"));
    }
    let rows = rows
        .iter()
        .map(|row| {
            let owner = row
                .field_str("owner")
                .ok_or(StoreError::Invalid("missing preference owner"))?;
            let key = row
                .field_str("key")
                .ok_or(StoreError::Invalid("missing preference key"))?;
            let value = row
                .field_str("value")
                .ok_or(StoreError::Invalid("missing preference value"))?;
            Ok(ClientPreference { owner, key, value })
        })
        .collect::<Result<Vec<_>, StoreError>>()?;
    validate(&rows)?;
    Ok(rows)
}
#[cfg(test)]
#[path = "user_preferences_tests.rs"]
mod tests;
