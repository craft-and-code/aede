//! A fixed attenuation never raises quiet material or changes its dynamics.
use super::Error;
/// Prepared gain and the evidence used to choose it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Headroom {
    /// Additional fixed attenuation, never positive.
    pub gain_db: f32,
    /// Whether an attributed measured source peak was available.
    pub measured: bool,
}
/// Include intentional preamp and a conservative filter bound before applying DSP.
/// Unknown peaks use full scale; final protection remains necessary for new peaks.
pub fn preventive_headroom(
    peak: Option<f32>,
    ceiling_db: f32,
    preamp_db: f32,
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
    let magnitude = f64::from(peak.unwrap_or(1.)) * filter_bound;
    let excess = if magnitude == 0. {
        0.
    } else {
        (f64::from(ceiling_db) - 20. * magnitude.log10() - f64::from(preamp_db)).min(0.)
    };
    Ok(Headroom {
        gain_db: excess as f32,
        measured: peak.is_some(),
    })
}
#[cfg(test)]
#[path = "headroom_tests.rs"]
mod tests;
