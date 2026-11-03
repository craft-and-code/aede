//! Durable native-duration evidence; legacy counters never acquire invented coverage.
use super::{Play, PlayCount};
use crate::{json::Json, store::StoreError};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn retire_imported(
    data: &mut super::UserData,
    tracks: &BTreeSet<(super::UserRef, super::EntityRef)>,
) {
    let indices: Vec<_> = {
        let index: BTreeMap<_, _> = data
            .counts
            .iter()
            .enumerate()
            .map(|(at, row)| ((row.owner.as_str(), &row.track), at))
            .collect();
        tracks
            .iter()
            .filter_map(|(owner, track)| index.get(&(owner.as_str(), track)).copied())
            .collect()
    };
    for index in indices {
        data.counts[index].native_count = None;
    }
}

pub(super) fn record(counter: &mut PlayCount, play: &Play) {
    counter.native_ms = counter
        .native_ms
        .unwrap_or(0)
        .checked_add(play.ms_played)
        .filter(|value| *value < (1u64 << 53));
    counter.native_count = counter.native_count.and_then(|value| value.checked_add(1));
    if counter.native_ms.is_none() {
        counter.native_count = None;
    }
}

pub(super) fn undo(counter: &mut PlayCount, play: &Play) {
    counter.native_ms = counter
        .native_ms
        .and_then(|value| value.checked_sub(play.ms_played));
    counter.native_count = counter.native_count.and_then(|value| value.checked_sub(1));
    if counter.native_ms.is_none() {
        counter.native_count = None;
    }
}

pub(super) fn merge(existing: &mut PlayCount, incoming: &PlayCount) {
    // Independent backups can overlap. Max is a lower bound; a changed snapshot
    // cannot prove that every native visit in their union was measured.
    if existing.count != incoming.count
        || existing.native_count != incoming.native_count
        || existing.native_ms != incoming.native_ms
    {
        existing.native_count = None;
    }
    existing.native_ms = existing.native_ms.max(incoming.native_ms);
}

pub(super) fn write(counter: &PlayCount, row: &mut Json) {
    if let Some(value) = counter.native_ms {
        row.set("native_ms", value.into());
    }
    if let Some(value) = counter.native_count {
        row.set("native_count", value.into());
    }
}

pub(super) fn read(row: &Json) -> Result<(Option<u64>, Option<u32>), StoreError> {
    let optional = |key| match row.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or(StoreError::Invalid("invalid native listening total")),
    };
    let ms = optional("native_ms")?;
    let count = optional("native_count")?
        .map(|value| {
            u32::try_from(value).map_err(|_| StoreError::Invalid("invalid native listening count"))
        })
        .transpose()?;
    Ok((ms, count))
}

pub(super) fn valid(counter: &PlayCount) -> bool {
    counter.native_ms.is_none_or(|ms| ms < (1u64 << 53))
        && counter.native_count.is_none_or(|count| {
            count <= counter.count
                && counter.completed_count <= count
                && counter.native_ms.is_some_and(|ms| count > 0 || ms == 0)
        })
}

#[cfg(test)]
#[path = "user_listening_totals_tests.rs"]
mod tests;
