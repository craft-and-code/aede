//! Prepared speaker rendering with source attribution kept through filter/lookahead latency.
use super::{PlaybackProfile, SourceGain};
use crate::dsp::{
    PcmFormat, ProcessStats, StereoDownmixer,
    session::{PcmSession, SessionBlock, TrackSpan},
};
use std::{collections::VecDeque, ops::Range};

struct Visit {
    token: usize,
    remaining: u64,
    sealed: bool,
    controls: super::PreparedControls,
    filter: Option<crate::dsp::multichannel::Profile>,
}
/// Output samples, attribution and explicit causal tail; tails are not source/listening time.
pub struct PlaybackBlock<'a> {
    /// Complete admitted-channel device-clock PCM after final protection.
    pub samples: &'a [f64],
    /// The same samples as f64le transport bytes.
    pub f64le: &'a [u8],
    /// Source occurrence spans; a final tail has its own span.
    pub spans: &'a [TrackSpan],
    /// Sample indices of the causal tail in this block, empty outside finalization.
    pub tail_samples: Range<usize>,
}
/// One application-independent session for compatible local or already-normalized PCM sources.
/// Mixing applications can use the same source/post processors separately around their mixer.
pub struct PlaybackSession {
    input: PcmFormat,
    output: PcmFormat,
    profile: PlaybackProfile,
    source: PcmSession,
    post: super::channel_post::ChannelPost,
    downmix: Option<StereoDownmixer>,
    mapping: Option<super::SpeakerMapper>,
    pre: Option<crate::dsp::multichannel::Stage>,
    pre_source_active: bool,
    pre_tail: Option<(usize, super::PreparedControls)>,
    pre_last_controls: Option<super::PreparedControls>,
    scratch: Vec<f64>,
    visits: VecDeque<Visit>,
    finalizing: bool,
    tail_remaining: usize,
    samples: Vec<f64>,
    bytes: Vec<u8>,
    spans: Vec<TrackSpan>,
    tail: Range<usize>,
}
impl PlaybackSession {
    /// Prepare every filter and admission check outside the callback, without opening a device.
    pub fn new(
        input: PcmFormat,
        rate: u32,
        profile: PlaybackProfile,
        volume: f64,
    ) -> Result<Self, String> {
        Self::with_output_layout(
            input,
            rate,
            crate::dsp::ChannelLayout::STEREO,
            profile,
            volume,
        )
    }
    /// Preserve an admitted original speaker layout (up to 7.1), or explicitly downmix to stereo.
    /// Stereo-only headphone/output corrections are refused for a multichannel speaker route.
    pub fn with_output_layout(
        input: PcmFormat,
        rate: u32,
        layout: crate::dsp::ChannelLayout,
        profile: PlaybackProfile,
        volume: f64,
    ) -> Result<Self, String> {
        if input.channels() <= 2 && !matches!(input.layout().mask(), Some(0x1 | 0x3 | 0x4)) {
            return Err("Playback requires conventional mono/stereo source positions.".into());
        }
        if layout != crate::dsp::ChannelLayout::STEREO
            && (!(3..=8).contains(&layout.channels()) || layout.ffmpeg_name().is_none())
        {
            return Err("Unsupported playback output speaker layout.".into());
        }
        profile.validate()?;
        if profile
            .render
            .output_rate
            .is_some_and(|requested| requested != rate)
        {
            return Err("The requested output clock was not admitted by the device.".into());
        }
        let source_format =
            PcmFormat::with_layout(input.sample_rate(), layout).map_err(|e| e.to_string())?;
        let output = PcmFormat::with_layout(rate, layout).map_err(|e| e.to_string())?;
        let source = (if profile.requires_post() {
            PcmSession::unclipped_with_quality
        } else {
            PcmSession::with_quality
        })(source_format, rate, profile.tone()?, profile.render.quality)
        .map_err(|e| e.to_string())?;
        let downmix = (input.channels() > 2 && output.channels() == 2)
            .then(|| StereoDownmixer::new(input.layout()).map_err(|e| e.to_string()))
            .transpose()?;
        let pre = profile
            .pre_downmix
            .as_ref()
            .filter(|p| p.enabled)
            .map(|p| {
                crate::dsp::multichannel::Processor::new(
                    input.sample_rate(),
                    input.layout(),
                    (**p).clone(),
                )
                .map(crate::dsp::multichannel::Stage::new)
                .map_err(|e| e.to_string())
            })
            .transpose()?;
        let mapping = (output.channels() > 2 && input.layout() != output.layout())
            .then(|| super::SpeakerMapper::new(input.layout(), output.layout()))
            .transpose()?;
        let post = super::channel_post::ChannelPost::new(
            rate,
            usize::from(output.channels()),
            profile.effects.clone(),
            volume,
        )?;
        Ok(Self {
            input,
            output,
            profile,
            source,
            post,
            downmix,
            mapping,
            pre,
            pre_source_active: false,
            pre_tail: None,
            pre_last_controls: None,
            scratch: Vec::new(),
            visits: VecDeque::new(),
            finalizing: false,
            tail_remaining: 0,
            samples: Vec::new(),
            bytes: Vec::new(),
            spans: Vec::new(),
            tail: 0..0,
        })
    }
    /// Crossfade a validated filter-only update while preserving source gain and frame ownership.
    pub fn transition_filters(
        &mut self,
        effects: crate::dsp::effects::Profile,
    ) -> Result<(), String> {
        self.post.transition_to(effects)
    }
    /// Generated PCM diagnostics; source gain refers to the last submitted source span.
    pub fn diagnostics(&self) -> crate::dsp::effects::DspDiagnostics {
        self.post.diagnostics()
    }
    /// Admit a source whose gain plan was prepared at a stated reference target.
    pub fn begin_reference_track(
        &mut self,
        token: usize,
        gain_db: Option<f64>,
        peak: Option<f64>,
        reference: f64,
    ) -> Result<(), String> {
        self.begin_reference_track_filtered(token, gain_db, peak, reference, None)
    }
    /// A local source's normalization/album gain is already resolved; retain its separate source EQ.
    pub fn begin_reference_track_filtered(
        &mut self,
        token: usize,
        gain_db: Option<f64>,
        peak: Option<f64>,
        reference: f64,
        filter: Option<crate::dsp::multichannel::Profile>,
    ) -> Result<(), String> {
        self.begin_reference_track_with_controls(token, gain_db, peak, reference, filter)
            .map(|_| ())
    }
    /// Begin the same occurrence and return its admitted source gain and preventive headroom.
    pub fn begin_reference_track_with_controls(
        &mut self,
        token: usize,
        gain_db: Option<f64>,
        peak: Option<f64>,
        reference: f64,
        filter: Option<crate::dsp::multichannel::Profile>,
    ) -> Result<super::PreparedControls, String> {
        let gain = self.profile.reference_gain(gain_db, peak, reference)?;
        self.begin_track_filtered(token, gain, filter)
    }
    // Native unmeasured sources have one live occurrence, without invented loudness evidence.
    pub(super) fn update_unmeasured(&mut self, mut next: PlaybackProfile) -> Result<(), String> {
        next.normalize = super::Normalization::Off;
        next.legacy = false;
        next.validate()?;
        if self.finalizing || self.visits.len() != 1 {
            return Err("Native source is no longer active.".into());
        }
        let filters = self
            .profile
            .live_filter_profile(&next, self.output.sample_rate())?;
        let mut profile = self.profile.clone();
        profile.bass = next.bass;
        profile.treble = next.treble;
        profile.preamp = next.preamp;
        let controls = profile.prepare(
            self.output.sample_rate(),
            SourceGain::Unprocessed {
                gain_db: 0.,
                peak: None,
            },
        )?;
        if let Some(filters) = filters
            && &filters.effects != self.post.active_profile()
        {
            self.post.transition_to(filters.effects)?;
        }
        // Keep the captured source headroom; the live post stage reserves new filter gain.
        // Replacing profile.effects here would attenuate the next control edit twice.
        self.source
            .update_controls(0, controls.tone, controls.gain_db)
            .map_err(|e| e.to_string())?;
        if let Some(visit) = self.visits.back_mut() {
            visit.controls = controls;
        }
        if self.pre_last_controls.is_some() {
            self.pre_last_controls = Some(controls);
        }
        self.profile = profile;
        Ok(())
    }
    /// Source format captured for this continuous group.
    pub fn input_format(&self) -> PcmFormat {
        self.input
    }
    /// Controls admitted by this session, excluding settings deferred until reopen.
    pub fn active_profile(&self) -> PlaybackProfile {
        let mut profile = self.profile.clone();
        profile.effects = self.post.active_profile().clone();
        profile
    }
    /// Admitted device-clock speaker format; a mono device explicitly averages the protected front pair.
    pub fn output_format(&self) -> PcmFormat {
        self.output
    }
    /// Begin a distinct source occurrence with explicit normalization ownership.
    pub fn begin_track(&mut self, token: usize, gain: SourceGain) -> Result<(), String> {
        self.begin_track_filtered(token, gain, None).map(|_| ())
    }
    fn begin_track_filtered(
        &mut self,
        token: usize,
        gain: SourceGain,
        filter: Option<crate::dsp::multichannel::Profile>,
    ) -> Result<super::PreparedControls, String> {
        if self.finalizing || self.visits.iter().any(|visit| visit.token == token) {
            return Err("Invalid playback occurrence or finished session.".into());
        }
        PcmSession::validate_source_filter(
            PcmFormat::with_layout(self.input.sample_rate(), self.output.layout())
                .map_err(|e| e.to_string())?,
            filter.as_ref(),
        )
        .map_err(|e| e.to_string())?;
        let controls = self.profile.prepare(self.output.sample_rate(), gain)?;
        if let Some(pre) = &mut self.pre {
            pre.begin(token).map_err(|e| e.to_string())?;
        } else {
            self.source
                .set_source_filter(filter.clone())
                .map_err(|e| e.to_string())?;
            self.source
                .begin_track(token, controls.gain_db)
                .map_err(|e| e.to_string())?;
        }
        self.visits.push_back(Visit {
            token,
            remaining: 0,
            sealed: false,
            controls,
            filter,
        });
        Ok(controls)
    }
    /// Submit original channel-order PCM. Local volume is applied once before the final protector.
    pub fn push_source(
        &mut self,
        samples: &[f64],
        volume: f64,
    ) -> Result<PlaybackBlock<'_>, String> {
        if self.finalizing
            || !volume.is_finite()
            || !(0. ..=1.).contains(&volume)
            || !samples
                .len()
                .is_multiple_of(usize::from(self.input.channels()))
            || samples.iter().any(|v| !v.is_finite() || v.abs() > 1e12)
        {
            return Err("Invalid PCM, volume or finished playback session.".into());
        }
        self.clear();
        if self.pre.is_some() {
            let channels = usize::from(self.input.channels());
            // Empty submissions still pass through the source lifecycle admission.
            for chunk in samples
                .chunks(4096 * channels)
                .chain(samples.is_empty().then_some(samples))
            {
                self.pre
                    .as_mut()
                    .ok_or("Missing source stage.")?
                    .push(chunk)
                    .map_err(|e| e.to_string())?;
                if !chunk.is_empty() {
                    self.pre_last_controls = self.visits.back().map(|v| v.controls);
                }
                self.consume_pre(volume)?;
            }
        } else {
            self.submit_source(samples, volume)?;
        }
        self.drain()?;
        Ok(self.block())
    }
    fn submit_source(&mut self, samples: &[f64], volume: f64) -> Result<(), String> {
        self.scratch.clear();
        if let Some(mapping) = &self.mapping {
            for source in samples.chunks_exact(usize::from(self.input.channels())) {
                let mut frame = [0.; 8];
                frame[..source.len()].copy_from_slice(source);
                self.scratch.extend_from_slice(
                    &mapping.frame(frame)?[..usize::from(self.output.channels())],
                );
            }
        } else if let Some(downmix) = &self.downmix {
            self.scratch
                .resize(samples.len() / usize::from(self.input.channels()) * 2, 0.);
            downmix
                .process(samples, &mut self.scratch)
                .map_err(|e| e.to_string())?;
        } else if self.input.channels() == 1 {
            self.scratch.extend(samples.iter().flat_map(|v| [*v, *v]));
        } else {
            self.scratch.extend_from_slice(samples);
        }
        let block = self
            .source
            .push_source(&self.scratch)
            .map_err(|e| e.to_string())?;
        submit(
            &mut self.visits,
            &mut self.post,
            usize::from(self.output.channels()),
            block,
            volume,
            self.pre_tail,
            &mut self.tail_remaining,
        )?;
        Ok(())
    }
    fn consume_pre(&mut self, volume: f64) -> Result<(), String> {
        let pre = self.pre.as_ref().ok_or("Missing source stage.")?;
        let samples = pre.samples.clone();
        let spans = pre.spans.clone();
        for span in spans {
            if !self.pre_source_active {
                let controls = self
                    .visits
                    .iter()
                    .find(|v| v.token == span.token)
                    .ok_or("Unknown source channel occurrence.")?
                    .controls;
                // Empty visits must not replace the last nonempty source's
                // filter history: its channel-filter tail still passes here.
                if !span.samples.is_empty() {
                    let filter = self
                        .visits
                        .iter()
                        .find(|v| v.token == span.token)
                        .ok_or("Unknown source channel occurrence.")?
                        .filter
                        .clone();
                    self.source
                        .set_source_filter(filter)
                        .map_err(|e| e.to_string())?;
                }
                self.source
                    .begin_track(span.token, controls.gain_db)
                    .map_err(|e| e.to_string())?;
                // Buffered channel filters may release this visit after its live tone changed.
                self.source
                    .update_controls(span.token, controls.tone, controls.gain_db)
                    .map_err(|e| e.to_string())?;
                self.pre_source_active = true;
            }
            if !span.samples.is_empty() {
                self.submit_source(&samples[span.samples], volume)?;
            }
            if span.complete {
                let block = self.source.end_track().map_err(|e| e.to_string())?;
                submit(
                    &mut self.visits,
                    &mut self.post,
                    usize::from(self.output.channels()),
                    block,
                    volume,
                    None,
                    &mut self.tail_remaining,
                )?;
                self.pre_source_active = false;
            }
        }
        Ok(())
    }
    /// Seal only the decoded source; keep converter/FIR/detector state for a natural join.
    pub fn end_track(&mut self, volume: f64) -> Result<PlaybackBlock<'_>, String> {
        validate_volume(volume)?;
        self.clear();
        if let Some(pre) = &mut self.pre {
            pre.end().map_err(|e| e.to_string())?;
            self.consume_pre(volume)?;
        } else {
            let block = self.source.end_track().map_err(|e| e.to_string())?;
            submit(
                &mut self.visits,
                &mut self.post,
                usize::from(self.output.channels()),
                block,
                volume,
                None,
                &mut self.tail_remaining,
            )?;
        }
        self.drain()?;
        Ok(self.block())
    }
    /// Drain converter, lookahead and one causal tail; repeated finish returns no additional output.
    pub fn finish(&mut self, volume: f64) -> Result<PlaybackBlock<'_>, String> {
        validate_volume(volume)?;
        self.clear();
        if self.finalizing {
            return Ok(self.block());
        }
        if let Some(pre) = &mut self.pre {
            pre.finish().map_err(|e| e.to_string())?;
            let tail = pre.tail.clone();
            self.consume_pre(volume)?;
            if !tail.is_empty() {
                let mut token = usize::MAX;
                while self.visits.iter().any(|v| v.token == token) {
                    token = token.checked_sub(1).ok_or("No tail token.")?;
                }
                let controls = self
                    .pre_last_controls
                    .ok_or("Missing final source controls.")?;
                self.pre_tail = Some((token, controls));
                let gain = controls.gain_db;
                self.source
                    .begin_track(token, gain)
                    .map_err(|e| e.to_string())?;
                self.submit_source(&tail, volume)?;
                let block = self.source.end_track().map_err(|e| e.to_string())?;
                submit(
                    &mut self.visits,
                    &mut self.post,
                    usize::from(self.output.channels()),
                    block,
                    volume,
                    self.pre_tail,
                    &mut self.tail_remaining,
                )?;
            }
        }
        let block = self.source.finish().map_err(|e| e.to_string())?;
        submit(
            &mut self.visits,
            &mut self.post,
            usize::from(self.output.channels()),
            block,
            volume,
            self.pre_tail,
            &mut self.tail_remaining,
        )?;
        self.tail_remaining += self.post.finish()?;
        self.finalizing = true;
        self.drain()?;
        if !self.visits.is_empty() || self.tail_remaining != 0 {
            return Err("Incomplete playback attribution at final output.".into());
        }
        Ok(self.block())
    }
    /// Final protector telemetry, separate from source analysis.
    pub fn stats(&self) -> Option<crate::dsp::effects::LimiterStats> {
        self.post.stats()
    }
    fn clear(&mut self) {
        self.samples.clear();
        self.bytes.clear();
        self.spans.clear();
        self.tail = 0..0;
    }
    fn block(&self) -> PlaybackBlock<'_> {
        PlaybackBlock {
            samples: &self.samples,
            f64le: &self.bytes,
            spans: &self.spans,
            tail_samples: self.tail.clone(),
        }
    }
    fn complete_ready(&mut self) {
        while self.visits.front().is_some_and(|v| {
            v.sealed
                && v.remaining == 0
                && (self.visits.len() > 1 || (self.finalizing && self.tail_remaining == 0))
        }) {
            let Some(visit) = self.visits.pop_front() else {
                break;
            };
            if let Some(last) = self
                .spans
                .last_mut()
                .filter(|span| span.token == visit.token)
            {
                last.complete = true;
            } else {
                let at = self.samples.len();
                self.spans.push(TrackSpan {
                    token: visit.token,
                    samples: at..at,
                    stats: ProcessStats::default(),
                    complete: true,
                });
            }
        }
    }
    fn drain(&mut self) -> Result<(), String> {
        self.complete_ready();
        while let Some(frame) = self.post.pop() {
            let visit = self
                .visits
                .front_mut()
                .ok_or("Unattributed playback output.")?;
            let tail = visit.remaining == 0;
            if tail {
                if !self.finalizing || !visit.sealed || self.tail_remaining == 0 {
                    return Err("Output exceeds the source timeline.".into());
                }
                self.tail_remaining -= 1;
            } else {
                visit.remaining -= 1;
            }
            let at = self.samples.len();
            let token = visit.token;
            let continues = self
                .spans
                .last()
                .is_some_and(|span| span.token == token && !span.complete)
                && (!tail || self.tail.end == at && self.tail.start < self.tail.end);
            if !continues {
                self.spans.push(TrackSpan {
                    token,
                    samples: at..at,
                    stats: ProcessStats::default(),
                    complete: false,
                });
            }
            self.samples
                .extend_from_slice(&frame[..usize::from(self.output.channels())]);
            self.bytes.extend(
                frame[..usize::from(self.output.channels())]
                    .iter()
                    .flat_map(|v| v.to_le_bytes()),
            );
            let span = self.spans.last_mut().ok_or("Missing playback span.")?;
            span.samples.end += usize::from(self.output.channels());
            span.stats.sample_peak = span.stats.sample_peak.max(
                frame[..usize::from(self.output.channels())]
                    .iter()
                    .map(|v| v.abs())
                    .fold(0., f64::max),
            );
            span.stats.overfull_samples += frame[..usize::from(self.output.channels())]
                .iter()
                .filter(|v| v.abs() > 1.)
                .count();
            if tail {
                if self.tail.is_empty() {
                    self.tail = at..at;
                }
                self.tail.end = at + usize::from(self.output.channels());
            }
            self.complete_ready();
        }
        Ok(())
    }
}
fn validate_volume(volume: f64) -> Result<(), String> {
    if volume.is_finite() && (0. ..=1.).contains(&volume) {
        Ok(())
    } else {
        Err("Invalid playback volume.".into())
    }
}
fn submit(
    visits: &mut VecDeque<Visit>,
    post: &mut super::channel_post::ChannelPost,
    channels: usize,
    block: SessionBlock<'_>,
    volume: f64,
    tail_token: Option<(usize, super::PreparedControls)>,
    tail_remaining: &mut usize,
) -> Result<(), String> {
    for span in block.spans {
        let is_tail = tail_token.is_some_and(|(token, _)| token == span.token);
        let token = if is_tail {
            visits.back().ok_or("Missing tail occurrence.")?.token
        } else {
            span.token
        };
        let visit = visits
            .iter_mut()
            .find(|visit| visit.token == token)
            .ok_or("Unknown playback source occurrence.")?;
        if is_tail {
            *tail_remaining = tail_remaining
                .checked_add(span.samples.len() / channels)
                .ok_or("Tail overflow.")?;
        } else {
            visit.remaining = visit
                .remaining
                .checked_add((span.samples.len() / channels) as u64)
                .ok_or("Playback frame count overflow.")?;
            visit.sealed |= span.complete;
        }
        if !span.samples.is_empty() {
            let controls = if is_tail {
                tail_token.map(|(_, controls)| controls)
            } else {
                Some(visit.controls)
            };
            post.observe_source_controls(controls)?;
        }
        for frame in block.samples[span.samples.clone()].chunks_exact(channels) {
            post.push(frame, volume)?;
        }
    }
    Ok(())
}
#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
