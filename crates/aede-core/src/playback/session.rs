//! Catalogue playback reuses the shared, catalogue-independent PCM session.
pub use aede_dsp::session::{PcmSession, SessionBlock, SessionError, TrackSpan};

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
