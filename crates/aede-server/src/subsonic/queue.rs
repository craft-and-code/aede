//! Private client transport state; saving this queue is never a listening declaration.

use super::{Parameters, ProtocolError, authentication::Identity, catalog::Index, utc_date};
use aede_core::{
    model::EntityKind,
    user::{CLIENT_QUEUE_TRACK_LIMIT, ClientQueue, UserData},
};
use serde_json::{Value, json};

/// Called only under the personal-store lock and the adapter's existing owner authorization.
pub(super) fn dispatch(
    method: &str,
    params: &Parameters,
    index: &Index<'_>,
    identity: &Identity,
    data: &mut UserData,
    now: u64,
) -> Result<Value, ProtocolError> {
    match method {
        "getPlayQueue" => {
            params.allowed(&[])?;
            let Some(queue) = data.client_queue(&identity.owner) else {
                return Ok(json!({"playQueue":{"username":identity.username,"entry":[]}}));
            };
            // Rendering every entry before replying refuses missing references without dropping them.
            let entries = queue
                .tracks
                .iter()
                .map(|track| index.render_reference(track))
                .collect::<Result<Vec<_>, _>>()?;
            let mut value = json!({"username":identity.username,"position":queue.position_ms,
                "changed":utc_date(queue.updated_at)?,"changedBy":queue.changed_by,"entry":entries});
            if let Some(current) = &queue.current {
                value["current"] = index.render_reference(current)?["id"].clone();
            }
            Ok(json!({"playQueue":value}))
        }
        "savePlayQueue" => {
            params.allowed(&["id", "current", "position"])?;
            if params.values("id").len() > CLIENT_QUEUE_TRACK_LIMIT {
                return Err(ProtocolError::new(
                    10,
                    "play queue contains too many entries",
                ));
            }
            let position = match params.get("position") {
                None | Some("") => 0,
                Some(value) if value.bytes().all(|byte| byte.is_ascii_digit()) => value
                    .parse::<u64>()
                    .ok()
                    .filter(|value| *value < (1_u64 << 53))
                    .ok_or_else(|| ProtocolError::new(10, "position is out of range"))?,
                _ => {
                    return Err(ProtocolError::new(
                        10,
                        "position must be a non-negative integer",
                    ));
                }
            };
            let tracks = params
                .values("id")
                .iter()
                .map(|id| index.reference(id, &[EntityKind::Track]))
                .collect::<Result<Vec<_>, _>>()?;
            let current = if tracks.is_empty() {
                if params.get("current").is_some() || position != 0 {
                    return Err(ProtocolError::new(
                        10,
                        "an empty queue cannot have a current track or position",
                    ));
                }
                None
            } else {
                let current = index.reference(params.required("current")?, &[EntityKind::Track])?;
                if !tracks.contains(&current) {
                    return Err(ProtocolError::new(
                        10,
                        "current must name a track in the play queue",
                    ));
                }
                Some(current)
            };
            let changed_by = params.required("c")?.to_owned();
            data.set_client_queue(ClientQueue {
                owner: identity.owner.clone(),
                tracks,
                current,
                position_ms: position,
                changed_by,
                updated_at: now,
            })
            .map_err(|_| ProtocolError::new(10, "play queue is invalid or its store is full"))?;
            Ok(json!({}))
        }
        _ => Err(ProtocolError::new(0, "play queue method is not supported")),
    }
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod tests;
