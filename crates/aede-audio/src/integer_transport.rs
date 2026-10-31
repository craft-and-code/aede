//! Exact source-depth PCM transfer only. No device, DSP, network or heard-frame claim.
mod context;
mod packet;
mod stream;
pub use context::{Context, start_request};
pub use stream::{Encoder, Receiver};
/// Explicit protocol/capability identifier. Older engines must reject it.
pub const ENCODING: &str = "s32le_v1";
/// Whole framed message bound, including the fixed 32-byte header.
pub const MAX_MESSAGE: usize = 32768;
pub(super) const HEADER: usize = 48;
#[cfg(test)]
#[path = "integer_transport_tests.rs"]
mod tests;

pub use packet::split_packet;

mod exact;
pub use exact::ExactReceiver;
