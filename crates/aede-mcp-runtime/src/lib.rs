//! Owned process groups and an optional local MCP job service.
pub mod owned_process;

#[cfg(feature = "stdio")]
mod capture;
#[cfg(feature = "stdio")]
mod jobs;
#[cfg(feature = "stdio")]
mod local;
#[cfg(feature = "stdio")]
mod stdio;

#[cfg(feature = "stdio")]
pub use local::{Local, Profile, reply, run};
#[cfg(feature = "stdio")]
pub use stdio::transport;
