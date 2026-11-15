//! Optional compatible storage with exact generations encoded as text.
use super::*;
use crate::{json::Json, store::StoreError};
pub(crate) fn validate(store: &Store) -> Result<(), StoreError> {
    let rows = &store.entries;
    let bad = || StoreError::Invalid("invalid listen-later data");
    let mut owners = BTreeMap::<&str, usize>::new();
    let mut keys = BTreeSet::new();
    let mut tracks = 0usize;
    if rows.len() > MAX_ENTRIES {
        return Err(bad());
    }
    for row in rows {
        *owners.entry(&row.owner).or_default() += 1;
        if row.owner.is_empty()
            || row.owner.len() > 256
            || owners[row.owner.as_str()] > OWNER_ENTRIES
            || !row.generation.parse::<u64>().is_ok_and(|n| n > 0)
            || row.added_at > (1u64 << 53) - 1
            || !keys.insert((&row.owner, &row.reference))
            || !matches!(
                reference(&row.reference).map(|r| r.kind),
                Ok(EntityKind::Track | EntityKind::Release)
            )
            || row.tracks.is_empty()
            || row.tracks.len() > MAX_ENTRY_TRACKS
        {
            return Err(bad());
        }
        let mut refs = BTreeSet::new();
        for track in &row.tracks {
            tracks += 1;
            if !matches!(
                reference(&track.reference).map(|r| r.kind),
                Ok(EntityKind::Track)
            ) || !refs.insert(&track.reference)
                || track.revision.len() > 256
                || track.revision.is_empty()
                || track.spans.len() > MAX_SPANS
                || track.end_us.is_some_and(|end| end == 0 || end > MAX_US)
                || track.spans.iter().enumerate().any(|(i, span)| {
                    span[0] >= span[1]
                        || span[1] > MAX_US
                        || i > 0 && track.spans[i - 1][1] >= span[0]
                })
            {
                return Err(bad());
            }
        }
    }
    if tracks > MAX_TRACKS || store.completed.len() > MAX_COMPLETIONS {
        return Err(bad());
    }
    let mut proofs = BTreeSet::new();
    for proof in &store.completed {
        if proof.owner.is_empty()
            || proof.owner.len() > 256
            || proof.revision.is_empty()
            || proof.revision.len() > 256
            || proof.at > (1u64 << 53) - 1
            || !matches!(
                reference(&proof.reference).map(|r| r.kind),
                Ok(EntityKind::Track)
            )
            || !proofs.insert((&proof.owner, &proof.reference))
        {
            return Err(bad());
        }
    }
    Ok(())
}
pub(crate) fn read(root: &Json) -> Result<Store, StoreError> {
    let Some(value) = root.get("listen_later") else {
        return Ok(Store::default());
    };
    let store: Store = if value.as_arr().is_some() {
        Store {
            entries: serde_json::from_str(&value.to_string_compact())
                .map_err(|_| StoreError::Invalid("invalid listen-later table"))?,
            completed: Vec::new(),
        }
    } else {
        serde_json::from_str(&value.to_string_compact())
            .map_err(|_| StoreError::Invalid("invalid listen-later table"))?
    };
    validate(&store)?;
    Ok(store)
}
pub(crate) fn write(data: &UserData, root: &mut Json) {
    if data.listen_later.is_empty() && data.listen_later.completed.is_empty() {
        return;
    }
    // This table contains bounded plain strings and integers, without arbitrary floats or map keys.
    let rows = data
        .listen_later
        .iter()
        .map(|entry| {
            let mut row = Json::obj();
            row.set("owner", entry.owner.as_str().into());
            row.set("reference", entry.reference.as_str().into());
            row.set("generation", entry.generation.as_str().into());
            row.set("added_at", entry.added_at.into());
            let tracks = entry
                .tracks
                .iter()
                .map(|track| {
                    let mut row = Json::obj();
                    row.set("reference", track.reference.as_str().into());
                    row.set("revision", track.revision.as_str().into());
                    row.set("limited", Json::Bool(track.limited));
                    row.set("end_us", track.end_us.map_or(Json::Null, Json::from));
                    row.set(
                        "spans",
                        Json::Arr(
                            track
                                .spans
                                .iter()
                                .map(|span| Json::Arr(vec![span[0].into(), span[1].into()]))
                                .collect(),
                        ),
                    );
                    row
                })
                .collect();
            row.set("tracks", Json::Arr(tracks));
            row
        })
        .collect();
    let proofs = data
        .listen_later
        .completed
        .iter()
        .map(|proof| {
            let mut row = Json::obj();
            row.set("owner", proof.owner.as_str().into());
            row.set("reference", proof.reference.as_str().into());
            row.set("revision", proof.revision.as_str().into());
            row.set("at", proof.at.into());
            row
        })
        .collect();
    let mut store = Json::obj();
    store.set("entries", Json::Arr(rows));
    store.set("completed", Json::Arr(proofs));
    root.set("listen_later", store);
}
