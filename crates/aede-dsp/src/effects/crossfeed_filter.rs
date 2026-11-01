//! Butterworth head-shadow sections; default 6 dB mode retains the original pole.
use super::Error;
use biquad::{Biquad, Coefficients, DirectForm2Transposed, ToHertz, Type};
pub(super) fn coefficients(
    rate: u32,
    cutoff: f32,
    slope: u8,
) -> Result<Vec<Coefficients<f64>>, Error> {
    // Fourth-order Butterworth Q values are 1/(2*cos(pi/8)) and 1/(2*cos(3*pi/8)).
    let qs: &[f64] = match slope {
        6 => &[],
        12 => &[std::f64::consts::FRAC_1_SQRT_2],
        24 => &[0.541196100146197, 1.306562964876377],
        _ => return Err(Error::InvalidProfile),
    };
    qs.iter()
        .map(|&q| {
            Coefficients::from_params(
                Type::LowPass,
                f64::from(rate).hz(),
                f64::from(cutoff).hz(),
                q,
            )
            .map_err(|_| Error::InvalidProfile)
        })
        .collect()
}
pub(super) fn bound(rate: u32, cutoff: f32, slope: u8) -> Result<f64, Error> {
    coefficients(rate, cutoff, slope)?
        .into_iter()
        .try_fold(1., |a, c| {
            crate::equalizer::impulse_bound(c)
                .map(|b| a * b)
                .map_err(|_| Error::InvalidProfile)
        })
}
pub(super) struct FeedFilter {
    sections: Vec<[DirectForm2Transposed<f64>; 2]>,
}
impl FeedFilter {
    pub fn new(rate: u32, cutoff: f32, slope: u8) -> Result<Self, Error> {
        Ok(Self {
            sections: coefficients(rate, cutoff, slope)?
                .into_iter()
                .map(|c| [DirectForm2Transposed::new(c), DirectForm2Transposed::new(c)])
                .collect(),
        })
    }
    pub fn process(&mut self, input: [f64; 2]) -> Option<[f64; 2]> {
        if self.sections.is_empty() {
            return None;
        }
        let mut frame = input;
        for section in &mut self.sections {
            for ch in 0..2 {
                frame[ch] = section[ch].run(frame[ch]);
            }
        }
        Some(frame)
    }
}
