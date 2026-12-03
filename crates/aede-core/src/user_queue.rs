//! Client-declared transport state; never native source evidence or a listening event.

use super::{EntityRef, Merge, UserData, UserRef};
use crate::{json::Json, model::EntityKind, store::StoreError};
use std::collections::BTreeSet;

/// Maximum owners with a retained client queue; no automatic eviction.
pub const CLIENT_QUEUE_LIMIT: usize = 512;
/// Maximum ordered entries in one queue, including intentional repeats.
pub const CLIENT_QUEUE_TRACK_LIMIT: usize = 2000;
const MAX_EXACT_INTEGER: u64 = (1_u64 << 53) - 1;
const MAX_DATE: u64 = 253_402_300_799;

/// One owner's last explicitly saved client queue, independent of playlists and native profiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientQueue {
    /// Immutable account identity, never its mutable login name.
    pub owner: UserRef,
    /// Ordered stable references; unavailable entries and repetitions remain retained.
    pub tracks: Vec<EntityRef>,
    /// Current track identity, present in a nonempty queue. This is not an occurrence index.
    pub current: Option<EntityRef>,
    /// Client-declared millisecond position, without inferred listening duration.
    pub position_ms: u64,
    /// Name of the client that last saved this state.
    pub changed_by: String,
    /// Last explicit save in Unix seconds.
    pub updated_at: u64,
}

fn text(value: &str, limit: usize) -> bool {
    !value.is_empty() && value.len() <= limit && !value.contains('\0')
}

fn valid(queue: &ClientQueue) -> bool {
    text(&queue.owner, 512)
        && !queue.owner.trim().is_empty()
        && text(&queue.changed_by, 2048)
        && queue.updated_at <= MAX_DATE
        && queue.position_ms <= MAX_EXACT_INTEGER
        && queue.tracks.len() <= CLIENT_QUEUE_TRACK_LIMIT
        && queue.tracks.iter().all(|track| {
            track.kind == EntityKind::Track
                && text(&track.key, 16384)
                && !track.key.trim().is_empty()
        })
        && if queue.tracks.is_empty() {
            queue.current.is_none() && queue.position_ms == 0
        } else {
            queue
                .current
                .as_ref()
                .is_some_and(|current| queue.tracks.contains(current))
        }
}

pub(super) fn validate(queues: &[ClientQueue]) -> Result<(), StoreError> {
    let mut owners = BTreeSet::new();
    if queues.len() > CLIENT_QUEUE_LIMIT
        || queues
            .iter()
            .any(|queue| !valid(queue) || !owners.insert(&queue.owner))
    {
        return Err(StoreError::Invalid(
            "invalid, duplicate or oversized client queue",
        ));
    }
    Ok(())
}

impl UserData {
    /// Read exactly one immutable owner's client-declared transport state.
    pub fn client_queue(&self, owner: &str) -> Option<&ClientQueue> {
        self.client_queues.iter().find(|queue| queue.owner == owner)
    }

    /// Replace a complete owner queue atomically in memory, validating before mutation.
    /// Callers authorize the owner and hold the shared writer lock before saving.
    pub fn set_client_queue(&mut self, queue: ClientQueue) -> Result<(), StoreError> {
        validate(&self.client_queues)?;
        if !valid(&queue) {
            return Err(StoreError::Invalid("invalid client queue"));
        }
        if let Some(previous) = self
            .client_queues
            .iter_mut()
            .find(|row| row.owner == queue.owner)
        {
            *previous = queue;
        } else {
            if self.client_queues.len() >= CLIENT_QUEUE_LIMIT {
                return Err(StoreError::Invalid("client queue owner limit exceeded"));
            }
            self.client_queues.push(queue);
        }
        Ok(())
    }
}

pub(super) fn write(queues: &[ClientQueue], root: &mut Json) {
    if queues.is_empty() {
        return;
    }
    root.set(
        "client_queues",
        Json::Arr(
            queues
                .iter()
                .map(|queue| {
                    let mut row = Json::obj();
                    row.set("owner", queue.owner.as_str().into());
                    row.set(
                        "tracks",
                        Json::Arr(
                            queue
                                .tracks
                                .iter()
                                .map(|track| track.to_token().into())
                                .collect(),
                        ),
                    );
                    if let Some(current) = &queue.current {
                        row.set("current", current.to_token().into());
                    }
                    row.set("position_ms", queue.position_ms.into());
                    row.set("changed_by", queue.changed_by.as_str().into());
                    row.set("updated_at", queue.updated_at.into());
                    row
                })
                .collect(),
        ),
    );
}

fn required_text(row: &Json, name: &str) -> Result<String, StoreError> {
    row.get(name)
        .and_then(Json::as_str)
        .map(str::to_owned)
        .ok_or(StoreError::Invalid(
            "missing or malformed client queue text",
        ))
}

fn required_number(row: &Json, name: &str) -> Result<u64, StoreError> {
    row.get(name)
        .and_then(Json::as_u64)
        .ok_or(StoreError::Invalid(
            "missing or malformed client queue number",
        ))
}

pub(super) fn read(root: &Json) -> Result<Vec<ClientQueue>, StoreError> {
    let rows = match root.get("client_queues") {
        None => return Ok(Vec::new()),
        Some(value) => value
            .as_arr()
            .filter(|rows| rows.len() <= CLIENT_QUEUE_LIMIT)
            .ok_or(StoreError::Invalid("invalid client queue table"))?,
    };
    let queues = rows
        .iter()
        .map(|row| {
            let tracks = row
                .get("tracks")
                .and_then(Json::as_arr)
                .filter(|tracks| tracks.len() <= CLIENT_QUEUE_TRACK_LIMIT)
                .ok_or(StoreError::Invalid("invalid client queue entries"))?
                .iter()
                .map(|track| {
                    track
                        .as_str()
                        .and_then(EntityRef::parse_token)
                        .ok_or(StoreError::Invalid("invalid client queue track"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let current = match row.get("current") {
                None => None,
                Some(value) => Some(
                    value
                        .as_str()
                        .and_then(EntityRef::parse_token)
                        .ok_or(StoreError::Invalid("invalid current client queue track"))?,
                ),
            };
            Ok(ClientQueue {
                owner: required_text(row, "owner")?,
                tracks,
                current,
                position_ms: required_number(row, "position_ms")?,
                changed_by: required_text(row, "changed_by")?,
                updated_at: required_number(row, "updated_at")?,
            })
        })
        .collect::<Result<Vec<_>, StoreError>>()?;
    validate(&queues)?;
    Ok(queues)
}

pub(super) fn merge(into: &mut UserData, incoming: Vec<ClientQueue>, report: &mut Merge) {
    // Queue snapshots are whole client declarations; newer snapshots replace
    // older ones, while equal timestamps preserve current retained state.
    for queue in incoming {
        match into
            .client_queues
            .iter_mut()
            .find(|known| known.owner == queue.owner)
        {
            Some(known) if queue.updated_at > known.updated_at => {
                *known = queue;
                report.added += 1;
            }
            Some(_) => report.kept += 1,
            None => {
                into.client_queues.push(queue);
                report.added += 1;
            }
        }
    }
}

#[cfg(test)]
#[path = "user_queue_tests.rs"]
mod tests;
