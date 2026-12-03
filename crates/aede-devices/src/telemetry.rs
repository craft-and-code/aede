//! Bounded observations of owned network occurrences, independent of receiver/DAC internals.
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Default)]
struct Observations {
    sources: Vec<Value>,
    bytes: Vec<u64>,
    current: Option<(usize, &'static str, Instant)>,
}
/// One transport run's sanitized producer and delivery evidence. No URLs, paths or account data.
/// HTTP prefetch never selects an occurrence. Only a fresh owned protocol acknowledgement does.
#[derive(Default)]
pub struct NetworkTelemetry {
    inner: Mutex<Observations>,
}
impl NetworkTelemetry {
    pub(crate) fn prepare(&self, sources: Vec<Value>) {
        if let Ok(mut held) = self.inner.lock() {
            *held = Observations {
                bytes: vec![0; sources.len()],
                sources,
                current: None,
            };
        }
    }
    pub(crate) fn confirm(&self, occurrence: usize, state: &'static str) {
        if let Ok(mut held) = self.inner.lock() {
            held.current =
                if occurrence < held.sources.len() && matches!(state, "playing" | "paused") {
                    Some((occurrence, state, Instant::now()))
                } else {
                    None
                };
        }
    }
    pub(crate) fn sent(&self, occurrence: usize, bytes: usize) {
        if let Ok(mut held) = self.inner.lock()
            && let Some(total) = held.bytes.get_mut(occurrence)
        {
            *total = total.saturating_add(bytes as u64);
        }
    }
    pub(crate) fn clear(&self) {
        if let Ok(mut held) = self.inner.lock() {
            held.current = None;
        }
    }
    /// A complete preparation belongs to this live chain only after successful HTTP body writes
    /// and a protocol report no older than three seconds. Byte counts include repeated ranges,
    /// not playback-consumed frames. Receiver processing and output format remain unmeasured.
    pub fn snapshot(&self) -> Option<Value> {
        let held = self.inner.lock().ok()?;
        let (index, state, at) = held.current?;
        if at.elapsed() > Duration::from_secs(3) || held.bytes[index] == 0 {
            return None;
        }
        let mut value = held.sources[index].clone();
        value["id"] = json!(format!("network/{index}"));
        value["live"] = json!(true);
        value["state"] = json!(state);
        value["occurrence"] = json!(index);
        value["bytesSent"] = json!(held.bytes[index]);
        Some(value)
    }
}
#[cfg(test)]
#[path = "telemetry_tests.rs"]
mod tests;
