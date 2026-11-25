//! Master controls only: do not overwrite a device's independent channel balance.
use super::{
    api::{self, Property},
    device,
    format::Description,
};
use crate::device_volume::Level;

pub(crate) fn access(selector: &str, scalar: Option<f32>) -> Result<Option<Level>, String> {
    let uid = selector
        .strip_prefix("coreaudio:")
        .ok_or("Unsupported CoreAudio output identity.")?;
    let _guard = device::control_guard()?;
    let id = api::resolve(uid)?;
    let mut control = None;
    // Virtual main volume preserves the driver's balance; scalar main volume is the fallback.
    for selector in [b"vmvc", b"volm"] {
        let property = Property::output(selector, 0);
        if api::has(id, property) && api::writable(id, property)? {
            control = Some(property);
            break;
        }
    }
    let Some(control) = control else {
        return stereo_pair(id, scalar);
    };
    if let Some(value) = scalar {
        let hog = Property::global(b"oink");
        if api::has(id, hog) && api::get::<i32>(id, hog)? != -1 {
            return Err("Device volume is unavailable while the output is exclusive.".into());
        }
        // Level controls may quantize the request. Return observed state rather than
        // requiring exact float equality; the host observes later external/async changes.
        // Format/clock changes retain their separate strict notification contract.
        api::set(id, control, value)?;
    }
    let scalar = api::get::<f32>(id, control)?;
    let db = Property::output(b"vold", 0);
    let decibels = if control.selector == u32::from_be_bytes(*b"volm") && api::has(id, db) {
        let value = api::get::<f32>(id, db)?;
        value.is_finite().then_some(value)
    } else {
        None
    };
    Ok(Some(Level { scalar, decibels }))
}

// Built-in outputs often expose the preferred stereo pair instead of a main control.
// Admit only an equal pair: changing a master level must never flatten a saved balance.
fn stereo_pair(id: u32, scalar: Option<f32>) -> Result<Option<Level>, String> {
    let streams = api::list::<u32>(id, Property::output(b"stm#", 0))?;
    let mut channels = 0_u32;
    for stream in streams {
        let format = api::get::<Description>(stream, Property::global(b"sfmt"))?;
        channels = channels.saturating_add(format.channels);
    }
    // A preferred pair cannot stand in for the master of a surround endpoint.
    if channels != 2 {
        return Ok(None);
    }
    let pair = Property::output(b"dch2", 0);
    if !api::has(id, pair) {
        return Ok(None);
    }
    let [left, right] = api::get::<[u32; 2]>(id, pair)?;
    if !matches!([left, right], [1, 2] | [2, 1]) {
        return Ok(None);
    }
    let controls = [
        Property::output(b"volm", left),
        Property::output(b"volm", right),
    ];
    for control in controls {
        if !api::has(id, control) || !api::writable(id, control)? {
            return Ok(None);
        }
    }
    let before = [
        api::get::<f32>(id, controls[0])?,
        api::get::<f32>(id, controls[1])?,
    ];
    if equal_pair(before)?.is_none() {
        return Ok(None);
    }
    if let Some(value) = scalar {
        let hog = Property::global(b"oink");
        if api::has(id, hog) && api::get::<i32>(id, hog)? != -1 {
            return Err("Device volume is unavailable while the output is exclusive.".into());
        }
        api::set(id, controls[0], value)?;
        if let Err(failure) = api::set(id, controls[1], value) {
            return match api::set(id, controls[0], before[0]) {
                Ok(()) => Err(failure),
                Err(restore) => Err(format!("{failure}; restore channel level: {restore}")),
            };
        }
    }
    equal_pair([
        api::get::<f32>(id, controls[0])?,
        api::get::<f32>(id, controls[1])?,
    ])
}
fn equal_pair(values: [f32; 2]) -> Result<Option<Level>, String> {
    for value in values {
        if !value.is_finite() || !(0. ..=1.).contains(&value) {
            return Err("The audio driver returned an invalid volume.".into());
        }
    }
    Ok((values[0] == values[1]).then_some(Level {
        scalar: values[0],
        decibels: None,
    }))
}
#[cfg(test)]
#[path = "volume_tests.rs"]
mod tests;
