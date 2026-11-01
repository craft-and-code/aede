//! Explicit bounded source-channel processing, before a host's existing stereo downmix.
mod processor;
mod stage;
use crate::{
    ChannelLayout,
    effects::{Error, Impulse, Profile as Effects},
    equalizer::EqualizerProfile,
};
pub use processor::Processor;
pub use stage::Stage;
use std::sync::Arc;
/// One routed source-channel correction; no physical output association is inferred.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub gain_db: f32,
    pub inverted: bool,
    pub delay_ms: f32,
    pub equalizer: EqualizerProfile,
    pub impulse: Option<Arc<Impulse>>,
}
impl Default for Channel {
    fn default() -> Self {
        Self {
            gain_db: 0.,
            inverted: false,
            delay_ms: 0.,
            equalizer: Default::default(),
            impulse: None,
        }
    }
}
/// Rows are destination speaker positions, columns source positions, both in ascending mask order.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub enabled: bool,
    pub layout: ChannelLayout,
    pub channels: Vec<Channel>,
    pub matrix: Vec<Vec<f32>>,
}
impl Profile {
    pub fn identity(layout: ChannelLayout) -> Result<Self, Error> {
        let n = usize::from(layout.channels());
        if !(1..=8).contains(&n) || layout.ffmpeg_name().is_none() {
            return Err(Error::InvalidProfile);
        }
        Ok(Self {
            enabled: false,
            layout,
            channels: vec![Channel::default(); n],
            matrix: (0..n)
                .map(|i| (0..n).map(|j| if i == j { 1. } else { 0. }).collect())
                .collect(),
        })
    }
    pub fn validate_controls(&self) -> Result<(), Error> {
        let n = self.channels.len();
        if !(1..=8).contains(&n)
            || n != usize::from(self.layout.channels())
            || self.layout.ffmpeg_name().is_none()
            || self.matrix.len() != n
            || self
                .matrix
                .iter()
                .any(|row| row.len() != n || row.iter().any(|v| !v.is_finite() || v.abs() > 2.))
        {
            return Err(Error::InvalidProfile);
        }
        for c in &self.channels {
            if !c.gain_db.is_finite()
                || !(-48. ..=12.).contains(&c.gain_db)
                || !c.delay_ms.is_finite()
                || !(0. ..=250.).contains(&c.delay_ms)
                || c.impulse.as_ref().is_some_and(|ir| ir.channels() != 1)
                || !c.equalizer.channels_linked
                || c.equalizer.right.is_some()
            {
                return Err(Error::InvalidProfile);
            }
            c.equalizer.validate().map_err(|_| Error::InvalidProfile)?;
        }
        Ok(())
    }
    pub fn validate(&self, rate: u32) -> Result<(), Error> {
        self.validate_controls()?;
        for c in &self.channels {
            c.effects().filter_bound(rate)?;
        }
        Ok(())
    }
    pub fn peak_bound(&self, rate: u32) -> Result<f64, Error> {
        self.validate(rate)?;
        let mut bound = 1_f64;
        for (row, c) in self.matrix.iter().zip(&self.channels) {
            bound = bound.max(
                row.iter().map(|v| f64::from(v.abs())).sum::<f64>()
                    * 10_f64.powf(f64::from(c.gain_db) / 20.)
                    * c.effects().filter_bound(rate)?,
            );
        }
        Ok(bound)
    }
}
impl Channel {
    fn effects(&self) -> Effects {
        Effects {
            equalizer: self.equalizer.clone(),
            impulse: self.impulse.clone(),
            ..Default::default()
        }
    }
}
