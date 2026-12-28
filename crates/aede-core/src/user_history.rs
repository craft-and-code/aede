//! Retention never lets one owner's activity erase another owner's history.

use super::*;
use crate::json::Json;
use crate::store::StoreError;
use std::collections::VecDeque;

pub(super) fn read_track(row: &Json) -> Result<EntityRef, StoreError> {
    row.get("track")
        .and_then(Json::as_str)
        .and_then(EntityRef::parse_token)
        .filter(|track| track.kind == EntityKind::Track && !track.key.is_empty())
        .ok_or(StoreError::Invalid(
            "invalid personal listening track reference",
        ))
}

/// Pair each imported visit with at most one retained occurrence.
pub(super) fn match_plays(held: &[Play], incoming: &[Play]) -> Vec<Option<usize>> {
    fn key(play: &Play) -> (&str, &EntityRef, u64, u64, bool) {
        (
            &play.owner,
            &play.track,
            play.at,
            play.ms_played,
            play.completed,
        )
    }

    let mut exact = BTreeMap::<_, VecDeque<usize>>::new();
    for (index, play) in held.iter().enumerate() {
        exact
            .entry((key(play), play.position_ms))
            .or_default()
            .push_back(index);
    }
    // Reserve all exact occurrences before a partial match can consume one.
    let mut matched: Vec<_> = incoming
        .iter()
        .map(|play| {
            exact
                .get_mut(&(key(play), play.position_ms))
                .and_then(VecDeque::pop_front)
        })
        .collect();
    let mut remaining = BTreeMap::<_, VecDeque<usize>>::new();
    // A legacy occurrence can pair with a positioned one. Two different
    // known positions are evidence for separate occurrences.
    for ((key, position), indices) in exact {
        if !indices.is_empty() {
            remaining
                .entry((key, position.is_some()))
                .or_default()
                .extend(indices);
        }
    }
    for (play, held) in incoming.iter().zip(&mut matched) {
        if held.is_none() {
            *held = remaining
                .get_mut(&(key(play), play.position_ms.is_none()))
                .and_then(VecDeque::pop_front);
        }
    }
    matched
}

pub(super) fn retain<T>(rows: &mut Vec<T>, owner: impl Fn(&T) -> &str) {
    let mut counts = BTreeMap::<String, usize>::new();
    for row in rows.iter() {
        match counts.get_mut(owner(row)) {
            Some(count) => *count += 1,
            None => {
                counts.insert(owner(row).to_owned(), 1);
            }
        }
    }
    // Rows are ordered by event time; remove only the excess oldest rows from
    // their own namespace, preserving same-time multiplicity and arrival order.
    rows.retain(|row| match counts.get_mut(owner(row)) {
        Some(count) if *count > HISTORY_LIMIT => {
            *count -= 1;
            false
        }
        _ => true,
    });
}

fn validate_rows<T>(rows: &[T], owner: impl Fn(&T) -> &str) -> Result<(), StoreError> {
    if rows.len() > HISTORY_STORE_LIMIT {
        return Err(StoreError::Invalid("personal history store limit exceeded"));
    }
    let mut counts = BTreeMap::<&str, usize>::new();
    for row in rows {
        let count = counts.entry(owner(row)).or_default();
        *count += 1;
        if *count > HISTORY_LIMIT {
            return Err(StoreError::Invalid("personal history owner limit exceeded"));
        }
    }
    Ok(())
}

pub(super) fn validate(data: &UserData) -> Result<(), StoreError> {
    let mut counted = BTreeSet::new();
    for row in &data.counts {
        if row.completed_count > row.count || !super::listening_totals::valid(row) {
            return Err(StoreError::Invalid(
                "completed listening count exceeds all-time count",
            ));
        }
        if !counted.insert((&row.owner, &row.track)) {
            return Err(StoreError::Invalid("duplicate personal listening counter"));
        }
    }
    validate_rows(&data.plays, |row| &row.owner)?;
    validate_rows(&data.scrobbles, |row| &row.owner)
}
