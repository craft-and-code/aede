use super::{Error, Profile};
use crate::{ChannelLayout, effects::Pipeline};
use std::collections::VecDeque;
struct Channel {
    filter: Pipeline,
    delay: Vec<f32>,
    cursor: usize,
    whole: usize,
    fraction: f32,
    gain: f32,
    ready: VecDeque<f32>,
}
impl Channel {
    fn emit(&mut self, frames: &[[f32; 2]]) {
        for frame in frames {
            let value = frame[0];
            self.delay[self.cursor] = value;
            let a = (self.cursor + self.delay.len() - self.whole) % self.delay.len();
            let b = (a + self.delay.len() - 1) % self.delay.len();
            self.ready
                .push_back(self.delay[a] * (1. - self.fraction) + self.delay[b] * self.fraction);
            self.cursor = (self.cursor + 1) % self.delay.len();
        }
    }
    fn finish(&mut self, had_input: bool) -> Result<(), Error> {
        let tail = self.filter.finish()?.to_vec();
        self.emit(&tail);
        if had_input {
            for _ in 0..self.whole + usize::from(self.fraction > 0.) {
                self.emit(&[[0.; 2]]);
            }
        }
        Ok(())
    }
}
/// One source frame in, one routed frame plus explicit causal tail out. No downmix or device.
pub struct Processor {
    profile: Profile,
    channels: Vec<Channel>,
    scratch: Vec<[f32; 2]>,
    output: Vec<f32>,
    input: u64,
    emitted: u64,
    finished: bool,
    headroom_db: f32,
}
impl Processor {
    pub fn new(rate: u32, layout: ChannelLayout, profile: Profile) -> Result<Self, Error> {
        profile.validate(rate)?;
        if profile.layout != layout || !profile.enabled {
            return Err(Error::InvalidProfile);
        }
        let bound = profile.peak_bound(rate)?;
        let headroom_db = (-20. * bound.log10()) as f32;
        let mut channels = Vec::new();
        for c in &profile.channels {
            let delay = f64::from(c.delay_ms) * f64::from(rate) / 1000.;
            let mut filter = c.effects();
            filter.ceiling_db = None;
            channels.push(Channel {
                filter: Pipeline::filters(rate, &filter)?,
                delay: vec![0.; delay.floor() as usize + 2],
                cursor: 0,
                whole: delay.floor() as usize,
                fraction: delay.fract() as f32,
                gain: (10_f64.powf(f64::from(c.gain_db) / 20.) / bound) as f32
                    * if c.inverted { -1. } else { 1. },
                ready: VecDeque::new(),
            });
        }
        Ok(Self {
            profile,
            channels,
            scratch: Vec::new(),
            output: Vec::new(),
            input: 0,
            emitted: 0,
            finished: false,
            headroom_db,
        })
    }
    pub fn channels(&self) -> usize {
        self.channels.len()
    }
    pub fn headroom_db(&self) -> f32 {
        self.headroom_db
    }
    pub fn input_frames(&self) -> u64 {
        self.input
    }
    pub fn tail_frames(&self) -> u64 {
        self.emitted.saturating_sub(self.input)
    }
    fn collect(&mut self, ending: bool) {
        self.output.clear();
        let n = if ending {
            self.channels
                .iter()
                .map(|c| c.ready.len())
                .max()
                .unwrap_or(0)
        } else {
            self.channels
                .iter()
                .map(|c| c.ready.len())
                .min()
                .unwrap_or(0)
        };
        for _ in 0..n {
            for channel in &mut self.channels {
                self.output.push(channel.ready.pop_front().unwrap_or(0.));
            }
        }
        self.emitted += n as u64;
    }
    pub fn push(&mut self, input: &[f32]) -> Result<&[f32], Error> {
        if self.finished {
            return Err(Error::Finished);
        }
        let n = self.channels.len();
        if !input.len().is_multiple_of(n)
            || input.len() / n > 4096
            || input.iter().any(|v| !v.is_finite() || v.abs() > 1e12)
        {
            return Err(Error::InvalidPcm);
        }
        self.input = self
            .input
            .checked_add((input.len() / n) as u64)
            .ok_or(Error::InvalidPcm)?;
        for (index, channel) in self.channels.iter_mut().enumerate() {
            self.scratch.clear();
            for frame in input.chunks_exact(n) {
                let value = frame
                    .iter()
                    .zip(&self.profile.matrix[index])
                    .map(|(v, m)| f64::from(*v) * f64::from(*m))
                    .sum::<f64>() as f32
                    * channel.gain;
                self.scratch.push([value, value]);
            }
            let out = channel.filter.push(&self.scratch)?.to_vec();
            channel.emit(&out);
        }
        self.collect(false);
        Ok(&self.output)
    }
    pub fn finish(&mut self) -> Result<&[f32], Error> {
        self.output.clear();
        if self.finished {
            return Ok(&self.output);
        }
        self.finished = true;
        for c in &mut self.channels {
            c.finish(self.input > 0)?;
        }
        self.collect(true);
        Ok(&self.output)
    }
}
#[cfg(test)]
#[path = "processor_tests.rs"]
mod tests;
