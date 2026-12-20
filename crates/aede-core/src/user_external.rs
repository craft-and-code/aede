//! Account-private, client-declared media visits, separate from verified library audio playback.
use super::{Merge, UserData};
use crate::store::StoreError;
use std::collections::{BTreeMap, BTreeSet};

#[path = "user_external_codec.rs"]
mod codec;
pub(super) use codec::{read, read_history, write};

/// A cumulative client session. Its identity is immutable and expires for admission after one day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalListen {
    /// Immutable account owner.
    pub owner: String,
    /// Radio, podcast or video; never a library audio track.
    pub kind: String,
    /// Opaque client retry token scoped to this owner.
    pub event_id: String,
    /// Station identity or opaque podcast-feed/video key.
    pub key: String,
    /// Client-supplied display label, without active markup.
    pub title: String,
    /// Artist credited on the selected video album.
    pub artist: Option<String>,
    /// Album containing the video.
    pub album: Option<String>,
    /// Station-declared track labels, in broadcast order.
    pub broadcasts: Vec<String>,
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
fn valid_programme(row: &ExternalListen) -> bool {
    let maximum = match row.kind.as_str() {
        "video" => 0,
        "podcast" => 1,
        _ => 32,
    };
    [&row.artist, &row.album]
        .into_iter()
        .flatten()
        .all(|label| row.kind == "video" && text(label, 512))
        && row.broadcasts.len() <= maximum
        && row.broadcasts.iter().all(|label| text(label, 256))
}
fn identity(owner: &str, kind: &str, key: &str, title: &str) -> bool {
    text(owner, 256)
        && text(title, 512)
        && match kind {
            "radio" | "podcast" => text(key, 256),
            "video" => key.len() == 64 && key.bytes().all(|c| c.is_ascii_hexdigit()),
            _ => false,
        }
}
pub(super) fn validate(data: &UserData) -> Result<(), StoreError> {
    if data.external_listens.len() > 32_768 || data.external_totals.len() > 16_384 {
        return Err(invalid());
    }
    validate_history(&data.radio_history, "radio")?;
    validate_history(&data.podcast_history, "podcast")?;
    validate_history(&data.video_history, "video")?;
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
            || !valid_programme(row)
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
        if row.kind == "video"
            || !identity(&row.owner, &row.kind, &row.key, &row.title)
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
fn validate_history(rows: &[ExternalListen], kind: &str) -> Result<(), StoreError> {
    if rows.len() > super::HISTORY_STORE_LIMIT {
        return Err(invalid());
    }
    let mut visits = BTreeSet::new();
    let mut per_owner = BTreeMap::new();
    for row in rows {
        let count = per_owner.entry(&row.owner).or_insert(0);
        *count += 1;
        if *count > super::HISTORY_LIMIT
            || !valid_programme(row)
            || row.kind != kind
            || !identity(&row.owner, &row.kind, &row.key, &row.title)
            || !text(&row.event_id, 128)
            || row.duration_ms > DAY * 1000
            || row.updated_at > MAX_SAFE_INTEGER
            || row.started_at > row.updated_at.saturating_add(300)
            || !visits.insert((&row.owner, &row.event_id))
        {
            return Err(invalid());
        }
    }
    Ok(())
}
/// Admit monotone cumulative evidence once. Delayed/repeated responses cannot add the same time twice.
/// Retired session IDs can be forgotten because their original start is no longer admissible.
pub fn record(data: &mut UserData, incoming: ExternalListen, now: u64) -> Result<(), StoreError> {
    record_update(data, incoming, now).map(|_| ())
}

/// Record cumulative evidence and report whether it changed the persistent state.
pub fn record_update(
    data: &mut UserData,
    mut incoming: ExternalListen,
    now: u64,
) -> Result<bool, StoreError> {
    validate(data)?;
    incoming.updated_at = now;
    if !valid_programme(&incoming) {
        return Err(invalid());
    }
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
        return Ok(previous > 0 && fill_visit_labels(data, &incoming));
    }
    let total = if incoming.kind == "video" {
        None
    } else {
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
            .checked_add(incoming.duration_ms - previous)
            .filter(|n| *n <= MAX_SAFE_INTEGER)
            .ok_or_else(invalid)?;
        total.listens = total
            .listens
            .checked_add(u64::from(previous == 0))
            .filter(|n| *n <= MAX_SAFE_INTEGER)
            .ok_or_else(invalid)?;
        total.last_at = now.max(total.last_at);
        total.title.clone_from(&incoming.title);
        Some((total_at, total))
    };
    let mut sessions: Vec<_> = data
        .external_listens
        .iter()
        .filter(|row| {
            now.saturating_sub(row.started_at) <= DAY
                && (row.owner != incoming.owner || row.event_id != incoming.event_id)
        })
        .cloned()
        .collect();
    if sessions
        .iter()
        .filter(|row| row.owner == incoming.owner)
        .count()
        >= 4096
        || sessions.len() >= 32_768
        || total.as_ref().is_some_and(|(at, _)| at.is_none())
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
    let history = match incoming.kind.as_str() {
        "radio" => Some(&mut data.radio_history),
        "podcast" => Some(&mut data.podcast_history),
        "video" => Some(&mut data.video_history),
        _ => None,
    };
    if let Some(history) = history {
        if incoming.kind == "video" && (incoming.artist.is_some() || incoming.album.is_some()) {
            for previous in history
                .iter_mut()
                .filter(|row| row.owner == incoming.owner && row.key == incoming.key)
            {
                fill_video_labels(previous, &incoming);
            }
        }
        if let Some(visit) = history
            .iter_mut()
            .find(|row| row.owner == incoming.owner && row.event_id == incoming.event_id)
        {
            visit.duration_ms = incoming.duration_ms;
            visit.updated_at = now;
            if !incoming.broadcasts.is_empty() {
                visit.broadcasts.clone_from(&incoming.broadcasts);
            }
        } else if existing.is_none() {
            retain_visit(history, incoming.clone());
        }
    }
    incoming.broadcasts.clear();
    incoming.artist = None;
    incoming.album = None;
    sessions.push(incoming);
    data.external_listens = sessions;
    if let Some((at, total)) = total {
        if let Some(at) = at {
            data.external_totals[at] = total;
        } else {
            data.external_totals.push(total);
        }
    }
    Ok(true)
}

