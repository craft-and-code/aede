//! Deterministic bounded PEQ fit of smoothed magnitude error, never an inverse of phase.
use super::{Error, Measurement};
use crate::equalizer::{Band, EqualizerProfile, FilterKind};
/// Explicit frequency/boost budget; the reference band removes absolute SPL offset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub low_hz: f64,
    pub high_hz: f64,
    pub tilt_db_octave: f64,
    pub max_boost_db: f64,
    pub max_cut_db: f64,
    pub bands: usize,
    pub smoothing_octaves: f64,
}
impl Default for Target {
    fn default() -> Self {
        Self {
            low_hz: 40.,
            high_hz: 10000.,
            tilt_db_octave: 0.,
            max_boost_db: 3.,
            max_cut_db: 12.,
            bands: 8,
            smoothing_octaves: 1. / 6.,
        }
    }
}
impl Target {
    pub fn validate(self, rate: u32) -> Result<(), Error> {
        if !(8000..=384000).contains(&rate)
            || !self.low_hz.is_finite()
            || !self.high_hz.is_finite()
            || !(20. ..=500.).contains(&self.low_hz)
            || !(200. ..=20000.).contains(&self.high_hz)
            || self.low_hz >= self.high_hz
            || self.high_hz >= f64::from(rate) * 0.49
            || !self.tilt_db_octave.is_finite()
            || !(-3. ..=3.).contains(&self.tilt_db_octave)
            || !self.max_boost_db.is_finite()
            || !(0. ..=6.).contains(&self.max_boost_db)
            || !self.max_cut_db.is_finite()
            || !(0. ..=18.).contains(&self.max_cut_db)
            || !(1..=8).contains(&self.bands)
            || !self.smoothing_octaves.is_finite()
            || !(1. / 24. ..=1.).contains(&self.smoothing_octaves)
        {
            Err(Error::Limits)
        } else {
            Ok(())
        }
    }
}
/// Preview includes original input, attributed reference level and predicted residual.
#[derive(Clone, Debug)]
pub struct Design {
    pub equalizer: EqualizerProfile,
    pub frequencies_hz: Vec<f64>,
    pub measured_db: Vec<f64>,
    pub target_db: Vec<f64>,
    pub predicted_db: Vec<f64>,
    pub reference_db: f64,
    pub excluded_boost_bins: usize,
}
/// Method version belongs in portable provenance; this does not measure a room after correction.
pub const METHOD: &str = "room_peq_v1";
pub fn design(measurement: &Measurement, target: Target, rate: u32) -> Result<Design, Error> {
    target.validate(rate)?;
    measurement.at(target.low_hz)?;
    measurement.at(target.high_hz)?;
    let mut reference: Vec<_> = (0..33)
        .map(|i| measurement.at(500. * 4_f64.powf(f64::from(i) / 32.)))
        .collect::<Result<_, _>>()?;
    reference.sort_by(f64::total_cmp);
    let reference_db = reference[16];
    let mut equalizer = EqualizerProfile {
        enabled: true,
        band_count: 1,
        ..Default::default()
    };
    for band in &mut equalizer.bands {
        band.enabled = false;
    }
    let response = equalizer
        .frequency_response(rate, 256)
        .map_err(|_| Error::Processing)?;
    let frequencies_hz = response.frequencies_hz;
    // A sub-grid interval must not silently replace a user's EQ with an empty correction.
    if frequencies_hz
        .iter()
        .filter(|hz| (target.low_hz..=target.high_hz).contains(hz))
        .count()
        < 2
    {
        return Err(Error::Limits);
    }
    let mut measured_db = Vec::new();
    let mut target_db = Vec::new();
    let mut desired = Vec::new();
    let mut protected = Vec::new();
    for &hz in &frequencies_hz {
        let in_range = (target.low_hz..=target.high_hz).contains(&hz);
        let db = if in_range {
            let mut sum = 0.;
            for j in -4..=4 {
                let f = (hz * 2_f64.powf(f64::from(j) * target.smoothing_octaves / 8.))
                    .clamp(target.low_hz, target.high_hz);
                sum += measurement.at(f)?;
            }
            sum / 9. - reference_db
        } else {
            0.
        };
        let wanted = target.tilt_db_octave * (hz / 1000.).log2();
        let deep_null = in_range && db < wanted - 12.;
        measured_db.push(db);
        target_db.push(wanted);
        protected.push(deep_null);
        desired.push(if in_range {
            let correction = wanted - db;
            if deep_null {
                correction.min(0.).max(-target.max_cut_db)
            } else {
                correction.clamp(-target.max_cut_db, target.max_boost_db)
            }
        } else {
            0.
        });
    }
    let mut actual = vec![0.; frequencies_hz.len()];
    let mut rejected = vec![false; frequencies_hz.len()];
    let mut count = 0;
    for _ in 0..256 {
        if count == target.bands {
            break;
        }
        let selected = (0..actual.len())
            .filter(|&i| {
                !rejected[i] && (target.low_hz..=target.high_hz).contains(&frequencies_hz[i])
            })
            .max_by(|&a, &b| {
                (desired[a] - actual[a])
                    .abs()
                    .total_cmp(&(desired[b] - actual[b]).abs())
            });
        let Some(index) = selected else {
            break;
        };
        let error = desired[index] - actual[index];
        if error.abs() < 0.75 {
            break;
        }
        let mut left = index;
        let mut right = index;
        while left > 0
            && (desired[left - 1] - actual[left - 1]) * error.signum() > error.abs() * 0.5
        {
            left -= 1;
        }
        while right + 1 < actual.len()
            && (desired[right + 1] - actual[right + 1]) * error.signum() > error.abs() * 0.5
        {
            right += 1;
        }
        let q = (frequencies_hz[index]
            / (frequencies_hz[right] - frequencies_hz[left]).max(frequencies_hz[index] / 5.))
        .clamp(0.3, 5.);
        let mut accepted = None;
        for scale in [1., 0.75, 0.5, 0.25] {
            let gain = error.clamp(-target.max_cut_db, target.max_boost_db) * scale;
            if gain.abs() < 0.25 {
                continue;
            }
            let band = Band::new(FilterKind::Bell, frequencies_hz[index], gain, q)
                .map_err(|_| Error::Processing)?;
            let mut candidate = equalizer.clone();
            candidate.bands[count] = band;
            candidate.band_count = count + 1;
            let curve = candidate
                .frequency_response(rate, 256)
                .map_err(|_| Error::Processing)?
                .channels[0]
                .sum_db
                .clone();
            let cost = |response: &[f64]| {
                response
                    .iter()
                    .zip(&desired)
                    .enumerate()
                    .filter(|(i, _)| (target.low_hz..=target.high_hz).contains(&frequencies_hz[*i]))
                    .map(|(_, (actual, desired))| (actual - desired).powi(2))
                    .sum::<f64>()
            };
            if cost(&curve) < cost(&actual)
                && curve.iter().enumerate().all(|(i, &v)| {
                    v <= target.max_boost_db + 0.01
                        && v >= -target.max_cut_db - 0.01
                        && (!protected[i] || v <= 0.1)
                })
            {
                accepted = Some((candidate, curve));
                break;
            }
        }
        if let Some((candidate, curve)) = accepted {
            equalizer = candidate;
            actual = curve;
            count += 1;
        } else {
            rejected[index] = true;
        }
    }
    // The preview covers only measured correction frequencies; never draw invented zero-dB data.
    let indices = (0..frequencies_hz.len())
        .filter(|&i| (target.low_hz..=target.high_hz).contains(&frequencies_hz[i]))
        .collect::<Vec<_>>();
    let predicted_db = indices
        .iter()
        .map(|&i| measured_db[i] + actual[i])
        .collect();
    let measured_db = indices.iter().map(|&i| measured_db[i]).collect();
    let target_db = indices.iter().map(|&i| target_db[i]).collect();
    let frequencies_hz = indices.iter().map(|&i| frequencies_hz[i]).collect();
    Ok(Design {
        equalizer,
        frequencies_hz,
        measured_db,
        target_db,
        predicted_db,
        reference_db,
        excluded_boost_bins: protected.iter().filter(|v| **v).count(),
    })
}
#[cfg(test)]
#[path = "design_tests.rs"]
mod tests;
