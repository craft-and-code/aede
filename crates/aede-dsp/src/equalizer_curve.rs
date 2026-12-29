//! Analytical display of the exact coefficients used by the streaming processor.
use super::{EqualizerProfile, Error};
/// Response of the selected filters for one channel.
#[derive(Clone, Debug)]
pub struct ChannelResponse {
    /// Cascaded response in dB at each grid frequency.
    pub sum_db: Vec<f64>,
    /// Individual responses in selected slot order, including bypassed slots.
    pub bands_db: Vec<Vec<f64>>,
}
/// Logarithmic display grid and exact left/right responses for a stated clock.
#[derive(Clone, Debug)]
pub struct FrequencyResponse {
    /// PCM clock used to design every coefficient.
    pub sample_rate: u32,
    /// Logarithmic Hz grid, strictly below Nyquist.
    pub frequencies_hz: Vec<f64>,
    /// Left and right responses. Mono playback uses the left response.
    pub channels: [ChannelResponse; 2],
}
pub(super) fn display_upper_hz(rate: u32) -> Result<f64, Error> {
    if !(8000..=384000).contains(&rate) {
        return Err(Error::InvalidProfile);
    }
    Ok(20000_f64.min(f64::from(rate) * 0.499))
}
pub(crate) fn display_frequencies(rate: u32, points: usize) -> Result<Vec<f64>, Error> {
    if !(16..=1024).contains(&points) {
        return Err(Error::InvalidProfile);
    }
    let upper = display_upper_hz(rate)?;
    Ok((0..points)
        .map(|i| 10. * (upper / 10.).powf(i as f64 / (points - 1) as f64))
        .collect())
}
pub(super) fn band_db(band: super::Band, rate: u32, frequency: f64) -> Result<f64, Error> {
    if band.identity() {
        return Ok(0.);
    }
    response_db(band.coefficients(rate)?, rate, frequency)
}
fn response_db(c: biquad::Coefficients<f64>, rate: u32, frequency: f64) -> Result<f64, Error> {
    let w = std::f64::consts::TAU * frequency / f64::from(rate);
    let real = c.b0 + c.b1 * w.cos() + c.b2 * (2. * w).cos();
    let imaginary = -c.b1 * w.sin() - c.b2 * (2. * w).sin();
    let denominator = (1. + c.a1 * w.cos() + c.a2 * (2. * w).cos()).powi(2)
        + (-c.a1 * w.sin() - c.a2 * (2. * w).sin()).powi(2);
    let gain = 10.
        * ((real * real + imaginary * imaginary) / denominator)
            .max(1e-30)
            .log10();
    if gain.is_finite() {
        Ok(gain)
    } else {
        Err(Error::InvalidProfile)
    }
}
impl EqualizerProfile {
    /// Inspect the actual biquad transfer functions. This is preparation work, never a callback.
    /// Invalid active Nyquist combinations are refused exactly as they are during playback.
    pub fn frequency_response(&self, rate: u32, points: usize) -> Result<FrequencyResponse, Error> {
        self.peak_bound(rate)?;
        let frequencies_hz = display_frequencies(rate, points)?;
        let mut channels = Vec::with_capacity(2);
        for channel in 0..2 {
            let enabled = self.channel_enabled(channel);
            let mut sum_db = vec![0.; points];
            let mut bands_db = Vec::new();
            for band in self.bands_for_channel(channel) {
                let mut values = vec![0.; points];
                if enabled && !band.identity() {
                    let coefficients = band.coefficients(rate)?;
                    for (i, &frequency) in frequencies_hz.iter().enumerate() {
                        let gain = response_db(coefficients, rate, frequency)?;
                        values[i] = gain;
                        sum_db[i] += gain;
                    }
                }
                bands_db.push(values);
            }
            channels.push(ChannelResponse { sum_db, bands_db });
        }
        Ok(FrequencyResponse {
            sample_rate: rate,
            frequencies_hz,
            channels: channels.try_into().map_err(|_| Error::InvalidProfile)?,
        })
    }
}
#[cfg(test)]
#[path = "equalizer_curve_tests.rs"]
mod tests;
