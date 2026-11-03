//! Account-private, client-declared radio/podcast listening, separate from verified library playback.
use super::{Merge, UserData};
use crate::store::StoreError;
use std::collections::{BTreeMap, BTreeSet};

#[path = "user_external_codec.rs"]
mod codec;
pub(super) use codec::{read, write};

/// A cumulative client session. Its identity is immutable and expires for admission after one day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalListen {
    /// Immutable account owner.
    pub owner: String,
    /// Radio or podcast; never a library track.
    pub kind: String,
    /// Opaque client retry token scoped to this owner.
    pub event_id: String,
    /// Station identity or stable podcast-feed key.
    pub key: String,
    /// Client-supplied display label, without active markup.
    pub title: String,
    /// Original client session start in Unix seconds.
    pub started_at: u64,
    /// Last server reception in Unix seconds.
    pub updated_at: u64,
    /// Monotone cumulative playing time reported for this session.
    pub duration_ms: u64,
}
/// Durable totals survive expiry of the bounded retry journal; durations remain client declarations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalTotal {
    /// Immutable account owner.
    pub owner: String,
    /// Radio or podcast.
    pub kind: String,
    /// Stable station/feed identity within this kind.
    pub key: String,
    /// Latest accepted display label.
    pub title: String,
    /// Cumulative client-declared playing time in milliseconds.
    pub duration_ms: u64,
    /// Sessions with positive reported time.
    pub listens: u64,
    /// First accepted positive measurement, in Unix seconds.
    pub first_at: u64,
    /// Last accepted positive measurement, in Unix seconds.
    pub last_at: u64,
}
const DAY: u64 = 86_400;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
fn invalid() -> StoreError {
    StoreError::Invalid("invalid external listening evidence")
}
fn text(value: &str, limit: usize) -> bool {
    !value.trim().is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}
