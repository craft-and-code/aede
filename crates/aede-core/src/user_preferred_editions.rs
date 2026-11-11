//! Owner-private preferred editions, using explicit release-group identity only.
use super::{Catalog, EntityKind, EntityRef, UserData};
use std::collections::BTreeSet;

/// Local editions explicitly grouped with the requested release, including itself.
pub fn editions(catalog: &Catalog, anchor: &EntityRef) -> Result<Vec<EntityRef>, &'static str> {
    let release = anchor
        .resolve(catalog)
        .filter(|_| anchor.kind == EntityKind::Release)
        .and_then(|id| catalog.release(id))
        .ok_or("album unavailable")?;
    let Some(group) = release
        .release_group_id
        .and_then(|id| catalog.release_group(id))
    else {
        return Ok(vec![anchor.clone()]);
    };
    Ok(group
        .release_ids
        .iter()
        .copied()
        .filter(|id| {
            catalog
                .release(*id)
                .is_some_and(|row| row.release_group_id == Some(group.id))
        })
        .filter_map(|id| EntityRef::of(catalog, EntityKind::Release, id))
        .collect())
}

/// Current selection, including an imported conflict that the owner can repair explicitly.
#[derive(Debug, PartialEq, Eq)]
pub enum Selection {
    /// No available edition is preferred by this owner.
    Unset,
    /// Exactly one available edition is preferred.
    Preferred(EntityRef),
    /// Imported annotations prefer several available editions in the same group.
    Conflict,
}

/// Inspect the choice without hiding the controls needed to repair a conflict.
pub fn selection(
    catalog: &Catalog,
    data: &UserData,
    owner: &str,
    anchor: &EntityRef,
) -> Result<Selection, &'static str> {
    let choices = editions(catalog, anchor)?;
    let ids: BTreeSet<_> = choices
        .iter()
        .filter_map(|row| row.resolve(catalog))
        .collect();
    let preferred: BTreeSet<_> = data
        .annotations
        .iter()
        .filter(|row| {
            row.owner == owner && row.preferred_edition && row.target.kind == EntityKind::Release
        })
        .filter_map(|row| row.target.resolve(catalog))
        .filter(|id| ids.contains(id))
        .collect();
    if preferred.len() > 1 {
        return Ok(Selection::Conflict);
    }
    Ok(preferred
        .first()
        .and_then(|id| EntityRef::of(catalog, EntityKind::Release, *id))
        .map_or(Selection::Unset, Selection::Preferred))
}

/// Read one unambiguous current choice. Missing editions remain retained but cannot redirect play.
pub fn selected(
    catalog: &Catalog,
    data: &UserData,
    owner: &str,
    anchor: &EntityRef,
) -> Result<Option<EntityRef>, &'static str> {
    match selection(catalog, data, owner, anchor)? {
        Selection::Unset => Ok(None),
        Selection::Preferred(reference) => Ok(Some(reference)),
        Selection::Conflict => Err("conflicting preferred editions; choose an edition again"),
    }
}

/// Replace this owner's choice atomically in memory; callers publish under the personal-store lock.
pub fn choose(
    catalog: &Catalog,
    data: &mut UserData,
    owner: &str,
    anchor: &EntityRef,
    preferred: Option<&EntityRef>,
    now: u64,
) -> Result<(), &'static str> {
    let choices = editions(catalog, anchor)?;
    let ids: BTreeSet<_> = choices
        .iter()
        .filter_map(|row| row.resolve(catalog))
        .collect();
    let chosen = preferred
        .map(|row| {
            row.resolve(catalog)
                .filter(|id| row.kind == EntityKind::Release && ids.contains(id))
                .and_then(|id| EntityRef::of(catalog, EntityKind::Release, id))
                .ok_or("preferred edition must belong to the same release group")
        })
        .transpose()?;
    for row in &mut data.annotations {
        if row.owner == owner
            && row.preferred_edition
            && row.target.kind == EntityKind::Release
            && row
                .target
                .resolve(catalog)
                .is_some_and(|id| ids.contains(&id))
        {
            row.preferred_edition = false;
            row.updated_at = now;
        }
    }
    if let Some(chosen) = chosen {
        let row = data.entry(owner, &chosen, now);
        row.preferred_edition = true;
        row.updated_at = now;
    }
    Ok(())
}

#[cfg(test)]
#[path = "user_preferred_editions_tests.rs"]
mod tests;
