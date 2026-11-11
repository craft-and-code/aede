//! Explicit bounded microphone acquisition, shared by native hosts; no automatic test sound.
mod capture_clock;
mod device;
mod ownership;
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
    ownership: Mutex<ownership::Ownership>,
}
struct Lease<'a>(&'a Service);
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        if let Ok(mut ownership) = self.0.ownership.lock() {
            ownership.finish();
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
            Some("room_devices") => vec!["action"],
            Some("room_cancel") => vec!["action", "request_id"],
            Some("room_capture") => vec![
                "action",
                "request_id",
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
        let id = v
            .get("request_id")
            .map(|v| {
                v.as_str()
                    .filter(|id| {
                        !id.is_empty()
                            && id.len() <= 128
                            && id
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                    })
                    .map(str::to_owned)
                    .ok_or("Invalid measurement request ID.")
            })
            .transpose()?;
        match v["action"].as_str() {
            Some("room_devices") => {
                Ok(json!({"version":1,"room_devices":device::devices()?}).to_string())
            }
            Some("room_cancel") => {
                let cancelled = self
                    .ownership
                    .lock()
                    .map_err(|_| "Capture state unavailable.")?
                    .cancel(id.as_deref())?;
                Ok(json!({"version":1,"cancelled":cancelled,"request_id":id}).to_string())
            }
            Some("room_capture") => {
                let cancel = self
                    .ownership
                    .lock()
                    .map_err(|_| "Capture state unavailable.")?
                    .claim(id)?;
                let _lease = Lease(self);
                let settings = Settings::parse(&v)?;
                let probe = Probe::new();
                if let Some(calibration) = &settings.calibration {
                    probe
                        .validate_calibration(calibration)
                        .map_err(|e| format!("Invalid microphone calibration: {e}."))?;
                }
                if cancel.load(Ordering::Acquire) {
                    return Err("Room measurement cancelled.".into());
                }
                quiet()?;
                if cancel.load(Ordering::Acquire) {
                    return Err("Room measurement cancelled.".into());
                }
                capture(settings, cancel, probe)
            }
            _ => Err("Unknown measurement operation.".into()),
        }
    }
}
struct Settings<'a> {
    input: &'a str,
    output: &'a str,
    ich: usize,
    och: usize,
    calibration: Option<Measurement>,
}
impl<'a> Settings<'a> {
    fn parse(v: &'a Value) -> Result<Self, String> {
        let channel = |key: &str, max: usize| {
            v[key]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n < max)
                .ok_or_else(|| "Invalid measurement channel.".to_owned())
        };
        let device = |key: &str| {
            v[key]
                .as_str()
                .filter(|id| !id.is_empty() && id.len() <= 2048)
                .ok_or_else(|| "Select an explicit measurement device.".to_owned())
        };
        let calibration = v
            .get("calibration")
            .filter(|v| !v.is_null())
            .map(|v| {
                Measurement::parse(v.as_str().ok_or("Invalid microphone calibration.")?)
                    .map_err(|e| e.to_string())
            })
            .transpose()?;
        Ok(Self {
            input: device("input")?,
            output: device("output")?,
            ich: channel("input_channel", 8)?,
            och: channel("output_channel", 2)?,
            calibration,
        })
    }
}
fn capture(
    settings: Settings<'_>,
    cancel: Arc<AtomicBool>,
    probe: Probe,
) -> Result<String, String> {
    let Settings {
        input: input_id,
        output: output_id,
        ich,
        och,
        calibration,
    } = settings;
    let (input, ic) = device::select(input_id, true, ich)?;
    let (output, oc) = device::select(output_id, false, och)?;
    let failed = Arc::new(AtomicBool::new(false));
    let (producer, mut consumer) = rtrb::RingBuffer::new(capture_clock::QUEUE_FRAMES);
    let (block_producer, mut blocks) = rtrb::RingBuffer::new(256);
    let istream = streams::input(&input, &ic, ich, producer, block_producer, failed.clone())?;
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
    let mut clock = capture_clock::Clock::default();
    while start.elapsed() < Duration::from_secs(4) {
        if cancel.load(Ordering::Acquire) {
            return Err("Room measurement cancelled.".into());
        }
        if failed.load(Ordering::Acquire) {
            return Err("Microphone clipping, queue overflow or device discontinuity invalidated the measurement.".into());
        }
        clock.collect(&mut consumer, &mut blocks, &mut samples)?;
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(ostream);
    istream
        .pause()
        .map_err(|e| format!("Cannot finalize microphone capture: {e}."))?;
    let end = istream.now();
    drop(istream);
    clock.collect(&mut consumer, &mut blocks, &mut samples)?;
    if failed.load(Ordering::Acquire) || cancel.load(Ordering::Acquire) {
        return Err("Room measurement interrupted.".into());
    }
    clock.finish(end, &consumer)?;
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
    publish(
        &cancel,
        json!({"version":1,"room_measurement":{"text":text,"source":"microphone_multisine_v1","sample_rate":48000,"peak_dbfs":-30,"input":input_id,"output":output_id,"input_channel":ich,"output_channel":och,"calibrated":calibration.is_some()}}),
    )
}
fn publish(cancel: &AtomicBool, value: Value) -> Result<String, String> {
    let reply = value.to_string();
    if cancel.load(Ordering::Acquire) {
        return Err("Room measurement cancelled.".into());
    }
    Ok(reply)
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
        .ownership
        .lock()
        .map_err(|_| "Capture state unavailable.")?
        .is_active()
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
