//! Portable personal snapshots, without installation data or other account owners.
use crate::{json::Json, physical::assets, store::StoreError, user::UserData};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

const OWNER: &str = "backup";
/// Maximum serialized personal document, including original photographs.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;

/// One complete personal snapshot. Credentials and parental policy cannot be represented.
pub struct Archive {
    /// Personal records use one inert portable owner, never an import destination.
    personal: UserData,
    /// Original images referred to by this snapshot's physical items only.
    photos: Vec<assets::Asset>,
    /// Capture instant in Unix seconds.
    made_at: u64,
}
impl Archive {
    /// Read the validated portable personal records.
    pub fn personal(&self) -> &UserData {
        &self.personal
    }
    /// Number of validated original photographs in the snapshot.
    pub fn photo_count(&self) -> usize {
        self.photos.len()
    }
    /// Capture instant in Unix seconds.
    pub fn made_at(&self) -> u64 {
        self.made_at
    }
}

// Exhaustive destructuring forces every future personal table to choose an ownership rule.
fn select(data: &mut UserData, keep: &dyn Fn(&str) -> bool, replacement: Option<&str>) {
    let UserData {
        physical_items,
        listen_later,
        client_preferences,
        annotations,
        relation_annotations,
        plays,
        counts,
        native_buckets,
        native_coverage,
        external_listens,
        radio_history,
        podcast_history,
        video_history,
        external_totals,
        collections,
        playlists,
        scrobbles,
        playback_states,
        client_queues,
        set_aside,
        same_artist,
        disc_names,
        track_identities,
        relinks,
    } = data;
    macro_rules! rows {
        ($($rows:expr),+ $(,)?) => {$({
            $rows.retain(|row| keep(&row.owner));
            if let Some(owner) = replacement {
                for row in $rows.iter_mut() { row.owner = owner.into(); }
            }
        })+};
    }
    rows!(
        physical_items,
        client_preferences,
        annotations,
        relation_annotations,
        plays,
        counts,
        native_buckets,
        native_coverage,
        external_listens,
        radio_history,
        podcast_history,
        video_history,
        external_totals,
        collections,
        playlists,
        scrobbles,
        playback_states,
        client_queues,
        set_aside,
        listen_later.entries,
        listen_later.completed
    );
    relinks.retain(|row| keep(&row.owner));
    if let Some(owner) = replacement {
        for row in relinks {
            // Undo records retain the same owner boundary as their live records.
            select(&mut row.before, &|found| found == row.owner, replacement);
            row.owner = owner.into();
        }
    }
    // Shared filing/relocation evidence is not owned by the account being exported.
    same_artist.clear();
    disc_names.clear();
    track_identities.clear();
}

/// Keep only the chosen owner's records, without exporting shared installation state.
pub fn for_owner(data: &UserData, owner: &str) -> UserData {
    let mut selected = data.clone();
    select(&mut selected, &|found| found == owner, None);
    for row in &mut selected.relinks {
        select(&mut row.before, &|found| found == owner, None);
    }
    selected
}

/// Capture the current personal store and only the current owner's original photographs.
pub fn capture(data: &Path, owner: &str) -> Result<Archive, StoreError> {
    let retained = crate::user::load(&crate::user::user_path(data))?.unwrap_or_default();
    let mut personal = for_owner(&retained, owner);
    let mut photos = assets::capture_with_budget(data, &personal.physical_items, MAX_BYTES / 2)?
        .unwrap_or_default();
    select(&mut personal, &|_| true, Some(OWNER));
    for photo in &mut photos {
        photo.owner = OWNER.into();
    }
    Ok(Archive {
        personal,
        photos,
        made_at: crate::clock::now_seconds(),
    })
}

/// Encode the canonical user document; future user fields retain their own format rules.
pub fn to_json(archive: &Archive) -> Json {
    let mut value = Json::obj();
    value.set("format", "aede-account-backup".into());
    value.set("version", 1_u32.into());
    value.set("made_at", archive.made_at.into());
    value.set("personal", crate::user::to_json(&archive.personal));
    value.set(
        "photos",
        crate::physical::value_json(serde_json::json!(archive.photos)),
    );
    value
}

