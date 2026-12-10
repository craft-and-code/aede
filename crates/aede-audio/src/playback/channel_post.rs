//! Reuse stereo filter transitions with one protector linked across every physical channel.
use super::{PostProcessor, PreparedControls};
use crate::dsp::effects::{DspDiagnostics, LimiterStats, LinkedLimiter, Profile};
use std::collections::VecDeque;

pub(super) struct ChannelPost {
    channels: usize,
    pairs: Vec<PostProcessor>,
    // Keep the two multichannel detector histories out of the session's stack moves.
    limiter: Option<Box<LinkedLimiter<8>>>,
    ready: VecDeque<[f64; 8]>,
    guarded: u64,
    finished: bool,
    output_meter: crate::dsp::effects::StereoMeter,
}
impl ChannelPost {
    pub fn channels(&self) -> usize {
        self.channels
    }
    pub fn buffered(&self) -> usize {
        self.ready.len()
    }
    pub fn profile(&self) -> &Profile {
        self.pairs[0].profile()
    }
    pub fn active_profile(&self) -> &Profile {
        self.pairs[0].active_profile()
    }
    pub fn finished(&self) -> bool {
        self.finished
    }
    pub fn guarded_samples(&self) -> u64 {
        self.guarded + self.pairs.iter().map(|p| p.guarded_samples()).sum::<u64>()
    }
    pub fn new(rate: u32, channels: usize, profile: Profile, volume: f64) -> Result<Self, String> {
        if !(2..=8).contains(&channels) {
            return Err("Unsupported DSP output channel count.".into());
        }
        Self::validate(channels, &profile)?;
        let pairs = (0..channels.div_ceil(2))
            .map(|_| {
                if channels == 2 {
                    PostProcessor::new(rate, profile.clone(), volume)
                } else {
                    PostProcessor::filters(rate, profile.clone(), volume)
                }
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            channels,
            pairs,
            limiter: if channels > 2 {
                profile
                    .ceiling_db
                    .map(|db| LinkedLimiter::new(rate, db).map(Box::new))
                    .transpose()
                    .map_err(|e| e.to_string())?
            } else {
                None
            },
            ready: VecDeque::new(),
            guarded: 0,
            finished: false,
            output_meter: crate::dsp::effects::StereoMeter::new(rate),
        })
    }
    fn validate(channels: usize, profile: &Profile) -> Result<(), String> {
        if channels > 2
            && (profile.crossfeed != 0.
                || (profile.equalizer.active() && !profile.equalizer.channels_linked)
                || profile
                    .impulse
                    .as_ref()
                    .is_some_and(|ir| ir.channels() != 1))
        {
            return Err("Multichannel output requires linked output EQ, mono output IR and disabled headphone crossfeed. Use source-channel controls for individual speakers.".into());
        }
        Ok(())
    }
    pub fn transition_to(&mut self, profile: Profile) -> Result<(), String> {
        Self::validate(self.channels, &profile)?;
        for pair in &mut self.pairs {
            pair.transition_to(profile.clone())?;
        }
        Ok(())
    }
    pub fn observe_source_controls(
        &mut self,
        controls: Option<PreparedControls>,
    ) -> Result<(), String> {
        for pair in &mut self.pairs {
            pair.observe_source_controls(controls)?;
        }
        Ok(())
    }
    pub fn push(&mut self, frame: &[f64], volume: f64) -> Result<(), String> {
        if frame.len() != self.channels || self.finished {
            return Err("Invalid channel frame or finished DSP.".into());
        }
        super::post::validate_input(frame, volume)?;
        for (index, pair) in self.pairs.iter_mut().enumerate() {
            pair.push(
                [
                    frame[2 * index],
                    frame.get(2 * index + 1).copied().unwrap_or(0.),
                ],
                volume,
            )?;
        }
        self.collect()
    }
    fn collect(&mut self) -> Result<(), String> {
        while self.pairs.iter().all(|p| p.buffered() > 0) {
            let mut frame = [0.; 8];
            for (i, pair) in self.pairs.iter_mut().enumerate() {
                let value = pair.pop().ok_or("Missing channel filter frame.")?;
                frame[2 * i] = value[0];
                if 2 * i + 1 < self.channels {
                    frame[2 * i + 1] = value[1];
                }
            }
            if let Some(limiter) = &mut self.limiter {
                let out = limiter.push(&[frame]).map_err(|e| e.to_string())?;
                for f in out {
                    self.output_meter.push(&[[f[0], f[1]]]);
                }
                self.ready.extend(out);
            } else {
                // The stereo branch already owns its protector. Wide branches share this guard.
                if self.channels > 2 {
                    for value in &mut frame[..self.channels] {
                        if value.abs() > 1. {
                            self.guarded += 1;
                            *value = value.clamp(-1., 1.);
                        }
                    }
                }
                self.output_meter.push(&[[frame[0], frame[1]]]);
                self.ready.push_back(frame);
            }
        }
        Ok(())
    }
    pub fn pop(&mut self) -> Option<[f64; 8]> {
        self.ready.pop_front()
    }
    pub fn finish(&mut self) -> Result<usize, String> {
        if self.finished {
            return Ok(0);
        }
        let mut tails = Vec::new();
        for pair in &mut self.pairs {
            tails.push(pair.finish()?);
        }
        if tails.windows(2).any(|w| w[0] != w[1]) {
            return Err("Mismatched channel filter tails.".into());
        }
        self.collect()?;
        if self.pairs.iter().any(|p| p.buffered() != 0) {
            return Err("Mismatched channel filter output.".into());
        }
        if let Some(limiter) = &mut self.limiter {
            let out = limiter.finish().map_err(|e| e.to_string())?;
            for f in out {
                self.output_meter.push(&[[f[0], f[1]]]);
            }
            self.ready.extend(out);
        }
        self.finished = true;
        // Protector latency was already included in source quotas, and does not add programme frames.
        Ok(tails.first().copied().unwrap_or(0))
    }
    pub fn stats(&self) -> Option<LimiterStats> {
        self.limiter
            .as_ref()
            .map(|l| l.stats())
            .or_else(|| self.pairs[0].stats())
    }
    pub fn diagnostics(&self) -> DspDiagnostics {
        let mut d = self.pairs[0].diagnostics();
        (d.output_frames, d.output_rms, d.output_peak) = self.output_meter.snapshot();
        d.output_channels = self.channels as u16;
        d.limiter = self.stats();
        d.guarded_samples += self.guarded;
        if let Some(limiter) = &self.limiter {
            d.limiter_latency_frames = limiter.latency_frames();
        }
        d
    }
}
