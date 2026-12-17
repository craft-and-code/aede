//! Explicit USB DAC selection and verified HAL lease. No default-device fallback.
use super::{
    api::{self, Property},
    format::{Description, Plan, Ranged, Target, select},
    lease::{Backend, Lease},
};

#[cfg(feature = "device-events")]
use crate::device_events::{DuetPilot, PcmClockWarmup};
#[cfg(feature = "device-events")]
use std::{collections::BTreeMap, time::Instant};
use std::{
    sync::{Mutex, MutexGuard},
    time::Duration,
};

// Serialize the read/free -> take -> read/owned sequence within this process.
// HAL ownership is PID-scoped; this also refuses a second session in the PID.
static PREPARATION: Mutex<()> = Mutex::new(());
static RETIRED: Mutex<Vec<u32>> = Mutex::new(Vec::new());
#[cfg(feature = "device-events")]
static PCM_SETTLING: Mutex<BTreeMap<u32, ClockWarmup>> = Mutex::new(BTreeMap::new());

#[cfg(feature = "device-events")]
struct ClockWarmup {
    rate: u32,
    deadline: Instant,
    pilot: Option<DuetPilot>,
}
pub(super) fn control_guard() -> Result<MutexGuard<'static, ()>, String> {
    PREPARATION
        .lock()
        .map_err(|_| "CoreAudio DoP preparation is poisoned".into())
}
pub(super) fn retire(device: u32) -> Result<(), String> {
    let mut retired = RETIRED
        .lock()
        .map_err(|_| "DoP retired-device state is poisoned")?;
    if retired.len() >= 1024 {
        return Err("the DoP retired-device budget is exhausted".into());
    }
    if !retired.contains(&device) {
        retired.push(device);
    }
    Ok(())
}

fn available_device(uid: &str) -> Result<u32, String> {
    let device = api::resolve(uid)?;
    let retired = RETIRED
        .lock()
        .map_err(|_| "DoP retired-device state is poisoned")?;
    if retired.len() >= 1024 || retired.contains(&device) {
        return Err(
            "this DAC had a failed DoP deregistration; restart the process before reuse".into(),
        );
    }
    Ok(device)
}

#[cfg(feature = "device-events")]
fn admit_shared_clock(rate: u32, owner: Option<i32>) -> Result<(), String> {
    if !(8000..=384000).contains(&rate) {
        return Err("invalid shared PCM clock".into());
    }
    if owner.is_some_and(|pid| pid != -1) {
        return Err("the PCM clock belongs to an exclusive audio session".into());
    }
    Ok(())
}

/// Shared PCM changes only the nominal clock; no exclusive lease or hardware gain is taken.
#[cfg(feature = "device-events")]
pub(crate) fn prepare_pcm_clock(
    uid: &str,
    rate: u32,
    can_warm_up: bool,
) -> Result<PcmClockWarmup, String> {
    admit_shared_clock(rate, None)?;
    let _guard = control_guard()?;
    let device = available_device(uid)?;
    let hog = Property::global(b"oink");
    admit_shared_clock(
        rate,
        api::has(device, hog)
            .then(|| api::get(device, hog))
            .transpose()?,
    )?;
    let clock = Property::global(b"nsrt");
    if !can_warm_up && is_duet_3(uid) {
        admit_unprimed_duet_clock(api::get(device, clock)?, rate)?;
    }
    let previous = api::set_confirmed(device, clock, f64::from(rate))
        .map_err(|error| format!("CoreAudio PCM clock preparation: {error}"))?;
    let mut settling = PCM_SETTLING
        .lock()
        .map_err(|_| "CoreAudio PCM settling state is poisoned")?;
    Ok(pcm_clock_settling(
        &mut settling,
        device,
        uid,
        previous,
        rate,
        Instant::now(),
    ))
}

#[cfg(feature = "device-events")]
fn is_duet_3(uid: &str) -> bool {
    uid.starts_with("AppleUSBAudioEngine:Apogee Electronics Corp:Duet 3:")
}

