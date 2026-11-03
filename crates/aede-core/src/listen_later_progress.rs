//! Interval arithmetic never fills a seek gap or credits repeated audio twice.
use super::{MAX_SPANS, MAX_US, TrackCoverage};
pub(super) fn observe(track: &mut TrackCoverage, spans: &[[u64; 2]], end: Option<u64>) {
    if spans
        .iter()
        .any(|span| span[0] >= span[1] || span[1] > MAX_US)
        || end.is_some_and(|end| end == 0 || end > MAX_US)
    {
        track.limited = true;
    }
    let mut ranges = track.spans.clone();
    ranges.extend(
        spans
            .iter()
            .copied()
            .filter(|span| span[0] < span[1] && span[1] <= MAX_US),
    );
    ranges.sort_unstable();
    let mut merged: Vec<[u64; 2]> = Vec::new();
    for span in ranges {
        if let Some(last) = merged.last_mut().filter(|last| span[0] <= last[1]) {
            last[1] = last[1].max(span[1]);
        } else {
            merged.push(span);
        }
    }
    if merged.len() > MAX_SPANS {
        merged.truncate(MAX_SPANS);
        track.limited = true;
    }
    if let Some(end) = end.filter(|end| *end > 0 && *end <= MAX_US) {
        track.end_us = Some(end);
    }
    if track.end_us.is_some_and(|end| {
        merged
            .first()
            .is_some_and(|span| span[0] == 0 && span[1] >= end)
    }) {
        track.limited = false;
    }
    track.spans = merged;
}
