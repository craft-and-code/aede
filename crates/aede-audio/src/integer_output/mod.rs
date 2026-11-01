//! Shared original-depth PCM player. Native admission is separate from physical qualification.
mod device;
#[cfg(any(target_os = "macos", test))]
pub(crate) mod render;
mod stream;
pub use device::devices;
pub use stream::{Settings, Snapshot, StreamOutput};

mod file;
pub use file::{FilePlayer, FileSnapshot, Info};

#[cfg(feature = "integer-transport")]
mod network;
#[cfg(feature = "integer-transport")]
pub use network::NetworkOutput;

#[cfg(test)]
mod test_support;
