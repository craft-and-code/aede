//! Offline magnitude-measurement correction design. No microphone, device or file mutation.
mod design;
mod measurement;
mod probe;
pub use design::{Design, METHOD, Target, design};
pub use measurement::{MAX_MEASUREMENT_BYTES, MAX_POINTS, Measurement, Point};
pub use probe::Probe;
/// A malformed measurement or unsupported/bounded correction request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Measurement,
    Limits,
    Coverage,
    Processing,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Measurement => "invalid or non-monotonic frequency/magnitude measurement",
            Self::Limits => "correction settings exceed the supported limits",
            Self::Coverage => "measurement does not cover the correction and reference ranges",
            Self::Processing => "correction filter design failed",
        })
    }
}
impl std::error::Error for Error {}
