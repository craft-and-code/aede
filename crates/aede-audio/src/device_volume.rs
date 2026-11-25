//! Explicit shared endpoint level, independent of programme gain and saved DSP profiles.
use cpal::traits::{DeviceTrait, HostTrait};

#[cfg(target_os = "linux")]
#[path = "device_volume_linux.rs"]
mod linux;
#[cfg(target_os = "windows")]
#[path = "device_volume_windows.rs"]
mod windows;

/// Driver-reported output level. This is not proof of analogue attenuation.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub scalar: f32,
    pub decibels: Option<f32>,
}
/// Canonical device identity is returned even when it exposes no writable master control.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub device: String,
    pub level: Option<Level>,
}
fn valid_scalar(value: f32) -> Result<(), String> {
    if !value.is_finite() || !(0. ..=1.).contains(&value) {
        return Err("Device volume must be between zero and one.".into());
    }
    Ok(())
}
fn resolve(selector: &str) -> Result<String, String> {
    if selector.len() > 4096 || selector.chars().any(char::is_control) || selector.starts_with('@')
    {
        return Err("Unsupported device volume selector.".into());
    }
    let host = cpal::default_host();
    if selector.is_empty() {
        return host
            .default_output_device()
            .ok_or("No default audio output.")?
            .id()
            .map(|id| id.to_string())
            .map_err(|error| error.to_string());
    }
    for device in host.output_devices().map_err(|error| error.to_string())? {
        if device.id().map_err(|error| error.to_string())?.to_string() == selector {
            return Ok(selector.to_owned());
        }
    }
    Err("The selected audio output is unavailable.".into())
}
/// Read one explicitly selected endpoint. An empty selector resolves the current default.
pub fn read(selector: &str) -> Result<Snapshot, String> {
    access(selector, None, None)
}
/// Change only the previously observed endpoint; a changed default is refused.
/// Callers must separately exclude active original-word transports such as DoP.
pub fn set(selector: &str, expected_device: &str, scalar: f32) -> Result<Snapshot, String> {
    valid_scalar(scalar)?;
    access(selector, Some(expected_device), Some(scalar))
}
fn access(selector: &str, expected: Option<&str>, scalar: Option<f32>) -> Result<Snapshot, String> {
    let device = resolve(selector)?;
    if expected.is_some_and(|held| held != device) {
        return Err("The audio output changed; refresh its volume.".into());
    }
    #[cfg(target_os = "macos")]
    let level = crate::native_output::coreaudio::device_volume(&device, scalar)?;
    #[cfg(target_os = "windows")]
    let level = windows::access(&device, scalar)?;
    #[cfg(target_os = "linux")]
    let level = linux::access(&device, scalar)?;
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    let level = {
        let _ = scalar;
        None
    };
    if let Some(level) = &level {
        valid_scalar(level.scalar)?;
        if level.decibels.is_some_and(|db| !db.is_finite()) {
            return Err("The audio driver returned an invalid volume.".into());
        }
    } else if scalar.is_some() {
        return Err("This output exposes no supported master volume control.".into());
    }
    Ok(Snapshot { device, level })
}
#[cfg(test)]
#[path = "device_volume_tests.rs"]
mod tests;
