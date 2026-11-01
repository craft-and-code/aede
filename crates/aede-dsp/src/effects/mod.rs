//! Bounded optional post-mix processing. Profiles never apply to original-bit transports.
mod convolution;
mod convolution_inspect;
mod crossfeed;
mod crossfeed_config;
mod crossfeed_filter;
mod diagnostics;
mod eq_level;
mod headroom;
mod limiter;
mod live;
mod peak;
mod pipeline;
pub use convolution::{Convolver, Impulse};
pub use convolution_inspect::ImpulseInspection;
pub use crossfeed::Crossfeed;
pub use crossfeed_config::{
    CUTOFF_HZ_LIMITS, CrossfeedConfig, DELAY_US_LIMITS, DIRECT_DB_LIMITS, FEED_DB_LIMITS,
    SLOPES_DB_OCT,
};
pub use diagnostics::{DspDiagnostics, Meter as StereoMeter};
pub use headroom::{Headroom, preventive_headroom};
pub use limiter::{Limiter, LimiterStats, LinkedLimiter, RESERVE_DB};
pub use live::LivePipeline;
pub use peak::{LinkedTruePeak, TruePeak};
pub use pipeline::{Pipeline, Profile};
/// Refused profile, malformed PCM or a numerical protection failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A rate, ceiling, response or control is outside the bounded profile.
    InvalidProfile,
    /// PCM is non-finite or outside the numerical processing budget.
    InvalidPcm,
    /// The processor was already finalized.
    Finished,
    /// A final output block could not meet the configured ceiling.
    CeilingExceeded,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidProfile => "invalid or unsupported DSP profile",
            Self::InvalidPcm => "invalid PCM for DSP processing",
            Self::Finished => "DSP stream has finished",
            Self::CeilingExceeded => "true-peak output verification failed",
        })
    }
}
impl std::error::Error for Error {}
fn validate<const N: usize>(samples: &[[f32; N]]) -> Result<(), Error> {
    if samples
        .iter()
        .flatten()
        .any(|v| !v.is_finite() || v.abs() > 1e12)
    {
        Err(Error::InvalidPcm)
    } else {
        Ok(())
    }
}
