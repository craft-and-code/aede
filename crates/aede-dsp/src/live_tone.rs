//! Prepared shelf branches crossfade by whole frames; repeated edits coalesce to one target.
use crate::{DspError, PcmFormat, ToneControls, tone::ToneEq};
#[derive(Clone, Debug)]
struct Target {
    filters: Option<ToneEq>,
    bound: f64,
}
impl Target {
    fn new(format: PcmFormat, controls: ToneControls) -> Result<Self, DspError> {
        Ok(Self {
            filters: if controls.is_flat() {
                None
            } else {
                Some(ToneEq::new(format, controls)?)
            },
            bound: 10_f64.powf(-f64::from(controls.safe_preamp_db()) / 20.),
        })
    }
    fn run(&mut self, channel: usize, value: f64) -> f64 {
        self.filters
            .as_mut()
            .map_or(value, |filters| filters.run(channel, value))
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
                filters: None,
                bound: 1.,
            },
            next: None,
            queued: None,
            position: 0,
            length: 1,
        }
    }
}
impl LiveTone {
    pub fn fixed(format: PcmFormat, controls: ToneControls) -> Result<Self, DspError> {
        Ok(Self {
            current: Target::new(format, controls)?,
            ..Self::default()
        })
    }
    pub fn transition(
        &mut self,
        format: PcmFormat,
        controls: ToneControls,
    ) -> Result<(), DspError> {
        let target = Target::new(format, controls)?;
        self.length = (format.sample_rate() / 100).max(1);
        if self.next.is_some() {
            self.queued = Some(target);
        } else {
            self.next = Some(target);
            self.position = 0;
        }
        Ok(())
    }
    pub fn bound(&self) -> f64 {
        self.current
            .bound
            .max(self.next.as_ref().map_or(1., |t| t.bound))
            .max(self.queued.as_ref().map_or(1., |t| t.bound))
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
