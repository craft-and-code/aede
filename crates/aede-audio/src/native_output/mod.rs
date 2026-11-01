//! Shared exclusive-device lifecycle for original-bit transports.
#[cfg(target_os = "macos")]
pub(crate) mod coreaudio;
#[cfg(all(test, not(target_os = "macos")))]
mod coreaudio;
pub(crate) mod driver;
pub(crate) mod state;