#[cfg(feature = "device-events")]
pub(crate) fn pcm_eof_silence(uid: &str, rate: u32) -> Duration {
    if matches!(rate, 44_100 | 96_000) && is_duet_3(uid) {
        // Duet 3 loopback can replay 250 ms-old PCM at either clock on stream stop.
        // Supply zeros through that interval, with margin for callback timing.
        Duration::from_millis(270)
    } else {
        Duration::ZERO
    }
}

#[cfg(feature = "device-events")]
fn admit_unprimed_duet_clock(before: f64, after: u32) -> Result<(), String> {
    if duet_pcm_warmup(before, after).is_some() {
        return Err("The selected PCM clock transition requires device warmup.".into());
    }
    Ok(())
}

#[cfg(feature = "device-events")]
fn duet_pcm_warmup(before: f64, after: u32) -> Option<(u64, bool)> {
    // Duet 3 can shift its analogue programme several seconds after this HAL
    // notification. The nominal/actual readings already match by then.
    match (before, after) {
        (48_000., 96_000) => Some((6, false)),
        (96_000., 44_100) => Some((2, true)),
        (96_000., 48_000) => Some((6, true)),
        _ => None,
    }
}

#[cfg(feature = "device-events")]
fn pcm_clock_settling(
    deadlines: &mut BTreeMap<u32, ClockWarmup>,
    device: u32,
    uid: &str,
    before: f64,
    after: u32,
    now: Instant,
) -> PcmClockWarmup {
    deadlines.retain(|_, warmup| match &warmup.pilot {
        Some(pilot) => !pilot.complete(),
        None => warmup.deadline > now,
    });
    if !is_duet_3(uid) {
        deadlines.remove(&device);
        return PcmClockWarmup::None;
    }
    if let Some((seconds, uses_pilot)) = duet_pcm_warmup(before, after) {
        let duration = Duration::from_secs(seconds);
        deadlines.insert(
            device,
            ClockWarmup {
                rate: after,
                deadline: now + duration,
                pilot: uses_pilot.then(|| DuetPilot::new(duration)),
            },
        );
    } else if before != f64::from(after) {
        deadlines.remove(&device);
    }
    // A same-clock replacement inherits the silence deadline. A pilot interrupted
    // by mute or retirement remains pending until a complete sequence was emitted.
    let Some(warmup) = deadlines.get(&device).filter(|warmup| warmup.rate == after) else {
        return PcmClockWarmup::None;
    };
    let silence = warmup.deadline.saturating_duration_since(now);
    match &warmup.pilot {
        Some(pilot) => PcmClockWarmup::DuetPilot {
            silence,
            pilot: pilot.clone(),
        },
        None => PcmClockWarmup::Silence(silence),
    }
}

pub(super) struct HalDevice {
    pub device: u32,
    pub stream: u32,
    uid: String,
    channels: usize,
    pcm: bool,
    pub input: bool,
}
pub(super) struct Prepared {
    pub lease: Lease<HalDevice>,
    pub plan: Plan,
    pub frame_limit: usize,
    pub tail: Duration,
    pub watched: Vec<(u32, Property)>,
}

fn streams(device: u32, scope: u32) -> Result<Vec<u32>, String> {
    api::list(
        device,
        Property {
            selector: u32::from_be_bytes(*b"stm#"),
            scope,
            element: 0,
        },
    )
}

