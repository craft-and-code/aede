//! Owner-private preferred editions and compatible local CUE pressings.
use super::{Catalog, EntityKind, EntityRef, UserData};
use aede_preferences::{Choice, choice};
use std::collections::BTreeSet;

/// One deterministic browse representative per authoritative local group.
/// Ambiguous imported preferences retain the default; playback still reports the conflict.
pub fn representatives(catalog: &Catalog, preferred: &[EntityRef]) -> Vec<super::Id> {
    representatives_for(
        catalog,
        preferred,
        catalog.releases.iter().map(|row| row.id),
    )
}

/// Choose among the supplied available editions, retaining complete group and CUE evidence.
pub fn representatives_for(
    catalog: &Catalog,
    preferred: &[EntityRef],
    editions: impl IntoIterator<Item = super::Id>,
) -> Vec<super::Id> {
    let preferred: BTreeSet<_> = preferred
        .iter()
        .filter(|row| row.kind == EntityKind::Release)
        .filter_map(|row| row.resolve(catalog))
        .collect();
    let mut groups = std::collections::BTreeMap::<_, Vec<_>>::new();
    let mut ids = Vec::new();
    for id in editions {
        let Some(release) = catalog.release(id) else {
            continue;
        };
        match release
            .release_group_id
            .or_else(|| catalog.cue_edition_group(release))
        {
            Some(group) => groups.entry(group).or_default().push(release.id),
            None => ids.push(release.id),
        }
    }
    for mut members in groups.into_values() {
        members.sort_unstable();
        members.dedup();
        let choices = members.iter().filter(|id| preferred.contains(id));
        if let Some(id) = match choice(choices) {
            Choice::Preferred(id) => Some(id),
            Choice::Conflict | Choice::Unset => members.first(),
        } {
            ids.push(*id);
        }
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Local editions of the same group, including compatible CUE pressings.
pub fn editions(catalog: &Catalog, anchor: &EntityRef) -> Result<Vec<EntityRef>, &'static str> {
    let release = anchor
        .resolve(catalog)
        .filter(|_| anchor.kind == EntityKind::Release)
        .and_then(|id| catalog.release(id))
        .ok_or("album unavailable")?;
    let Some(group) = release
        .release_group_id
        .or_else(|| catalog.cue_edition_group(release))
        .and_then(|id| catalog.release_group(id))
    else {
        return Ok(vec![anchor.clone()]);
    };
    let mut ids: BTreeSet<_> = group
        .release_ids
        .iter()
        .copied()
        .filter(|id| {
            catalog
                .release(*id)
                .is_some_and(|row| row.release_group_id == Some(group.id))
        })
        .collect();
    let evidence: BTreeSet<_> = ids
        .iter()
        .filter_map(|id| catalog.release(*id))
        .map(|row| (row.album_artist_id, row.key.as_str(), row.year))
        .collect();
    ids.extend(
        catalog
            .releases
            .iter()
            .filter(|candidate| {
                candidate.release_group_id.is_none()
                    && evidence.contains(&(
                        candidate.album_artist_id,
                        candidate.key.as_str(),
                        candidate.year,
                    ))
                    && catalog.cue_edition_group(candidate) == Some(group.id)
            })
            .map(|release| release.id),
    );
    Ok(ids
        .into_iter()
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
    let preferred = data
        .annotations
        .iter()
        .filter(|row| {
            row.owner == owner && row.preferred_edition && row.target.kind == EntityKind::Release
        })
        .filter_map(|row| row.target.resolve(catalog))
        .filter(|id| ids.contains(id));
    Ok(match choice(preferred) {
        Choice::Conflict => Selection::Conflict,
        Choice::Unset => Selection::Unset,
        Choice::Preferred(id) => EntityRef::of(catalog, EntityKind::Release, id)
            .map_or(Selection::Unset, Selection::Preferred),
    })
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
            row.mark_updated(now);
        }
    }
    if let Some(chosen) = chosen {
        let row = data.entry(owner, &chosen, now);
        row.preferred_edition = true;
        row.mark_updated(now);
    }
    Ok(())
}

#[cfg(test)]
#[path = "user_preferred_editions_tests.rs"]
mod tests;

/// Artwork aliases for uniquely preferred, currently available edition groups.
/// Conflicts and unrelated equal titles never redirect another edition's artwork.
pub fn cover_overrides(catalog: &Catalog, preferred: &[EntityRef]) -> Vec<(EntityRef, EntityRef)> {
    let ids: BTreeSet<_> = preferred
        .iter()
        .filter(|row| row.kind == EntityKind::Release)
        .filter_map(|row| row.resolve(catalog))
        .collect();
    let mut groups = std::collections::BTreeMap::<_, Vec<_>>::new();
    for release in &catalog.releases {
        if let Some(group) = release
            .release_group_id
            .or_else(|| catalog.cue_edition_group(release))
        {
            groups.entry(group).or_default().push(release.id);
        }
    }
    let mut aliases = Vec::new();
    for members in groups.into_values() {
        let chosen: Vec<_> = members
            .iter()
            .filter(|id| ids.contains(id))
            .copied()
            .collect();
        if chosen.len() != 1 {
            continue;
        }
        let Some(preferred) = EntityRef::of(catalog, EntityKind::Release, chosen[0]) else {
            continue;
        };
        for id in members {
            if id != chosen[0]
                && let Some(reference) = EntityRef::of(catalog, EntityKind::Release, id)
            {
                aliases.push((reference, preferred.clone()));
            }
        }
    }
    aliases
}
