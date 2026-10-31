//! CPAL notification policy shared by all native output adapters.
/// Recoverable driver deadline/reroute notifications leave the live stream usable.
/// This classification never clears a previously latched terminal stream failure.
pub fn recoverable(kind: cpal::ErrorKind) -> bool {
    matches!(kind, cpal::ErrorKind::Xrun | cpal::ErrorKind::DeviceChanged)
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
    let preferred = if default.sample_rate() == rate && (1..=2).contains(&default.channels()) {
        Some(default.clone())
    } else {
        match device.supported_output_configs() {
            Ok(configs) => configs
                .filter(|c| (1..=2).contains(&c.channels()))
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
    if !(1..=2).contains(&config.channels()) || !(8000..=384000).contains(&config.sample_rate()) {
        return Err("Unsupported output format.".into());
    }
    Ok(config)
}
