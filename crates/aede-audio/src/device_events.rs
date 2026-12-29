//! CPAL notification policy shared by all native output adapters.
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Device preparation for the new native PCM stream, before source frames are consumed.
#[derive(Clone, Debug, Default)]
pub enum PcmClockWarmup {
    #[default]
    None,
    Silence(Duration),
    DuetPilot {
        silence: Duration,
        pilot: DuetPilot,
    },
}

impl PcmClockWarmup {
    pub fn duration(&self) -> Duration {
        match *self {
            Self::None => Duration::ZERO,
            Self::Silence(duration)
            | Self::DuetPilot {
                silence: duration, ..
            } => duration,
        }
    }
}

/// One Duet clock change awaiting a continuous pilot from a native PCM stream.
#[derive(Clone, Debug)]
pub struct DuetPilot {
    duration: Duration,
    complete: Arc<AtomicBool>,
}

impl DuetPilot {
    pub fn new(duration: Duration) -> Self {
        Self {
            duration,
            complete: Arc::default(),
        }
    }

    pub fn duration(&self) -> Duration {
        self.duration
    }

    /// A callback may acknowledge the pilot after handing off its final frame.
    pub fn mark_complete(&self) {
        self.complete.store(true, Ordering::Release);
    }

    #[cfg(all(
        target_os = "macos",
        any(feature = "dop-output", feature = "integer-output")
    ))]
    pub(crate) fn complete(&self) -> bool {
        self.complete.load(Ordering::Acquire)
    }
}

/// Recoverable driver deadline/reroute notifications leave the live stream usable.
/// This classification never clears a previously latched terminal stream failure.
pub fn recoverable(kind: cpal::ErrorKind) -> bool {
    matches!(kind, cpal::ErrorKind::Xrun | cpal::ErrorKind::DeviceChanged)
}

/// Confirm an ordinary PCM clock before creating its AudioUnit on macOS.
/// Reuses native HAL notification/readback rather than CPAL's rate-event timeout.
/// Does not acquire an exclusive lease or write hardware gain/mute. Other
/// hosts retain CPAL's own clock preparation. Original-bit routes use their lease.
#[cfg(any(feature = "dop-output", feature = "integer-output"))]
pub fn prepare_pcm_clock(device: &cpal::Device, rate: u32) -> Result<(), String> {
    prepare_pcm_clock_with_settling(device, rate).map(|_| ())
}

/// Confirm the PCM clock and return the remaining qualified settling interval.
/// The caller can supply silence without consuming source audio during this interval.
#[cfg(any(feature = "dop-output", feature = "integer-output"))]
pub fn prepare_pcm_clock_with_settling(
    device: &cpal::Device,
    rate: u32,
) -> Result<std::time::Duration, String> {
    prepare_pcm_clock_with_warmup(device, rate).map(|warmup| match warmup {
        PcmClockWarmup::Silence(duration) => duration,
        _ => Duration::ZERO,
    })
}

/// Confirm the clock and report the qualified warmup for the destination.
#[cfg(any(feature = "dop-output", feature = "integer-output"))]
pub fn prepare_pcm_clock_with_warmup(
    device: &cpal::Device,
    rate: u32,
) -> Result<PcmClockWarmup, String> {
    prepare_pcm_clock_for_stream(device, rate, true)
}

/// The minimal player can negotiate automatically only where it can start
/// without emitting a device-specific warmup sequence.
#[cfg(feature = "output")]
pub(crate) fn prepare_automatic_pcm_clock(device: &cpal::Device, rate: u32) -> Result<(), String> {
    prepare_pcm_clock_for_stream(device, rate, false).map(|_| ())
}

#[cfg(any(feature = "dop-output", feature = "integer-output"))]
fn prepare_pcm_clock_for_stream(
    device: &cpal::Device,
    rate: u32,
    can_warm_up: bool,
) -> Result<PcmClockWarmup, String> {
    #[cfg(target_os = "macos")]
    {
        use cpal::traits::DeviceTrait;
        let id = device.id().map_err(|error| error.to_string())?.to_string();
        let uid = id
            .strip_prefix("coreaudio:")
            .ok_or("invalid CoreAudio device identity")?;
        crate::native_output::coreaudio::prepare_pcm_clock(uid, rate, can_warm_up)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (device, rate, can_warm_up);
        Ok(PcmClockWarmup::None)
    }
}