fn identity(owner: &str, kind: &str, key: &str, title: &str) -> bool {
    text(owner, 256) && matches!(kind, "radio" | "podcast") && text(key, 256) && text(title, 512)
}
pub(super) fn validate(data: &UserData) -> Result<(), StoreError> {
    if data.external_listens.len() > 32_768 || data.external_totals.len() > 16_384 {
        return Err(invalid());
    }
    let mut sessions = BTreeSet::new();
    let mut totals = BTreeSet::new();
    let mut owner_sessions = BTreeMap::new();
    let mut owner_totals = BTreeMap::new();
    for row in &data.external_listens {
        let count = owner_sessions.entry(row.owner.as_str()).or_insert(0_usize);
        *count += 1;
        if *count > 4096 {
            return Err(invalid());
        }
        if !identity(&row.owner, &row.kind, &row.key, &row.title)
            || !text(&row.event_id, 128)
            || row.duration_ms > DAY * 1000
            || row.updated_at > MAX_SAFE_INTEGER
            || row.started_at > row.updated_at.saturating_add(300)
            || !sessions.insert((&row.owner, &row.event_id))
        {
            return Err(invalid());
        }
    }
    for row in &data.external_totals {
        let count = owner_totals.entry(row.owner.as_str()).or_insert(0_usize);
        *count += 1;
        if *count > 2048 {
            return Err(invalid());
        }
        if !identity(&row.owner, &row.kind, &row.key, &row.title)
            || row.duration_ms > MAX_SAFE_INTEGER
            || row.listens > MAX_SAFE_INTEGER
            || row.first_at > row.last_at
            || row.last_at > MAX_SAFE_INTEGER
            || !totals.insert((&row.owner, &row.kind, &row.key))
        {
            return Err(invalid());
        }
    }
    Ok(())
}
/// Admit monotone cumulative evidence once. Delayed/repeated responses cannot add the same time twice.
/// Retired session IDs can be forgotten because their original start is no longer admissible.
pub fn record(
    data: &mut UserData,
    mut incoming: ExternalListen,
    now: u64,
) -> Result<(), StoreError> {
    validate(data)?;
    incoming.updated_at = now;
    if !identity(
        &incoming.owner,
        &incoming.kind,
        &incoming.key,
        &incoming.title,
    ) || !text(&incoming.event_id, 128)
        || incoming.duration_ms > DAY * 1000
        || incoming.started_at > now.saturating_add(300)
        || now.saturating_sub(incoming.started_at) > DAY
        || now > MAX_SAFE_INTEGER
    {
        return Err(invalid());
    }
    let existing = data
        .external_listens
        .iter()
        .find(|row| row.owner == incoming.owner && row.event_id == incoming.event_id);
    if existing.is_some_and(|row| {
        row.kind != incoming.kind
            || row.key != incoming.key
            || row.started_at != incoming.started_at
    }) {
        return Err(invalid());
    }
    let previous = existing.map_or(0, |row| row.duration_ms);
    if incoming.duration_ms <= previous {
        return Ok(());
    }
    let delta = incoming.duration_ms - previous;
    let total_at = data.external_totals.iter().position(|row| {
        row.owner == incoming.owner && row.kind == incoming.kind && row.key == incoming.key
    });
    let mut total = total_at
        .map(|at| data.external_totals[at].clone())
        .unwrap_or_else(|| ExternalTotal {
            owner: incoming.owner.clone(),
            kind: incoming.kind.clone(),
            key: incoming.key.clone(),
            title: incoming.title.clone(),
            duration_ms: 0,
            listens: 0,
            first_at: now,
            last_at: now,
        });
    total.duration_ms = total
        .duration_ms
        .checked_add(delta)
        .filter(|n| *n <= MAX_SAFE_INTEGER)
        .ok_or_else(invalid)?;
    total.listens = total
        .listens
        .checked_add(u64::from(previous == 0))
        .filter(|n| *n <= MAX_SAFE_INTEGER)
        .ok_or_else(invalid)?;
    total.last_at = now.max(total.last_at);
    total.title.clone_from(&incoming.title);
    let mut sessions: Vec<_> = data
        .external_listens
        .iter()
        .filter(|row| {
            (row.owner != incoming.owner || now.saturating_sub(row.started_at) <= DAY)
                && !(row.owner == incoming.owner && row.event_id == incoming.event_id)
        })
        .cloned()
        .collect();
    if sessions
        .iter()
        .filter(|row| row.owner == incoming.owner)
        .count()
        >= 4096
        || sessions.len() >= 32_768
        || total_at.is_none()
            && (data
                .external_totals
                .iter()
                .filter(|row| row.owner == incoming.owner)
                .count()
                >= 2048
                || data.external_totals.len() >= 16_384)
    {
        return Err(StoreError::Invalid(
            "external listening storage limit reached",
        ));
    }
    sessions.push(incoming);
    data.external_listens = sessions;
    if let Some(at) = total_at {
        data.external_totals[at] = total;
    } else {
        data.external_totals.push(total);
    }
    Ok(())
}
/// Stable duration ranking of recorded client evidence, never inferred from subscription/favourite flags.
pub fn top(data: &UserData, owner: &str, kind: &str, limit: usize) -> Vec<ExternalTotal> {
    let mut rows: Vec<_> = data
        .external_totals
        .iter()
        .filter(|row| row.owner == owner && row.kind == kind)
        .cloned()
        .collect();
    rows.sort_by(|a, b| {
        b.duration_ms
            .cmp(&a.duration_ms)
            .then_with(|| a.key.cmp(&b.key))
    });
    rows.truncate(limit.min(100));
    rows
}
pub(super) fn merge(
    data: &mut UserData,
    sessions: Vec<ExternalListen>,
    totals: Vec<ExternalTotal>,
    _report: &mut Merge,
) {
    // Backups overlap: choose maxima, never replay their journal as new listening.
    for row in sessions {
        if let Some(held) = data
            .external_listens
            .iter_mut()
            .find(|held| held.owner == row.owner && held.event_id == row.event_id)
        {
            if held.kind == row.kind
                && held.key == row.key
                && held.started_at == row.started_at
                && row.duration_ms > held.duration_ms
            {
                *held = row;
            }
        } else {
            data.external_listens.push(row);
        }
    }
    for row in totals {
        if let Some(held) = data
            .external_totals
            .iter_mut()
            .find(|held| held.owner == row.owner && held.kind == row.kind && held.key == row.key)
        {
            held.duration_ms = held.duration_ms.max(row.duration_ms);
            held.listens = held.listens.max(row.listens);
            held.first_at = held.first_at.min(row.first_at);
            if row.last_at > held.last_at {
                held.last_at = row.last_at;
                held.title = row.title;
            }
        } else {
            data.external_totals.push(row);
        }
    }
}

#[cfg(test)]
#[path = "user_external_tests.rs"]
mod tests;