pub(super) fn prepare(
    uid: &str,
    format: Target,
    current: &impl Fn() -> Result<(), String>,
) -> Result<Prepared, String> {
    let _guard = control_guard()?;
    current()?;
    let device = available_device(uid)?;
    let output = streams(device, api::OUTPUT)?;
    let [stream] = output.as_slice() else {
        return Err("DoP requires one explicitly ordered output stream".into());
    };
    let backend = HalDevice {
        device,
        stream: *stream,
        uid: uid.into(),
        channels: format.channels(),
        pcm: format.is_pcm(),
        input: !streams(device, api::INPUT)?.is_empty(),
    };
    backend.health()?;
    let physical: Vec<Ranged> = api::list(*stream, Property::global(b"pfta"))?;
    let virtual_formats: Vec<Ranged> = api::list(*stream, Property::global(b"sfma"))?;
    let plan = select(&physical, &virtual_formats, format)?;
    let pid = i32::try_from(std::process::id())
        .map_err(|_| "process ID is outside CoreAudio's PID type")?;
    let lease = Lease::acquire(backend, plan, pid, current)?;
    let geometry: Result<(usize, Duration), String> = (|| {
        let frames = api::get::<u32>(device, Property::global(b"fsiz"))?;
        if frames == 0 || frames > 16384 {
            return Err("DoP hardware buffer size is outside the bounded profile".into());
        }
        let safety = api::get::<u32>(device, Property::output(b"saft", 0))?;
        let device_latency = api::get::<u32>(device, Property::output(b"ltnc", 0))?;
        let stream_latency = api::get::<u32>(*stream, Property::global(b"ltnc"))?;
        let tail = u64::from(frames) * 2
            + u64::from(safety)
            + u64::from(device_latency)
            + u64::from(stream_latency);
        if tail > u64::from(format.rate()) * 2 {
            return Err("DoP hardware latency exceeds its bounded drain profile".into());
        }
        Ok((
            frames as usize,
            Duration::from_secs_f64(tail as f64 / f64::from(format.rate())),
        ))
    })();
    let (lease, (frame_limit, tail)) = lease.checked(geometry)?;
    let mut watched = vec![
        (device, Property::global(b"oink")),
        (device, Property::global(b"nsrt")),
        (device, Property::global(b"livn")),
        (device, Property::global(b"uid ")),
        (device, Property::global(b"tran")),
        (device, Property::global(b"fsiz")),
        (device, Property::output(b"stm#", 0)),
        (device, Property::output(b"dch2", 0)),
        (*stream, Property::global(b"pft ")),
        (*stream, Property::global(b"sfmt")),
        (*stream, Property::global(b"schn")),
    ];
    if format.is_pcm() {
        watched.push((
            device,
            Property {
                selector: u32::from_be_bytes(*b"stm#"),
                scope: api::INPUT,
                element: 0,
            },
        ));
    }
    // DoP payload bits cannot survive device attenuation/muting. PCM owns no
    // device volume: the user's existing hardware listening controls remain live.
    if !format.is_pcm() {
        for element in 0..=format.channels() as u32 {
            for selector in [b"volm", b"mute"] {
                let address = Property::output(selector, element);
                if api::has(device, address) {
                    watched.push((device, address));
                }
            }
        }
    }
    Ok(Prepared {
        lease,
        plan,
        frame_limit,
        tail,
        watched,
    })
}

// The callback still owns one interleaved output buffer. PCM can explicitly
// disable one independent input stream for its own IOProc; DoP stays output-only.
fn dedicated_streams(outputs: &[u32], inputs: &[u32], selected: u32, pcm: bool) -> bool {
    outputs == [selected]
        && (inputs.is_empty() || pcm && inputs.len() == 1 && !inputs.contains(&selected))
}
fn dedicated_output(device: u32, stream: u32, pcm: bool) -> Result<bool, String> {
    Ok(dedicated_streams(
        &streams(device, api::OUTPUT)?,
        &streams(device, api::INPUT)?,
        stream,
        pcm,
    ) && api::get::<u32>(stream, Property::global(b"sdir"))? == 0
        && api::get::<u32>(stream, Property::global(b"schn"))? == 1
        && api::get::<u32>(stream, Property::global(b"sact"))? == 1)
}

fn admit_controls(pcm: bool, volume: Option<f32>, mute: Option<u32>) -> Result<(), String> {
    if volume.is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v))
        || mute.is_some_and(|m| m > 1)
    {
        return Err("native output device controls returned invalid values".into());
    }
    if !pcm && volume.is_some_and(|v| v != 1.0) {
        return Err(
            "DoP requires unity device gain; the existing system control was preserved".into(),
        );
    }
    if !pcm && mute.is_some_and(|m| m != 0) {
        return Err(
            "DoP requires an unmuted hardware route; the existing system control was preserved"
                .into(),
        );
    }
    Ok(())
}

