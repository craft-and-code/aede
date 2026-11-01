//! Fixed stereo-linked pink-spectrum energy matching, prepared from actual EQ coefficients.
//! It estimates level across equal log-frequency intervals; it is not programme LUFS or AGC.
use super::Error;
use crate::equalizer::EqualizerProfile;
pub(super) fn gain_db(profile: &EqualizerProfile, rate: u32, enabled: bool) -> Result<f32, Error> {
    if !enabled || !profile.active() {
        return Ok(0.);
    }
    let response = profile
        .frequency_response(rate, 256)
        .map_err(|_| Error::InvalidProfile)?;
    let mut energy = 0.;
    let mut count = 0;
    for channel in &response.channels {
        for (&frequency, &db) in response.frequencies_hz.iter().zip(&channel.sum_db) {
            if frequency >= 20. {
                energy += 10_f64.powf(db / 10.);
                count += 1;
            }
        }
    }
    if count == 0 || !energy.is_finite() || energy <= 0. {
        return Err(Error::InvalidProfile);
    }
    Ok((-10. * (energy / f64::from(count)).log10()).clamp(-12., 12.) as f32)
}
#[cfg(test)]
#[path = "eq_level_tests.rs"]
mod tests;
