//! A fixed attenuation never raises quiet material or changes its dynamics.
use super::Error;
/// Prepared gain and the evidence used to choose it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Headroom {
    /// Additional fixed attenuation, never positive.
    pub gain_db: f64,
    /// Whether an attributed measured source peak was available.
    pub measured: bool,
}
/// Include intentional preamp and a conservative filter bound before applying DSP.
/// Unknown peaks use full scale; final protection remains necessary for new peaks.
pub fn preventive_headroom(
    peak: Option<f64>,
    ceiling_db: f64,
    preamp_db: f64,
    filter_bound: f64,
) -> Result<Headroom, Error> {
    if !ceiling_db.is_finite()
        || !(-48. ..=0.).contains(&ceiling_db)
        || !preamp_db.is_finite()
        || !(-48. ..=24.).contains(&preamp_db)
        || !filter_bound.is_finite()
        || !(1. ..=1e6).contains(&filter_bound)
        || peak.is_some_and(|p| !p.is_finite() || p < 0.)
    {
        return Err(Error::InvalidProfile);
    }
    let magnitude = peak.unwrap_or(1.) * filter_bound;
    // Individually finite evidence/bounds can still overflow their combined peak.
    // Reject that preparation rather than publishing a non-finite attenuation.
    if !magnitude.is_finite() {
        return Err(Error::InvalidProfile);
    }
    let excess = if magnitude == 0. {
        0.
    } else {
        (ceiling_db - 20. * magnitude.log10() - preamp_db).min(0.)
    };
    Ok(Headroom {
        gain_db: excess,
        measured: peak.is_some(),
    })
}
#[cfg(test)]
#[path = "headroom_tests.rs"]
mod tests;