impl Backend for HalDevice {
    fn hog(&self) -> Result<i32, String> {
        api::get(self.device, Property::global(b"oink"))
    }
    fn set_hog(&mut self, value: i32) -> Result<(), String> {
        api::set(self.device, Property::global(b"oink"), value)
    }
    fn rate(&self) -> Result<f64, String> {
        api::get(self.device, Property::global(b"nsrt"))
    }
    fn set_rate(&mut self, value: f64) -> Result<(), String> {
        api::set_confirmed(self.device, Property::global(b"nsrt"), value).map(|_| ())
    }
    fn physical(&self) -> Result<Description, String> {
        api::get(self.stream, Property::global(b"pft "))
    }
    fn set_physical(&mut self, value: Description) -> Result<(), String> {
        api::set_confirmed(self.stream, Property::global(b"pft "), value).map(|_| ())
    }
    fn virtual_format(&self) -> Result<Description, String> {
        api::get(self.stream, Property::global(b"sfmt"))
    }
    fn set_virtual(&mut self, value: Description) -> Result<(), String> {
        api::set_confirmed(self.stream, Property::global(b"sfmt"), value).map(|_| ())
    }
    fn health(&self) -> Result<(), String> {
        if api::get::<u32>(self.device, Property::global(b"livn"))? != 1
            || api::string(self.device, Property::global(b"uid "))? != self.uid
        {
            return Err("the explicitly selected DAC disappeared or changed identity".into());
        }
        if api::get::<u32>(self.device, Property::global(b"tran"))? != u32::from_be_bytes(*b"usb ")
        {
            return Err("the initial CoreAudio DoP profile requires a physical USB DAC".into());
        }
        if !dedicated_output(self.device, self.stream, self.pcm)?
            || streams(self.device, api::INPUT)?.is_empty() == self.input
        {
            return Err(
                "native output requires one ordered active stream and a supported input topology"
                    .into(),
            );
        }
        if self.channels == 2
            && api::list::<u32>(self.device, Property::output(b"dch2", 0))? != [1, 2]
        {
            return Err(
                "DoP needs verified front-left/front-right hardware channel association".into(),
            );
        }
        for element in 0..=self.channels as u32 {
            let volume = Property::output(b"volm", element);
            let mute = Property::output(b"mute", element);
            admit_controls(
                self.pcm,
                api::has(self.device, volume)
                    .then(|| api::get::<f32>(self.device, volume))
                    .transpose()?,
                api::has(self.device, mute)
                    .then(|| api::get::<u32>(self.device, mute))
                    .transpose()?,
            )?;
        }
        Ok(())
    }
}

/// Read-only inventory. A listed device is not a qualified DoP route.
pub(crate) fn inventory() -> Result<Vec<(String, String)>, String> {
    inventory_for(false)
}
/// Read only route facts before an integer queue acquires native ownership.
#[cfg(feature = "integer-output")]
pub(crate) fn check_integer_device(uid: &str) -> Result<(), String> {
    let device = api::resolve(uid)?;
    let output = streams(device, api::OUTPUT)?;
    let [stream] = output.as_slice() else {
        return Err("DoP requires one explicitly ordered output stream".into());
    };
    HalDevice {
        device,
        stream: *stream,
        uid: uid.into(),
        // Source-specific channel association and per-channel controls are checked on preparation.
        channels: 0,
        pcm: true,
        input: !streams(device, api::INPUT)?.is_empty(),
    }
    .health()
}
/// Exclude structural refusals already known without a source, lease or callback.
#[cfg(feature = "integer-output")]
pub(crate) fn integer_inventory() -> Result<Vec<(String, String)>, String> {
    inventory_for(true)
}
fn inventory_for(dedicated: bool) -> Result<Vec<(String, String)>, String> {
    let mut result = Vec::new();
    for id in api::ids()? {
        let output = streams(id, api::OUTPUT)?;
        if output.is_empty() {
            continue;
        }
        if dedicated {
            let [stream] = output.as_slice() else {
                continue;
            };
            if api::get::<u32>(id, Property::global(b"livn"))? != 1
                || api::get::<u32>(id, Property::global(b"tran"))? != u32::from_be_bytes(*b"usb ")
                || !dedicated_output(id, *stream, true)?
            {
                continue;
            }
        }
        result.push((
            api::string(id, Property::global(b"uid "))?,
            api::string(id, Property::global(b"lnam"))?,
        ));
    }
    result.sort();
    Ok(result)
}

#[cfg(test)]
#[path = "device_tests.rs"]
mod tests;
