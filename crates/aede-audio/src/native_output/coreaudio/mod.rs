//! Dedicated HAL route; CPAL/AudioUnit conversion is not used for DoP.
#[cfg(target_os = "macos")]
mod api;
#[cfg(target_os = "macos")]
mod callback;
#[cfg(target_os = "macos")]
mod context;
#[cfg(target_os = "macos")]
mod device;
#[cfg(all(target_os = "macos", feature = "device-volume"))]
mod volume;
#[cfg(all(target_os = "macos", feature = "device-volume"))]
pub(crate) use volume::access as device_volume;
mod format;
mod lease;
#[cfg(target_os = "macos")]
pub(crate) use callback::Session;
#[cfg(target_os = "macos")]
pub(crate) use device::inventory;
#[cfg(all(target_os = "macos", feature = "integer-output"))]
pub(crate) use device::{check_integer_device, integer_inventory};
#[cfg(all(target_os = "macos", feature = "device-events"))]
pub(crate) use device::{pcm_eof_silence, prepare_pcm_clock};