fn invalid() -> StoreError {
    StoreError::Invalid("invalid personal account backup")
}

fn check_restore_rows(document: &Json, personal: &UserData) -> Result<(), StoreError> {
    // The ordinary store reader tolerates some empty legacy records. A complete
    // account replacement must account for every supplied row.
    for (field, retained) in [
        ("set_aside", personal.set_aside.len()),
        ("relation_annotations", personal.relation_annotations.len()),
        ("relinks", personal.relinks.len()),
        ("same_artist", 0),
        ("disc_names", 0),
        ("track_identities", 0),
    ] {
        if document
            .get(field)
            .is_some_and(|rows| rows.as_arr().is_none_or(|rows| rows.len() != retained))
        {
            return Err(invalid());
        }
    }
    Ok(())
}

// IDs must remain unique across owners. Derive a stable replacement for a
// collision so restoring the same document again keeps the recipient's links.
fn replacement_ids<'a>(
    retained: impl Iterator<Item = &'a str>,
    incoming: impl Iterator<Item = &'a str>,
    owner: &str,
    prefix: &str,
) -> Result<BTreeMap<String, String>, StoreError> {
    use md5::{Digest, Md5};

    let retained: BTreeSet<_> = retained.collect();
    let incoming: Vec<_> = incoming.collect();
    let mut reserved: BTreeSet<String> = retained
        .iter()
        .chain(&incoming)
        .map(|&id| id.to_owned())
        .collect();
    let mut replacements = BTreeMap::new();
    for id in incoming.into_iter().filter(|id| retained.contains(id)) {
        let key = serde_json::to_vec(&(owner, id)).map_err(|_| invalid())?;
        // These are identifiers, independent of the authentication mechanism.
        let replacement = (0..=reserved.len())
            .find_map(|attempt| {
                let digest = Md5::new()
                    .chain_update(b"aede:account-restore-id\0")
                    .chain_update(&key)
                    .chain_update((attempt as u64).to_be_bytes());
                let left = digest.clone().chain_update([0]).finalize();
                let right = digest.chain_update([1]).finalize();
                let candidate = format!("{prefix}{left:x}{right:x}");
                reserved.insert(candidate.clone()).then_some(candidate)
            })
            .ok_or_else(invalid)?;
        replacements.insert(id.to_owned(), replacement);
    }
    Ok(replacements)
}

/// Validate one personal archive; full installation archives and foreign owners are refused.
pub fn from_json(value: &Json) -> Result<Archive, StoreError> {
    let Json::Obj(fields) = value else {
        return Err(invalid());
    };
    if fields.len() != 5
        || value.field_str("format").as_deref() != Some("aede-account-backup")
        || value.field_u32("version") != Some(1)
    {
        return Err(invalid());
    }
    let document = value.get("personal").ok_or_else(invalid)?;
    let personal = crate::user::from_json(document)?;
    check_restore_rows(document, &personal)?;
    if let Some(history) = document.get("relinks") {
        for (row, relink) in history
            .as_arr()
            .ok_or_else(invalid)?
            .iter()
            .zip(&personal.relinks)
        {
            check_restore_rows(row.get("before").ok_or_else(invalid)?, &relink.before)?;
        }
    }
    let filtered = for_owner(&personal, OWNER);
    if crate::user::to_json(&filtered) != crate::user::to_json(&personal) {
        return Err(invalid());
    }
    let photos: Vec<assets::Asset> =
        serde_json::from_str(&value.get("photos").ok_or_else(invalid)?.to_string_compact())
            .map_err(|_| invalid())?;
    assets::validate_archive(&photos)?;
    let wanted: Vec<_> = personal
        .physical_items
        .iter()
        .flat_map(|item| item.photos.iter().map(move |photo| (&item.id, photo)))
        .collect();
    if wanted.len() != photos.len()
        || photos
            .iter()
            .any(|asset| asset.owner != OWNER || !wanted.contains(&(&asset.item, &asset.photo)))
    {
        return Err(invalid());
    }
    Ok(Archive {
        personal,
        photos,
        made_at: value.field_u64("made_at").ok_or_else(invalid)?,
    })
}

