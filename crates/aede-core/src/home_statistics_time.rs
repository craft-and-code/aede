//! Daily evidence follows civil midnights in an explicit zone and labels retention gaps.
use super::Options;
use crate::user::{NATIVE_BUCKET_INTERVAL, Play, UserData};
use serde_json::{Value, json};
use std::collections::BTreeMap;
pub(super) fn days(
    data: &UserData,
    owner: &str,
    plays: &[&Play],
    now: u64,
    options: &Options,
    created_at: Option<u64>,
    native_events: Option<u64>,
) -> Result<Vec<Value>, &'static str> {
    let zone = match options.timezone.as_deref() {
        Some(name) => jiff::tz::TimeZone::get(name).map_err(|_| "invalid statistics timezone")?,
        None => jiff::tz::TimeZone::fixed(
            jiff::tz::Offset::from_seconds(i32::from(options.timezone_offset_minutes) * 60)
                .map_err(|_| "invalid statistics timezone offset")?,
        ),
    };
    let now_stamp = jiff::Timestamp::from_second(
        i64::try_from(now).map_err(|_| "invalid statistics timestamp")?,
    )
    .map_err(|_| "invalid statistics timestamp")?;
    let mut date = now_stamp.to_zoned(zone.clone()).date();
    let undated = plays.iter().any(|play| play.at == 0);
    let complete = !undated
        && (!plays.is_empty()
            || (created_at.is_some()
                && !data
                    .native_buckets
                    .iter()
                    .any(|row| row.owner == owner && (row.ms > 0 || row.visits > 0))))
        && native_events.is_some_and(|count| count == plays.len() as u64);
    let coverage = data
        .native_coverage
        .iter()
        .find(|row| row.owner == owner && row.updated_at <= now);
    let mut stored = BTreeMap::new();
    for row in data
        .native_buckets
        .iter()
        .filter(|row| row.owner == owner && row.start_at <= now)
    {
        stored.insert(row.start_at, (row.ms, row.visits));
    }
    let mut days = Vec::with_capacity(7);
    for _ in 0..7 {
        let tomorrow = date.tomorrow().map_err(|_| "invalid statistics day")?;
        let boundary = |day: jiff::civil::Date| {
            day.to_zoned(zone.clone())
                .and_then(|day| day.start_of_day())
                .map(|day| day.timestamp().as_second())
                .map_err(|_| "invalid statistics day")
        };
        let start = boundary(date)?;
        let end = boundary(tomorrow)?;
        let events: Vec<_> = plays
            .iter()
            .filter(|play| {
                play.at > 0
                    && i64::try_from(play.at).is_ok_and(|at| at >= start && at < end)
                    && play.at <= now
            })
            .collect();
        let mut retained = BTreeMap::<u64, (u64, u64)>::new();
        for play in &events {
            let row = retained
                .entry(play.at / NATIVE_BUCKET_INTERVAL * NATIVE_BUCKET_INTERVAL)
                .or_default();
            row.0 = row.0.saturating_add(play.ms_played);
            row.1 += 1;
        }
        let mut merged = retained;
        for (at, (ms, visits)) in &stored {
            if i64::try_from(*at).is_ok_and(|at| {
                at >= start && at.saturating_add(NATIVE_BUCKET_INTERVAL as i64) <= end
            }) {
                let row = merged.entry(*at).or_default();
                row.0 = row.0.max(*ms);
                row.1 = row.1.max(*visits);
            }
        }
        let sum = |values: Vec<u64>| {
            values
                .into_iter()
                .try_fold(0u64, |sum, value| {
                    sum.checked_add(value).filter(|sum| *sum < (1u64 << 53))
                })
                .ok_or("daily listening exceeds exact JSON range")
        };
        let ms = sum(merged.values().map(|row| row.0).collect())?;
        let visits = sum(merged.values().map(|row| row.1).collect())?;
        let not_started = visits == 0
            && created_at
                .is_some_and(|created| i64::try_from(created).is_ok_and(|created| created >= end));
        let aligned = start.rem_euclid(NATIVE_BUCKET_INTERVAL as i64) == 0
            && end.rem_euclid(NATIVE_BUCKET_INTERVAL as i64) == 0;
        let coverage = if not_started {
            "not_started"
        } else if let Some(coverage) = coverage {
            if coverage
                .since
                .is_some_and(|since| i64::try_from(since).is_ok_and(|since| since < start))
                && aligned
            {
                "complete"
            } else if visits > 0
                || coverage.since.is_some_and(|since| {
                    i64::try_from(since).is_ok_and(|since| since >= start && since < end)
                })
            {
                "partial"
            } else {
                "unknown"
            }
        } else if complete {
            "complete"
        } else if visits > 0 {
            "partial"
        } else {
            "unknown"
        };
        days.push(json!({"date":date.to_string(),"start_at":start,"end_at":end,"native_ms":ms,"native_visits":visits,"coverage":coverage}));
        date = date.yesterday().map_err(|_| "invalid statistics day")?;
    }
    days.reverse();
    Ok(days)
}
