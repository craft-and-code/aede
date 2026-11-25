//! ALSA physical-card master only; named plugins are not guessed to belong to a card.
use super::Level;
use alsa::mixer::{Mixer, SelemChannelId, SelemId};
pub(super) fn access(device: &str, scalar: Option<f32>) -> Result<Option<Level>, String> {
    let Some(hw) = device.strip_prefix("alsa:hw:") else {
        return Ok(None);
    };
    let card = hw
        .split(',')
        .next()
        .filter(|s| !s.is_empty())
        .ok_or("Invalid ALSA card identity.")?;
    let mixer = Mixer::new(&format!("hw:{card}"), false).map_err(|e| e.to_string())?;
    let Some(control) = mixer.find_selem(&SelemId::new("Master", 0)) else {
        return Ok(None);
    };
    if !control.has_playback_volume() {
        return Ok(None);
    }
    let (min, max) = control.get_playback_volume_range();
    if min >= max {
        return Ok(None);
    }
    let left = control
        .get_playback_volume(SelemChannelId::FrontLeft)
        .map_err(|e| e.to_string())?;
    for &channel in SelemChannelId::all() {
        if matches!(channel, SelemChannelId::Unknown | SelemChannelId::Last) {
            continue;
        }
        if control.has_playback_channel(channel)
            && control
                .get_playback_volume(channel)
                .map_err(|e| e.to_string())?
                != left
        {
            // Do not flatten independent channel balance on wider hardware mixers.
            return Ok(None);
        }
    }
    let Some(span) = max.checked_sub(min) else {
        return Err("Invalid ALSA volume range.".into());
    };
    if let Some(value) = scalar {
        let raw = min
            .saturating_add((f64::from(value) * span as f64).round() as i64)
            .clamp(min, max);
        control
            .set_playback_volume_all(raw)
            .map_err(|e| e.to_string())?;
    }
    let raw = control
        .get_playback_volume(SelemChannelId::FrontLeft)
        .map_err(|e| e.to_string())?;
    Ok(Some(Level {
        scalar: (raw.saturating_sub(min) as f64 / span as f64) as f32,
        decibels: None,
    }))
}
