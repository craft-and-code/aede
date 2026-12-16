//! Persistent collection identities and compatibility with name-keyed stores.
use super::*;
use crate::{json::Json, store::StoreError};

/// Recognize opaque random IDs and deterministic IDs assigned to legacy rows.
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

pub(super) fn name_key(name: &str) -> String {
    let key = text::normalize(name);
    if key.is_empty() {
        name.trim().to_owned()
    } else {
        key
    }
}

impl UserData {
    /// Resolve an immutable collection ID only within its owner's namespace.
    pub fn collection_by_id(&self, owner: &str, id: &str) -> Option<&Collection> {
        self.collections
            .iter()
            .find(|row| row.owner == owner && row.id == id)
    }
}

pub(super) fn validate(data: &UserData) -> Result<(), StoreError> {
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    for row in &data.collections {
        if row.expression.starts_with(crate::collections::PREFIX) {
            crate::collections::ManualCollection::decode(&row.expression)
                .map_err(|_| StoreError::Invalid("invalid manual collection"))?;
        }
        if !valid_collection_id(&row.id)
            || !ids.insert(&row.id)
            || !names.insert((&row.owner, name_key(&row.name)))
        {
            return Err(StoreError::Invalid(
                "invalid or duplicate collection identity",
            ));
        }
    }
    Ok(())
}

pub(super) fn read(root: &Json) -> Result<Vec<Collection>, StoreError> {
    use md5::{Digest, Md5};
    let mut data = UserData::default();
    for row in root
        .get("collections")
        .and_then(Json::as_arr)
        .unwrap_or(&[])
    {
        crate::store::stored_fields(
            row,
            &["created_at", "updated_at"],
            |value| value.as_u64().is_some(),
            "invalid collection date",
        )?;
        let (Some(name), Some(expression)) = (row.field_str("name"), row.field_str("query")) else {
            return Err(StoreError::Invalid("invalid collection row"));
        };
        let owner = read_owner(row)?;
        let created_at = row.field_u64("created_at").unwrap_or(0);
        let id = if row.get("id").is_some() {
            row.field_str("id")
                .ok_or(StoreError::Invalid("invalid collection identity"))?
        } else {
            if root
                .field_u32("format_version")
                .is_some_and(|version| version >= 3)
            {
                return Err(StoreError::Invalid("missing collection identity"));
            }
            // Length-delimited JSON avoids concatenation ambiguities. This is an
            // identity migration, never an authentication or integrity hash.
            let key = serde_json::to_vec(&(&owner, &name, created_at))
                .map_err(|_| StoreError::Invalid("invalid legacy collection"))?;
            format!("collection-legacy-{:x}", Md5::digest(key))
        };
        data.collections.push(Collection {
            id,
            owner,
            name,
            expression,
            favourite: match row.get("favourite") {
                None => false,
                Some(value) => value
                    .as_bool()
                    .ok_or(StoreError::Invalid("invalid collection favourite"))?,
            },
            created_at,
            updated_at: row.field_u64("updated_at").unwrap_or(0),
        });
    }
    validate(&data)?;
    Ok(data.collections)
}

pub(super) fn merge(into: &mut UserData, incoming: Vec<Collection>, report: &mut Merge) {
    if incoming.is_empty() {
        return;
    }
    let owner_name = |row: &Collection| (row.owner.clone(), name_key(&row.name));
    let ids: BTreeMap<_, _> = into
        .collections
        .iter()
        .enumerate()
        .map(|(index, row)| (row.id.as_str(), index))
        .collect();
    let mut names: BTreeMap<_, _> = into
        .collections
        .iter()
        .enumerate()
        .map(|(index, row)| (owner_name(row), index))
        .collect();
    let mut updates = BTreeMap::new();
    let mut claimed = BTreeSet::new();
    let mut by_name = Vec::new();
    for row in incoming {
        let Some(&index) = ids.get(row.id.as_str()) else {
            by_name.push(row);
            continue;
        };
        let held = &into.collections[index];
        let key = owner_name(&row);
        if held.owner != row.owner
            || held.updated_at >= row.updated_at
            || !claimed.insert(key.clone())
        {
            report.kept += 1;
            continue;
        }
        updates.insert(index, (key, row));
    }

    // A rename can take an occupied name if the current holder also moves.
    // Propagate fixed-name conflicts while retaining rename chains and swaps.
    let mut waiting = BTreeMap::new();
    let mut blocked = Vec::new();
    for (&index, (key, _)) in &updates {
        if let Some(&holder) = names.get(key).filter(|&&holder| holder != index) {
            if updates.contains_key(&holder) {
                waiting.insert(holder, index);
            } else {
                blocked.push(index);
            }
        }
    }
    while let Some(index) = blocked.pop() {
        if updates.remove(&index).is_some() {
            report.kept += 1;
            blocked.extend(waiting.remove(&index));
        }
    }
    let updated: BTreeSet<_> = updates.keys().copied().collect();
    for &index in &updated {
        names.remove(&owner_name(&into.collections[index]));
    }
    for (index, (key, row)) in updates {
        into.collections[index] = row;
        names.insert(key, index);
        report.collections += 1;
    }

    // Resolve name-only collisions after stable IDs have acquired their names.
    for mut row in by_name {
        let key = owner_name(&row);
        match names.get(&key).copied() {
            Some(i) if updated.contains(&i) || into.collections[i].updated_at >= row.updated_at => {
                report.kept += 1;
            }
            Some(i) => {
                row.id = into.collections[i].id.clone();
                into.collections[i] = row;
                report.collections += 1;
            }
            None => {
                names.insert(key, into.collections.len());
                into.collections.push(row);
                report.collections += 1;
            }
        }
    }
}

#[cfg(test)]
#[path = "user_collections_tests.rs"]
mod tests;
