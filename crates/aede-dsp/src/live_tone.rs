//! Prepared shelf branches crossfade by whole frames; repeated edits coalesce to one target.
use crate::{DspError, PcmFormat, ToneControls, tone::ToneEq};

#[derive(Clone, Copy, Debug)]
struct Gain {
    current: f64,
    target: f64,
    remaining: u64,
}

impl Default for Gain {
    fn default() -> Self {
        Self {
            current: 1.,
            target: 1.,
            remaining: 0,
        }
    }
}

impl Gain {
    fn multiplier(db: f32) -> Result<f64, DspError> {
        let gain = 10_f64.powf(f64::from(db) / 20.);
        if !db.is_finite() || !gain.is_finite() || gain <= 0. || gain > f64::from(f32::MAX) {
            return Err(DspError::InvalidGain);
        }
        Ok(gain)
    }

    fn set(&mut self, gain: f64, frames: u64) {
        self.target = gain;
        self.remaining = frames;
        if frames == 0 {
            self.current = gain;
        }
    }

    fn advance(&mut self) {
        if self.remaining > 0 {
            self.current += (self.target - self.current) / self.remaining as f64;
            self.remaining -= 1;
            if self.remaining == 0 {
                self.current = self.target;
            }
        }
    }

    fn rebased(self, ratio: f64) -> Result<Self, DspError> {
        let current = self.current * ratio;
        let target = self.target * ratio;
        if [current, target]
            .into_iter()
            .any(|gain| !gain.is_finite() || gain <= 0. || gain > f64::from(f32::MAX))
        {
            return Err(DspError::InvalidGain);
        }
        Ok(Self {
            current,
            target,
            ..self
        })
    }
}

#[derive(Clone, Debug)]
struct Target {
    controls: ToneControls,
    filters: Option<ToneEq>,
    bound: f64,
    gain: Gain,
}
impl Target {
    fn new(format: PcmFormat, controls: ToneControls, gain: Gain) -> Result<Self, DspError> {
        Ok(Self {
            controls,
            filters: if controls.is_flat() {
                None
            } else {
                Some(ToneEq::new(format, controls)?)
            },
            bound: 10_f64.powf(-f64::from(controls.safe_preamp_db()) / 20.),
            gain,
        })
    }
    fn run(&mut self, channel: usize, value: f64) -> f64 {
        self.filters
            .as_mut()
            .map_or(value, |filters| filters.run(channel, value))
            * self.gain.current
    }
    fn bound(&self) -> f64 {
        self.bound * self.gain.current.max(self.gain.target)
    }
}
#[derive(Clone, Debug)]
pub(crate) struct LiveTone {
    current: Target,
    next: Option<Target>,
    queued: Option<Target>,
    position: u32,
    length: u32,
}
impl Default for LiveTone {
    fn default() -> Self {
        Self {
            current: Target {
                controls: ToneControls::FLAT,
                filters: None,
                bound: 1.,
                gain: Gain::default(),
            },
            next: None,
            queued: None,
            position: 0,
            length: 1,
        }
    }
}
impl LiveTone {
    pub fn set_tone(&mut self, format: PcmFormat, controls: ToneControls) -> Result<(), DspError> {
        let current = Target::new(format, controls, self.latest_gain())?;
        *self = Self {
            current,
            ..Self::default()
        };
        Ok(())
    }
    fn latest_gain(&self) -> Gain {
        self.queued
            .as_ref()
            .or(self.next.as_ref())
            .unwrap_or(&self.current)
            .gain
    }
    fn latest(&mut self) -> &mut Target {
        self.queued
            .as_mut()
            .or(self.next.as_mut())
            .unwrap_or(&mut self.current)
    }
    pub fn set_gain_db(&mut self, gain_db: f32, frames: u64) -> Result<(), DspError> {
        let gain = Gain::multiplier(gain_db)?;
        if frames == 0 && self.next.is_some() {
            // A source boundary changes the programme level for every branch,
            // while retaining their relative filter headroom. Validate all
            // rebased states before changing any of them.
            let ratio = gain / self.latest_gain().target;
            if !ratio.is_finite() || ratio <= 0. {
                return Err(DspError::InvalidGain);
            }
            let current = self.current.gain.rebased(ratio)?;
            let next = self
                .next
                .as_ref()
                .map(|target| target.gain.rebased(ratio))
                .transpose()?;
            let queued = self
                .queued
                .as_ref()
                .map(|target| target.gain.rebased(ratio))
                .transpose()?;
            self.current.gain = current;
            if let (Some(target), Some(gain)) = (&mut self.next, next) {
                target.gain = gain;
            }
            if let (Some(target), Some(gain)) = (&mut self.queued, queued) {
                target.gain = gain;
            }
        }
        // A departing profile retains its own protective gain. Editing the
        // destination must never restore gain through an older boosted shelf.
        self.latest().gain.set(gain, frames);
        Ok(())
    }
    pub fn transition(
        &mut self,
        format: PcmFormat,
        controls: ToneControls,
    ) -> Result<(), DspError> {
        let target = Target::new(format, controls, self.latest_gain())?;
        self.enqueue(format, target);
        Ok(())
    }
    pub fn transition_controls(
        &mut self,
        format: PcmFormat,
        controls: ToneControls,
        gain_db: f32,
    ) -> Result<(), DspError> {
        let gain = Gain::multiplier(gain_db)?;
        if self.latest().controls == controls {
            self.latest()
                .gain
                .set(gain, u64::from(format.sample_rate() / 100).max(1));
            return Ok(());
        }
        let gain = Gain {
            current: gain,
            target: gain,
            remaining: 0,
        };
        let target = Target::new(format, controls, gain)?;
        self.enqueue(format, target);
        Ok(())
    }
    fn enqueue(&mut self, format: PcmFormat, target: Target) {
        self.length = (format.sample_rate() / 100).max(1);
        if self.next.is_some() {
            self.queued = Some(target);
        } else {
            self.next = Some(target);
            self.position = 0;
        }
    }
    pub fn bound(&self) -> f64 {
        self.current
            .bound()
            .max(self.next.as_ref().map_or(0., Target::bound))
            .max(self.queued.as_ref().map_or(0., Target::bound))
    }
    pub fn begin_frame(&mut self) {
        self.current.gain.advance();
        for target in [&mut self.next, &mut self.queued].into_iter().flatten() {
            target.gain.advance();
        }
    }
    pub fn run(&mut self, channel: usize, value: f64) -> f64 {
        let old = self.current.run(channel, value);
        self.next.as_mut().map_or(old, |next| {
            let mix = f64::from(self.position + 1) / f64::from(self.length);
            old * (1. - mix) + next.run(channel, value) * mix
        })
    }
    pub fn advance(&mut self) {
        if self.next.is_none() {
            return;
        }
        self.position += 1;
        if self.position == self.length {
            if let Some(next) = self.next.take() {
                self.current = next;
            }
            self.next = self.queued.take();
            self.position = 0;
        }
    }
}
