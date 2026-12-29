//! Shared history rules. The host owns the event, timestamp, identity and storage.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

/// Recent events per owner and journal. Lifetime counts are independent.
pub const HISTORY_LIMIT: usize = 500;

/// Rows are oldest first, including arrival order for simultaneous visits.
/// Evict only the excess rows in the owner's own journal.
pub fn retain<T>(rows: &mut Vec<T>, owner: impl Fn(&T) -> &str) {
    let mut counts = BTreeMap::<String, usize>::new();
    for row in rows.iter() {
        let key = owner(row);
        match counts.get_mut(key) {
            Some(count) => *count += 1,
            None => {
                counts.insert(key.to_owned(), 1);
            }
        }
    }
    rows.retain(|row| match counts.get_mut(owner(row)) {
        Some(count) if *count > HISTORY_LIMIT => {
            *count -= 1;
            false
        }
        _ => true,
    });
}

/// Borrow the host's counters without changing its storage format.
pub struct Counts<'a> {
    pub visits: &'a mut u32,
    pub completions: &'a mut u32,
}

impl Counts<'_> {
    /// Update lifetime totals before pruning the recent log.
    pub fn record(self, completed: bool) {
        *self.visits = self.visits.saturating_add(1);
        *self.completions = self.completions.saturating_add(u32::from(completed));
    }

    /// Only call after finding the specific visit to undo.
    pub fn undo(self, completed: bool) {
        *self.visits = self.visits.saturating_sub(1);
        *self.completions = self.completions.saturating_sub(u32::from(completed));
    }
}

/// Short relative time for a journal. The caller supplies elapsed seconds.
pub fn ago(seconds: u64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    let (count, unit) = match seconds {
        s if s < MINUTE => return "just now".into(),
        s if s < HOUR => return format!("{} min ago", s / MINUTE),
        s if s < DAY => (s / HOUR, "hour"),
        s if s < 30 * DAY => (s / DAY, "day"),
        s if s < 365 * DAY => (s / (30 * DAY), "month"),
        s => (s / (365 * DAY), "year"),
    };
    let suffix = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{suffix} ago")
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
