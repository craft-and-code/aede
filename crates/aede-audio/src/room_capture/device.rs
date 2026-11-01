//! Explicit device identity and 48 kHz format admission; enumeration never opens a stream.
use cpal::traits::{DeviceTrait, HostTrait};
use serde_json::{Value, json};
pub(super) fn devices() -> Result<Value, String> {
    let host = cpal::default_host();
    let list = |input: bool| -> Result<Vec<Value>, String> {
        let devices = if input {
            host.input_devices()
        } else {
            host.output_devices()
        }
        .map_err(|e| e.to_string())?;
        devices.map(|d|Ok(json!({"id":d.id().map_err(|e|e.to_string())?.to_string(),"name":d.description().map_err(|e|e.to_string())?.name()}))).collect()
    };
    Ok(
        json!({"version":1,"inputs":list(true)?,"outputs":list(false)?,"sample_rate":48000,"peak_dbfs":-30,"duration_secs":4}),
    )
}
pub(super) fn select(
    id: &str,
    input: bool,
    channel: usize,
) -> Result<(cpal::Device, cpal::SupportedStreamConfig), String> {
    if id.is_empty() || id.len() > 2048 {
        return Err("Select an explicit measurement device.".into());
    }
    let host = cpal::default_host();
    let mut devices = if input {
        host.input_devices()
    } else {
        host.output_devices()
    }
    .map_err(|e| e.to_string())?;
    let device = devices
        .find(|d| d.id().is_ok_and(|v| v.to_string() == id))
        .ok_or("Measurement device is no longer available.")?;
    let configs: Vec<_> = if input {
        device.supported_input_configs().map(|c| c.collect())
    } else {
        device.supported_output_configs().map(|c| c.collect())
    }
    .map_err(|e| e.to_string())?;
    Ok((device, configuration(configs, input, channel)?))
}
fn configuration(
    configs: Vec<cpal::SupportedStreamConfigRange>,
    input: bool,
    channel: usize,
) -> Result<cpal::SupportedStreamConfig, String> {
    let config = configs
        .into_iter()
        .filter(|c| {
            (1..=if input { 8 } else { 2 }).contains(&c.channels())
                && usize::from(c.channels()) > channel
        })
        .filter(|c| {
            matches!(
                c.sample_format(),
                cpal::SampleFormat::F32 | cpal::SampleFormat::I16 | cpal::SampleFormat::I32
            )
        })
        .filter_map(|c| c.try_with_sample_rate(48000))
        .max_by_key(|c| (c.sample_format() == cpal::SampleFormat::F32, c.channels()))
        .ok_or("Measurement requires compatible 48 kHz input/output and f32/i16/i32 formats.")?;
    Ok(config)
}

#[cfg(test)]
#[path = "device_tests.rs"]
mod tests;
