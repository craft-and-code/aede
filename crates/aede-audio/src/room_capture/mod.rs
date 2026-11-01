//! Explicit bounded microphone acquisition, shared by native hosts; no automatic test sound.
mod device;
mod streams;
use crate::{
    dsp::room::{Measurement, Probe},
    playback::{MAX_EDITOR_REQUEST_BYTES, PlaybackProfile},
};
use cpal::traits::StreamTrait;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
/// One capture owner with concurrent cancellation. Tests/hosts can instantiate independent owners.
#[derive(Default)]
pub struct Service {
    active: Mutex<Option<Arc<AtomicBool>>>,
}
struct Lease<'a>(&'a Service);
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        if let Ok(mut active) = self.0.active.lock() {
            *active = None;
        }
    }
}
impl Service {
    /// Inventory, cancel, or explicitly emit one quiet 4-second test signal and record its response.
    pub fn reply(&self, request: &str) -> Result<String, String> {
        self.reply_with_quiet(request, || Ok(()))
    }
    /// Retire the host's music after acquiring capture ownership, before opening devices.
    pub fn reply_with_quiet(
        &self,
        request: &str,
        quiet: impl FnOnce() -> Result<(), String>,
    ) -> Result<String, String> {
        if request.len() > MAX_EDITOR_REQUEST_BYTES {
            return Err("Measurement request is too large.".into());
        }
        let v: Value = serde_json::from_str(request).map_err(|e| e.to_string())?;
        let keys = match v["action"].as_str() {
            Some("room_devices" | "room_cancel") => vec!["action"],
            Some("room_capture") => vec![
                "action",
                "input",
                "output",
                "input_channel",
                "output_channel",
                "calibration",
            ],
            _ => return Err("Unknown measurement operation.".into()),
        };
        let object = v.as_object().ok_or("Invalid measurement operation.")?;
        if object.keys().any(|k| !keys.contains(&k.as_str())) {
            return Err("Unknown measurement field.".into());
        }
        match v["action"].as_str() {
            Some("room_devices") => {
                Ok(json!({"version":1,"room_devices":device::devices()?}).to_string())
            }
            Some("room_cancel") => {
                if let Some(cancel) = self
                    .active
                    .lock()
                    .map_err(|_| "Capture state unavailable.")?
                    .as_ref()
                {
                    cancel.store(true, Ordering::Release);
                }
                Ok(json!({"version":1,"cancelled":true}).to_string())
            }
            Some("room_capture") => {
                let cancel = Arc::new(AtomicBool::new(false));
                {
                    let mut active = self
                        .active
                        .lock()
                        .map_err(|_| "Capture state unavailable.")?;
                    if active.is_some() {
                        return Err("A room measurement is already running.".into());
                    }
                    *active = Some(cancel.clone());
                }
                let _lease = Lease(self);
                quiet()?;
                if cancel.load(Ordering::Acquire) {
                    return Err("Room measurement cancelled.".into());
                }
                capture(&v, cancel)
            }
            _ => Err("Unknown measurement operation.".into()),
        }
    }
}
fn capture(v: &Value, cancel: Arc<AtomicBool>) -> Result<String, String> {
    let (input, ic) = device::select(v["input"].as_str().ok_or("Select a microphone.")?, true)?;
    let (output, oc) = device::select(
        v["output"].as_str().ok_or("Select an output device.")?,
        false,
    )?;
    let channel = |key: &str, n: u16| {
        v[key]
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .filter(|v| *v < usize::from(n))
            .ok_or("Invalid measurement channel.")
    };
    let ich = channel("input_channel", ic.channels())?;
    let och = channel("output_channel", oc.channels())?;
    let calibration = v
        .get("calibration")
        .filter(|v| !v.is_null())
        .map(|v| {
            Measurement::parse(v.as_str().ok_or("Invalid microphone calibration.")?)
                .map_err(|e| e.to_string())
        })
        .transpose()?;
    let probe = Probe::new();
    let failed = Arc::new(AtomicBool::new(false));
    let (producer, mut consumer) = rtrb::RingBuffer::new(48000);
    let istream = streams::input(&input, &ic, ich, producer, failed.clone())?;
    let ostream = streams::output(
        &output,
        &oc,
        och,
        Arc::new(probe.samples.clone()),
        cancel.clone(),
        failed.clone(),
    )?;
    istream.play().map_err(|e| e.to_string())?;
    ostream.play().map_err(|e| e.to_string())?;
    let start = Instant::now();
    let mut samples = Vec::with_capacity(192000);
    while start.elapsed() < Duration::from_secs(4) {
        if cancel.load(Ordering::Acquire) {
            return Err("Room measurement cancelled.".into());
        }
        if failed.load(Ordering::Acquire) {
            return Err("Microphone clipping, queue overflow or device discontinuity invalidated the measurement.".into());
        }
        while let Ok(v) = consumer.pop() {
            if samples.len() >= 240000 {
                return Err("Microphone clock exceeded the measurement budget.".into());
            }
            samples.push(v);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(ostream);
    drop(istream);
    while let Ok(v) = consumer.pop() {
        samples.push(v);
    }
    if failed.load(Ordering::Acquire) || cancel.load(Ordering::Acquire) {
        return Err("Room measurement interrupted.".into());
    }
    // Discard startup and shutdown; do not interpret driver startup as acoustic response.
    let samples = samples
        .get(48000..samples.len().saturating_sub(12000))
        .ok_or("Insufficient microphone capture.")?;
    let measured = probe.analyze(samples, calibration.as_ref()).map_err(|e| {
        format!("Unusable microphone response: {e}. Check level, noise and channel selection.")
    })?;
    let text = measured
        .points()
        .iter()
        .map(|p| format!("{} {}\n", p.hz, p.db))
        .collect::<String>();
    Ok(json!({"version":1,"room_measurement":{"text":text,"source":"microphone_multisine_v1","sample_rate":48000,"peak_dbfs":-30,"input":v["input"],"output":v["output"],"input_channel":ich,"output_channel":och,"calibrated":calibration.is_some()}}).to_string())
}
/// Generic bridge extension. The service is shared per process, never activated by inspection.
pub fn editor_reply(
    profile: &PlaybackProfile,
    rate: Option<u32>,
    request: Option<&str>,
) -> Result<Option<String>, String> {
    editor_reply_with_quiet(profile, rate, request, || Ok(()))
}
/// Extend the profile bridge while keeping audio retirement inside capture ownership.
pub fn editor_reply_with_quiet(
    profile: &PlaybackProfile,
    rate: Option<u32>,
    request: Option<&str>,
    quiet: impl FnOnce() -> Result<(), String>,
) -> Result<Option<String>, String> {
    let Some(request) = request else {
        return Ok(None);
    };
    if request.len() > MAX_EDITOR_REQUEST_BYTES {
        return Err("Profile operation is too large.".into());
    }
    let v: Value = serde_json::from_str(request).map_err(|e| e.to_string())?;
    if !matches!(
        v["action"].as_str(),
        Some("room_devices" | "room_capture" | "room_cancel")
    ) {
        return Ok(None);
    }
    if rate.is_some() {
        return Err("Measurement and response inspection are exclusive.".into());
    }
    profile.validate()?;
    shared().reply_with_quiet(request, quiet).map(Some)
}

fn shared() -> &'static Service {
    static SERVICE: OnceLock<Service> = OnceLock::new();
    SERVICE.get_or_init(Service::default)
}
/// Refuse new music while this process owns a microphone measurement.
pub fn admit_playback() -> Result<(), String> {
    if shared()
        .active
        .lock()
        .map_err(|_| "Capture state unavailable.")?
        .is_some()
    {
        Err("Finish or cancel the room measurement before starting music.".into())
    } else {
        Ok(())
    }
}

/// Allow a host to stop music before an explicitly requested test sound.
pub fn capture_requested(request: Option<&str>) -> Result<bool, String> {
    let Some(request) = request else {
        return Ok(false);
    };
    if request.len() > MAX_EDITOR_REQUEST_BYTES {
        return Err("Profile operation is too large.".into());
    }
    let v: Value = serde_json::from_str(request).map_err(|e| e.to_string())?;
    Ok(v["action"] == "room_capture")
}
#[cfg(test)]
#[path = "room_capture_tests.rs"]
mod tests;