/// Prepare a replacement of exactly one authenticated owner, preserving all other owners and
/// shared state. No owner stored in the archive can select the destination.
pub fn prepare(
    current: &UserData,
    archive: Archive,
    owner: &str,
    data: &Path,
) -> Result<(UserData, Vec<assets::Asset>), StoreError> {
    let mut restored = current.clone();
    let shared_filing = restored.same_artist.clone();
    let shared_names = restored.disc_names.clone();
    let shared_identities = restored.track_identities.clone();
    select(&mut restored, &|found| found != owner, None);
    restored.same_artist = shared_filing;
    restored.disc_names = shared_names;
    restored.track_identities = shared_identities;
    let mut incoming = archive.personal;
    select(&mut incoming, &|found| found == OWNER, Some(owner));
    let collection_ids = replacement_ids(
        restored.collections.iter().map(|row| row.id.as_str()),
        incoming.collections.iter().map(|row| row.id.as_str()),
        owner,
        "collection-",
    )?;
    for row in &mut incoming.collections {
        if let Some(id) = collection_ids.get(&row.id) {
            row.id = id.clone();
        }
    }
    let playlist_ids = replacement_ids(
        restored.playlists.iter().map(|row| row.id.as_str()),
        incoming.playlists.iter().map(|row| row.id.as_str()),
        owner,
        "playlist-",
    )?;
    for playlist in incoming.playlists.iter_mut().chain(
        incoming
            .relinks
            .iter_mut()
            .flat_map(|row| &mut row.before.playlists),
    ) {
        if let Some(id) = playlist_ids.get(&playlist.id) {
            playlist.id = id.clone();
        }
    }
    // A reattachment ID is local to the original installation. Keep the
    // imported origin evidence and assign a fresh local ID only on collision.
    let retained_ids: BTreeSet<_> = restored.relinks.iter().map(|row| row.id).collect();
    let mut next = retained_ids
        .iter()
        .copied()
        .chain(incoming.relinks.iter().map(|row| row.id))
        .max()
        .unwrap_or(0);
    for row in &mut incoming.relinks {
        if retained_ids.contains(&row.id) {
            next = next.checked_add(1).ok_or_else(invalid)?;
            row.id = next;
        }
    }
    let UserData {
        physical_items,
        listen_later,
        client_preferences,
        annotations,
        relation_annotations,
        plays,
        counts,
        native_buckets,
        native_coverage,
        external_listens,
        radio_history,
        podcast_history,
        video_history,
        external_totals,
        collections,
        playlists,
        scrobbles,
        playback_states,
        client_queues,
        set_aside,
        same_artist: _,
        disc_names: _,
        track_identities: _,
        relinks,
    } = incoming;
    macro_rules! append {
        ($($field:ident),+ $(,)?) => {$(restored.$field.extend($field);)+};
    }
    append!(
        physical_items,
        client_preferences,
        annotations,
        relation_annotations,
        plays,
        counts,
        native_buckets,
        native_coverage,
        external_listens,
        radio_history,
        podcast_history,
        video_history,
        external_totals,
        collections,
        playlists,
        scrobbles,
        playback_states,
        client_queues,
        set_aside,
        relinks
    );
    restored.listen_later.entries.extend(listen_later.entries);
    restored
        .listen_later
        .completed
        .extend(listen_later.completed);
    // Validate total installation quotas and duplicates before publishing any photo or record.
    let restored = crate::user::from_json(&crate::user::to_json(&restored))?;
    let mut photos = archive.photos;
    for photo in &mut photos {
        photo.owner = owner.into();
    }
    assets::preflight(data, &photos)?;
    Ok((restored, photos))
}

/// Stage the validated personal replacement before writing its photo originals.
/// The caller retains the writer lock and publishes only after all originals are present.
pub fn stage_replacement(
    data: &Path,
    prepared: &UserData,
) -> Result<crate::copy::TemporaryOutput, StoreError> {
    crate::user::stage(prepared, &crate::user::user_path(data))
}

#[cfg(test)]
#[path = "account_backup_tests.rs"]
mod tests;
