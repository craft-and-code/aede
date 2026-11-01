//! Track attribution through buffered channel filters; original frames exclude the final tail.
use super::{Error, Processor};
use crate::session::TrackSpan;
use std::collections::VecDeque;
struct Visit {
    token: usize,
    remaining: usize,
    sealed: bool,
}
pub struct Stage {
    processor: Processor,
    channels: usize,
    visits: VecDeque<Visit>,
    last: Option<usize>,
    finished: bool,
    pub samples: Vec<f32>,
    pub spans: Vec<TrackSpan>,
    pub tail: Vec<f32>,
}
impl Stage {
    pub fn new(processor: Processor) -> Self {
        let channels = processor.channels();
        Self {
            processor,
            channels,
            visits: VecDeque::new(),
            last: None,
            finished: false,
            samples: Vec::new(),
            spans: Vec::new(),
            tail: Vec::new(),
        }
    }
    pub fn begin(&mut self, token: usize) -> Result<(), Error> {
        if self.finished || self.visits.back().is_some_and(|v| !v.sealed) {
            return Err(Error::InvalidProfile);
        }
        self.visits.push_back(Visit {
            token,
            remaining: 0,
            sealed: false,
        });
        self.last = Some(token);
        Ok(())
    }
    pub fn push(&mut self, samples: &[f32]) -> Result<(), Error> {
        if self.finished
            || !samples.len().is_multiple_of(self.channels)
            || !self.visits.back().is_some_and(|v| !v.sealed)
        {
            return Err(Error::InvalidPcm);
        }
        // Validate before changing attribution, including the processor's per-call bound.
        if samples.len() / self.channels > 4096
            || samples.iter().any(|v| !v.is_finite() || v.abs() > 1e12)
        {
            return Err(Error::InvalidPcm);
        }
        let v = self.visits.back_mut().ok_or(Error::InvalidProfile)?;
        v.remaining = v
            .remaining
            .checked_add(samples.len() / self.channels)
            .ok_or(Error::InvalidPcm)?;
        let out = self.processor.push(samples)?.to_vec();
        self.collect(&out, false)
    }
    pub fn end(&mut self) -> Result<(), Error> {
        let v = self
            .visits
            .back_mut()
            .filter(|v| !v.sealed)
            .ok_or(Error::InvalidProfile)?;
        v.sealed = true;
        self.collect(&[], false)
    }
    pub fn finish(&mut self) -> Result<(), Error> {
        if self.visits.back().is_some_and(|v| !v.sealed) {
            return Err(Error::InvalidProfile);
        }
        self.samples.clear();
        self.spans.clear();
        self.tail.clear();
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        let out = self.processor.finish()?.to_vec();
        self.collect(&out, true)?;
        if !self.visits.is_empty() {
            return Err(Error::InvalidPcm);
        }
        Ok(())
    }
    fn collect(&mut self, out: &[f32], ending: bool) -> Result<(), Error> {
        self.samples.clear();
        self.spans.clear();
        self.tail.clear();
        let mut at = 0;
        while let Some(v) = self.visits.front_mut() {
            let count = v.remaining.min((out.len() - at) / self.channels);
            let start = self.samples.len();
            self.samples
                .extend_from_slice(&out[at..at + count * self.channels]);
            at += count * self.channels;
            v.remaining -= count;
            let complete = v.sealed && v.remaining == 0;
            if count > 0 || complete {
                self.spans.push(TrackSpan {
                    token: v.token,
                    samples: start..self.samples.len(),
                    stats: Default::default(),
                    complete,
                });
            }
            if complete {
                self.visits.pop_front();
            } else {
                break;
            }
        }
        if at < out.len() {
            if !ending || self.last.is_none() {
                return Err(Error::InvalidPcm);
            }
            self.tail.extend_from_slice(&out[at..]);
        }
        Ok(())
    }
}
