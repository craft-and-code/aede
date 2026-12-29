//! Negotiate the preview clock while the caller still owns playback.
pub(super) fn open_pcm_clock<T>(
    source_rate: u32,
    required_rate: Option<u32>,
    mut select: impl FnMut(Option<u32>, bool) -> Result<cpal::SupportedStreamConfig, String>,
    current: impl Fn() -> Result<(), String>,
    mut open: impl FnMut(cpal::SupportedStreamConfig) -> Result<T, String>,
) -> Result<T, String> {
    current()?;
    let preferred = required_rate.or_else(|| {
        (8_000..=384_000)
            .contains(&source_rate)
            .then_some(source_rate)
    });
    let selected = select(preferred, required_rate.is_some());
    current()?;
    let config = match selected {
        Err(_) if required_rate.is_none() && preferred.is_some() => {
            let default = select(None, false);
            current()?;
            default?
        }
        other => other?,
    };

    // Capture the ordinary configuration before a failed attempt can change
    // the device clock. The alternative may differ in layout or sample format.
    let fallback = if required_rate.is_none() && Some(config.sample_rate()) == preferred {
        let default = select(None, false);
        current()?;
        default.ok().filter(|other| {
            other.config() != config.config() || other.sample_format() != config.sample_format()
        })
    } else {
        None
    };
    let result = open(config);
    current()?;
    match (result, fallback) {
        (Err(first), Some(default)) => {
            let retried = open(default);
            current()?;
            retried.map_err(|error| format!("{first} Default PCM output also failed: {error}"))
        }
        (result, _) => result,
    }
}

#[cfg(test)]
#[path = "clock_tests.rs"]
mod tests;