fn fill_visit_labels(data: &mut UserData, incoming: &ExternalListen) -> bool {
    let history = match incoming.kind.as_str() {
        "radio" if !incoming.broadcasts.is_empty() => &mut data.radio_history,
        "podcast" if !incoming.broadcasts.is_empty() => &mut data.podcast_history,
        "video" if incoming.artist.is_some() || incoming.album.is_some() => &mut data.video_history,
        _ => return false,
    };
    let Some(visit) = history.iter_mut().find(|row| {
        row.owner == incoming.owner
            && row.event_id == incoming.event_id
            && row.key == incoming.key
            && row.started_at == incoming.started_at
    }) else {
        return false;
    };
    if incoming.kind == "video" {
        return fill_video_labels(visit, incoming);
    }
    if visit.broadcasts.is_empty() {
        visit.broadcasts.clone_from(&incoming.broadcasts);
        return true;
    }
    false
}

fn fill_video_labels(visit: &mut ExternalListen, incoming: &ExternalListen) -> bool {
    let mut changed = false;
    for (saved, label) in [
        (&mut visit.artist, &incoming.artist),
        (&mut visit.album, &incoming.album),
    ] {
        if saved.is_none() && label.is_some() {
            saved.clone_from(label);
            changed = true;
        }
    }
    changed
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
fn retain_visit(rows: &mut Vec<ExternalListen>, visit: ExternalListen) {
    rows.push(visit);
    let owner = &rows[rows.len() - 1].owner;
    let owned = rows.iter().enumerate().filter(|(_, v)| &v.owner == owner);
    if owned.clone().count() > super::HISTORY_LIMIT
        && let Some((oldest, _)) = owned.min_by_key(|(_, v)| v.started_at)
    {
        rows.remove(oldest);
    }
}
pub(super) fn merge_history(rows: &mut Vec<ExternalListen>, incoming: Vec<ExternalListen>) {
    for mut visit in incoming {
        if let Some(held) = rows
            .iter_mut()
            .find(|r| r.owner == visit.owner && r.event_id == visit.event_id)
        {
            if held.key == visit.key && held.started_at == visit.started_at {
                if visit.duration_ms > held.duration_ms {
                    std::mem::swap(held, &mut visit);
                }
                if held.artist.is_none() {
                    held.artist = visit.artist;
                }
                if held.album.is_none() {
                    held.album = visit.album;
                }
                if held.broadcasts.is_empty() {
                    held.broadcasts = visit.broadcasts;
                }
            }
        } else {
            retain_visit(rows, visit);
        }
    }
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