/// Additional zero output before retiring a qualified device at natural PCM EOF.
#[cfg(any(feature = "dop-output", feature = "integer-output"))]
pub fn pcm_eof_silence(device: &cpal::Device, rate: u32) -> Duration {
    #[cfg(target_os = "macos")]
    {
        use cpal::traits::DeviceTrait;
        let Ok(id) = device.id() else {
            return Duration::ZERO;
        };
        id.to_string()
            .strip_prefix("coreaudio:")
            .map(|uid| crate::native_output::coreaudio::pcm_eof_silence(uid, rate))
            .unwrap_or_default()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (device, rate);
        Duration::ZERO
    }
}

/// Negotiate the actual stereo/mono clock. Explicit rates never fall back silently.
pub fn pcm_configuration(
    device: &cpal::Device,
    requested: Option<u32>,
    required: bool,
) -> Result<cpal::SupportedStreamConfig, String> {
    use cpal::traits::DeviceTrait;
    if requested.is_some_and(|r| !(8000..=384000).contains(&r)) {
        return Err("Unsupported requested PCM clock.".into());
    }
    let default = device.default_output_config().map_err(|e| e.to_string())?;
    let rate = requested.unwrap_or(default.sample_rate());
    let preferred = if default.sample_rate() == rate
        && (1..=2).contains(&default.channels())
        && pcm_precision_bits(default.sample_format()) > 0
    {
        Some(default)
    } else {
        match device.supported_output_configs() {
            Ok(configs) => configs
                .filter(|c| {
                    (1..=2).contains(&c.channels()) && pcm_precision_bits(c.sample_format()) > 0
                })
                .filter_map(|c| c.try_with_sample_rate(rate))
                .max_by_key(|c| {
                    (
                        c.channels() == 2,
                        c.sample_format() == default.sample_format(),
                    )
                }),
            Err(error) if required => return Err(error.to_string()),
            Err(_) => None,
        }
    };
    choose_pcm_clock(default, preferred, required || requested.is_none())
}
/// Prefer original-width/7.1 PCM, with stereo/mono fallback and no synthesized surround.
/// Stereo may use the first pair of a wider interface; callers silence unused channels.
/// Optional clocks may adapt to the device; explicit required clocks never fall back.
pub fn pcm_configuration_for_source(
    device: &cpal::Device,
    source_channels: u16,
    requested: Option<u32>,
    required: bool,
) -> Result<cpal::SupportedStreamConfig, String> {
    use cpal::traits::DeviceTrait;
    if !(1..=8).contains(&source_channels) {
        return Err("Unsupported source channel count.".into());
    }
    if source_channels > 2 {
        let default = device.default_output_config().map_err(|e| e.to_string())?;
        let rate = requested.unwrap_or(default.sample_rate());
        if !(8000..=384000).contains(&rate) {
            return Err("Unsupported requested PCM clock.".into());
        }
        let configs: Vec<_> = device
            .supported_output_configs()
            .map_err(|e| e.to_string())?
            .collect();
        for clock in [
            Some(rate),
            (!required && rate != default.sample_rate()).then_some(default.sample_rate()),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(config) = source_configuration(
                configs.clone(),
                source_channels,
                clock,
                default.sample_format(),
            ) {
                return Ok(config);
            }
            if let Some(config) =
                source_configuration(configs.clone(), 8, clock, default.sample_format())
            {
                return Ok(config);
            }
        }
    }
    let compact = pcm_configuration(device, requested, required);
    if source_channels > 2
        || compact
            .as_ref()
            .is_ok_and(|config| source_channels == 1 || config.channels() == 2)
    {
        return compact;
    }

    // A mono default can hide a usable stereo format or a wider front pair.
    let replacement = (|| {
        let default = device.default_output_config().map_err(|e| e.to_string())?;
        let configs = device
            .supported_output_configs()
            .map_err(|e| e.to_string())?;
        let mono_clock = compact.as_ref().ok().map(|config| config.sample_rate());
        Ok(stereo_replacement(
            default, configs, mono_clock, requested, required,
        ))
    })();
    match replacement {
        Ok(Some(config)) => Ok(config),
        Err(error) if compact.is_err() => Err(error),
        _ => compact,
    }
}
fn stereo_replacement(
    default: cpal::SupportedStreamConfig,
    configs: impl IntoIterator<Item = cpal::SupportedStreamConfigRange>,
    mono_clock: Option<u32>,
    requested: Option<u32>,
    required: bool,
) -> Option<cpal::SupportedStreamConfig> {
    let configs: Vec<_> = configs.into_iter().collect();
    mono_clock
        .and_then(|clock| {
            source_configuration(configs.iter().cloned(), 2, clock, default.sample_format())
        })
        .or_else(|| padded_stereo_configuration(default, configs, requested, required))
}
fn padded_stereo_configuration(
    default: cpal::SupportedStreamConfig,
    configs: impl IntoIterator<Item = cpal::SupportedStreamConfigRange>,
    requested: Option<u32>,
    required: bool,
) -> Option<cpal::SupportedStreamConfig> {
    let rate = requested.unwrap_or(default.sample_rate());
    if !(8000..=384000).contains(&rate) {
        return None;
    }
    let config = configs
        .into_iter()
        .filter(|c| (3..=8).contains(&c.channels()) && pcm_precision_bits(c.sample_format()) > 0)
        .filter_map(|c| c.try_with_sample_rate(rate))
        .max_by_key(|c| {
            (
                std::cmp::Reverse(c.channels()),
                c.sample_format() == default.sample_format(),
                c.sample_format() == cpal::SampleFormat::F32,
            )
        });
    config.or_else(|| {
        (!required
            && (3..=8).contains(&default.channels())
            && pcm_precision_bits(default.sample_format()) > 0
            && (8000..=384000).contains(&default.sample_rate()))
        .then_some(default)
    })
}
fn source_configuration(
    configs: impl IntoIterator<Item = cpal::SupportedStreamConfigRange>,
    channels: u16,
    rate: u32,
    preferred: cpal::SampleFormat,
) -> Option<cpal::SupportedStreamConfig> {
    if !(8000..=384000).contains(&rate) {
        return None;
    }
    configs
        .into_iter()
        .filter(|c| c.channels() == channels && pcm_precision_bits(c.sample_format()) > 0)
        .filter_map(|c| c.try_with_sample_rate(rate))
        .max_by_key(|c| {
            (
                c.sample_format() == preferred,
                c.sample_format() == cpal::SampleFormat::F32,
            )
        })
}
/// Pure admission, also used by host conformance tests without opening hardware.
pub fn choose_pcm_clock(
    default: cpal::SupportedStreamConfig,
    preferred: Option<cpal::SupportedStreamConfig>,
    required: bool,
) -> Result<cpal::SupportedStreamConfig, String> {
    let config = match preferred {
        Some(c) => c,
        None if !required => default,
        None => return Err("The device does not support the requested PCM clock.".into()),
    };
    if !(1..=2).contains(&config.channels())
        || !(8000..=384000).contains(&config.sample_rate())
        || pcm_precision_bits(config.sample_format()) == 0
    {
        return Err("Unsupported output format.".into());
    }
    Ok(config)
}
/// Significant PCM precision, distinct from integer container size or float exponent bits.
/// Original integer/DoP routes do not use this floating-point output admission.
pub fn pcm_precision_bits(format: cpal::SampleFormat) -> u16 {
    match format {
        cpal::SampleFormat::F32 => f32::MANTISSA_DIGITS as u16,
        cpal::SampleFormat::F64 => f64::MANTISSA_DIGITS as u16,
        f if f.is_int() || f.is_uint() => f.bits_per_sample() as u16,
        _ => 0,
    }
}
/// Preserve the admitted clock and source width/precision before opening an optical PCM output.
/// Wider devices are zero-padded by the caller; an insufficient fallback is never opened.
pub fn pcm_configuration_preserving_source(
    device: &cpal::Device,
    source_channels: u16,
    requested: Option<u32>,
    required: bool,
    minimum_bits: u16,
) -> Result<cpal::SupportedStreamConfig, String> {
    source_precision_configuration(
        device,
        source_channels,
        requested,
        required,
        minimum_bits,
        false,
    )
}
/// Explicit opt-in for a rendered stereo mix when no native-width output preserves precision.
/// The returned configuration always retains the selected clock and minimum precision.
pub fn pcm_configuration_adapting_source(
    device: &cpal::Device,
    source_channels: u16,
    requested: Option<u32>,
    required: bool,
    minimum_bits: u16,
) -> Result<cpal::SupportedStreamConfig, String> {
    source_precision_configuration(
        device,
        source_channels,
        requested,
        required,
        minimum_bits,
        true,
    )
}
fn source_precision_configuration(
    device: &cpal::Device,
    source_channels: u16,
    requested: Option<u32>,
    required: bool,
    minimum_bits: u16,
    stereo_fallback: bool,
) -> Result<cpal::SupportedStreamConfig, String> {
    use cpal::traits::DeviceTrait;
    if !(1..=64).contains(&minimum_bits) {
        return Err("Unsupported source PCM precision.".into());
    }
    let chosen = pcm_configuration_for_source(device, source_channels, requested, required)
        .or_else(|error| {
            if stereo_fallback && (3..=8).contains(&source_channels) {
                // A stereo programme may use the front pair of a wider interface.
                pcm_configuration_for_source(device, 2, requested, required)
            } else {
                Err(error)
            }
        })?;
    if preserves_source(chosen, source_channels, minimum_bits) {
        return Ok(chosen);
    }
    let configs = device
        .supported_output_configs()
        .map_err(|e| e.to_string())?;
    let result = if stereo_fallback {
        precision_configuration_adapting_channels(chosen, configs, source_channels, minimum_bits)
    } else {
        precision_configuration(chosen, configs, source_channels, minimum_bits)
    };
    result.ok_or_else(|| format!("The output cannot preserve the source PCM format: {} Hz, {source_channels} channels, at least {minimum_bits} significant bits{}.", chosen.sample_rate(), if stereo_fallback { ", including a stereo adaptation" } else { "" }))
}
fn preserves_source(config: cpal::SupportedStreamConfig, channels: u16, bits: u16) -> bool {
    config.channels() >= channels && pcm_precision_bits(config.sample_format()) >= bits
}
fn precision_configuration_adapting_channels(
    chosen: cpal::SupportedStreamConfig,
    configs: impl IntoIterator<Item = cpal::SupportedStreamConfigRange>,
    source_channels: u16,
    minimum_bits: u16,
) -> Option<cpal::SupportedStreamConfig> {
    let configs: Vec<_> = configs.into_iter().collect();
    precision_configuration(
        chosen,
        configs.iter().cloned(),
        source_channels,
        minimum_bits,
    )
    .or_else(|| {
        if source_channels <= 2 {
            return None;
        }
        let stereo = source_configuration(
            configs.iter().cloned(),
            2,
            chosen.sample_rate(),
            chosen.sample_format(),
        )
        .or_else(|| {
            padded_stereo_configuration(
                chosen,
                configs.iter().cloned(),
                Some(chosen.sample_rate()),
                true,
            )
        })?;
        precision_configuration(stereo, configs, 2, minimum_bits)
    })
}
fn precision_configuration(
    chosen: cpal::SupportedStreamConfig,
    configs: impl IntoIterator<Item = cpal::SupportedStreamConfigRange>,
    source_channels: u16,
    minimum_bits: u16,
) -> Option<cpal::SupportedStreamConfig> {
    if preserves_source(chosen, source_channels, minimum_bits) {
        return Some(chosen);
    }
    let configs = configs
        .into_iter()
        .filter(|c| pcm_precision_bits(c.sample_format()) >= minimum_bits)
        .collect::<Vec<_>>();
    (source_channels..=8)
        .filter(|channels| source_channels <= 2 || *channels == source_channels || *channels == 8)
        .find_map(|channels| {
            source_configuration(
                configs.clone(),
                channels,
                chosen.sample_rate(),
                chosen.sample_format(),
            )
        })
}
#[cfg(test)]
#[path = "device_events_tests.rs"]
mod tests;
