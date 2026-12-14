//! Bounded future native-history buckets survive the 500-event journal without duplicating audio.
use super::{Play, UserData, UserRef};
use crate::store::StoreError;
use std::collections::{BTreeMap, BTreeSet};
#[path = "user_listening_buckets_codec.rs"]
mod codec;
pub(super) use codec::{read, write};
/// Fifteen-minute UTC aggregation interval.
pub const INTERVAL: u64 = 900;
/// At most 35 days of intervals per immutable owner.
pub const LIMIT: usize = 35 * 96;
const MAX: u64 = (1u64 << 53) - 1;
/// One UTC interval of accepted native visits, attributed by their recorded start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeBucket {
    /// Immutable owner.
    pub owner: UserRef,
    /// Inclusive UTC interval start, Unix seconds, divisible by 900.
    pub start_at: u64,
    /// Accepted heard milliseconds; no track-length interpolation.
    pub ms: u64,
    /// Accepted native visit count.
    pub visits: u64,
}
/// Coverage origin is unknown after legacy input, a reset or differing backup snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeCoverage {
    /// Immutable owner.
    pub owner: UserRef,
    /// First receipt instant with uninterrupted bucket collection, or unknown.
    pub since: Option<u64>,
    /// Latest receipt time of a collector update, Unix seconds.
    pub updated_at: u64,
}
fn invalid() -> StoreError {
    StoreError::Invalid("invalid native listening buckets")
}
fn text(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 512 && !value.contains('\0')
}
pub(super) fn validate(data: &UserData) -> Result<(), StoreError> {
    if data.native_buckets.len() > LIMIT * aede_accounts::MAX_ACCOUNTS
        || data.native_coverage.len() > aede_accounts::MAX_ACCOUNTS
    {
        return Err(invalid());
    }
    let mut keys = BTreeSet::new();
    let mut counts = BTreeMap::<&str, usize>::new();
    let mut owners = BTreeSet::new();
    for row in &data.native_buckets {
        let count = counts.entry(&row.owner).or_default();
        *count += 1;
        if !text(&row.owner)
            || row.start_at % INTERVAL != 0
            || row.start_at > MAX
            || row.ms > MAX
            || row.visits > MAX
            || *count > LIMIT
            || !keys.insert((&row.owner, row.start_at))
        {
            return Err(invalid());
        }
    }
    for row in &data.native_coverage {
        if !text(&row.owner)
            || row.updated_at > MAX
            || row.since.is_some_and(|at| at > row.updated_at)
            || !owners.insert(&row.owner)
        {
            return Err(invalid());
        }
    }
    Ok(())
}
fn cutoff(now: u64) -> u64 {
    (now / INTERVAL).saturating_sub(LIMIT as u64 - 1) * INTERVAL
}
fn prune(data: &mut UserData, now: u64) {
    let cutoff = cutoff(now);
    data.native_buckets.retain(|row| row.start_at >= cutoff);
}
pub(super) fn invalidate(data: &mut UserData, owner: &str, now: u64) {
    if let Some(row) = data
        .native_coverage
        .iter_mut()
        .find(|row| row.owner == owner)
    {
        row.since = None;
        row.updated_at = row.updated_at.max(now);
    } else {
        data.native_coverage.push(NativeCoverage {
            owner: owner.into(),
            since: None,
            updated_at: now,
        });
    }
}
pub(super) fn invalidate_import(data: &mut UserData, owner: &str, now: u64) {
    // Reimporting an overlapping snapshot must preserve the evidence already retired.
    if !data
        .native_coverage
        .iter()
        .any(|row| row.owner == owner && row.since.is_none())
    {
        invalidate(data, owner, now);
    }
}
pub(super) fn record(data: &mut UserData, play: &Play, now: u64) {
    prune(data, now);
    if let Some(row) = data
        .native_coverage
        .iter_mut()
        .find(|row| row.owner == play.owner)
    {
        if row.since.is_none() {
            row.since = Some(now);
        }
        row.updated_at = row.updated_at.max(now);
    } else {
        data.native_coverage.push(NativeCoverage {
            owner: play.owner.clone(),
            since: Some(now),
            updated_at: now,
        });
    }
    if now > MAX || play.at == 0 || play.at > now {
        invalidate(data, &play.owner, now.min(MAX));
        return;
    }
    let start = play.at / INTERVAL * INTERVAL;
    if start < cutoff(now) {
        return;
    }
    if let Some(row) = data
        .native_buckets
        .iter_mut()
        .find(|row| row.owner == play.owner && row.start_at == start)
    {
        if let Some((ms, visits)) = row
            .ms
            .checked_add(play.ms_played)
            .zip(row.visits.checked_add(1))
            .filter(|(ms, visits)| *ms <= MAX && *visits <= MAX)
        {
            row.ms = ms;
            row.visits = visits;
        } else {
            invalidate(data, &play.owner, now);
        }
    } else if play.ms_played <= MAX {
        data.native_buckets.push(NativeBucket {
            owner: play.owner.clone(),
            start_at: start,
            ms: play.ms_played,
            visits: 1,
        });
    } else {
        invalidate(data, &play.owner, now);
    }
}
pub(super) fn undo(data: &mut UserData, play: &Play, now: u64) {
    // A legacy visit may not have contributed to an existing bucket. Retire
    // exact coverage and rebuild this interval's retained lower bound.
    let start = play.at / INTERVAL * INTERVAL;
    data.native_buckets
        .retain(|row| row.owner != play.owner || row.start_at != start);
    let retained: Vec<_> = data
        .plays
        .iter()
        .filter(|row| row.owner == play.owner && row.at / INTERVAL * INTERVAL == start)
        .collect();
    if start >= cutoff(now) && !retained.is_empty() {
        let ms = retained
            .iter()
            .try_fold(0u64, |sum, row| sum.checked_add(row.ms_played))
            .filter(|ms| *ms <= MAX);
        if let Some(ms) = ms {
            data.native_buckets.push(NativeBucket {
                owner: play.owner.clone(),
                start_at: start,
                ms,
                visits: retained.len() as u64,
            });
        }
    }
    invalidate(data, &play.owner, now);
}
pub(super) fn reset(data: &mut UserData, owner: &str, now: u64) {
    data.native_buckets.retain(|row| row.owner != owner);
    invalidate(data, owner, now);
}
pub(super) fn merge(
    data: &mut UserData,
    rows: Vec<NativeBucket>,
    coverage: Vec<NativeCoverage>,
    now: u64,
) {
    let mut changed = BTreeSet::new();
    let mut positions: BTreeMap<_, _> = data
        .native_buckets
        .iter()
        .enumerate()
        .map(|(at, row)| ((row.owner.clone(), row.start_at), at))
        .collect();
    for row in rows {
        if let Some(at) = positions.get(&(row.owner.clone(), row.start_at)).copied() {
            let held = &mut data.native_buckets[at];
            if *held != row {
                changed.insert(row.owner.clone());
            }
            held.ms = held.ms.max(row.ms);
            held.visits = held.visits.max(row.visits);
        } else {
            if data
                .native_coverage
                .iter()
                .any(|held| held.owner == row.owner)
            {
                changed.insert(row.owner.clone());
            }
            positions.insert((row.owner.clone(), row.start_at), data.native_buckets.len());
            data.native_buckets.push(row);
        }
    }
    for row in coverage {
        if let Some(held) = data
            .native_coverage
            .iter_mut()
            .find(|held| held.owner == row.owner)
        {
            if *held != row {
                changed.insert(row.owner.clone());
            }
            held.updated_at = held.updated_at.max(row.updated_at);
        } else {
            data.native_coverage.push(row);
        }
    }
    for owner in changed {
        invalidate_import(data, &owner, now);
    }
    prune(data, now);
}
#[cfg(test)]
#[path = "user_listening_buckets_tests.rs"]
mod tests;
