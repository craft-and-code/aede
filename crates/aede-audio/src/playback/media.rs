//! Live decoded media reuses the same source and post-processing stages as catalogue playback.

use super::{Normalization, PlaybackProfile, PostProcessor, SourceGain, SourceProcessor};

/// Bounded stereo PCM from an external decoder. Processing and filter history stay in float64.
/// The caller owns decoding, media clocks, permissions and the one final device conversion.
pub struct MediaProcessor {
    output_rate: u32,
    profile: PlaybackProfile,
    source: SourceProcessor,
    post: PostProcessor,
}

fn media_profile(mut profile: PlaybackProfile) -> PlaybackProfile {
    // A live/opaque player supplies no trustworthy integrated track or album evidence.
    // Retain the user's stored preference, but never invent normalization for this voice.
    profile.normalize = Normalization::Off;
    profile.legacy = false;
    profile
}

impl MediaProcessor {
    /// Prepare shared gain/tone, rate conversion, EQ/FIR, crossfeed and final protection.
    pub fn new(
        input_rate: u32,
        output_rate: u32,
        profile: PlaybackProfile,
        volume: f64,
    ) -> Result<Self, String> {
        let profile = media_profile(profile);
        if profile
            .render
            .output_rate
            .is_some_and(|rate| rate != output_rate)
        {
            return Err("The requested output clock was not admitted by the device.".into());
        }
        let controls = profile.prepare(
            output_rate,
            SourceGain::Unprocessed {
                gain_db: 0.,
                peak: None,
            },
        )?;
        let mut source = SourceProcessor::with_quality(output_rate, profile.render.quality);
        source.begin_output_filtered(
            0,
            input_rate,
            controls.tone,
            controls.gain_db,
            true,
            profile
                .pre_downmix
                .as_deref()
                .filter(|p| p.enabled)
                .cloned(),
        )?;
        let mut post = PostProcessor::new(output_rate, profile.effects.clone(), volume)?;
        post.observe_source_controls(Some(controls))?;
        Ok(Self {
            output_rate,
            profile,
            source,
            post,
        })
    }

    /// Process one bounded complete block on a producer thread, never in a device callback.
    /// Invalid frames or volume are refused before advancing the existing filter state.
    pub fn push(&mut self, frames: &[[f64; 2]], volume: f64) -> Result<Vec<[f64; 2]>, String> {
        if frames.len() > 8192 {
            return Err("External media PCM block is too large.".into());
        }
        super::post::validate_input(&[], volume)?;
        for frame in frames {
            super::post::validate_input(frame, volume)?;
        }
        let mut ready = Vec::new();
        for part in self.source.push(frames)? {
            for frame in part.frames {
                self.post.push(frame, volume)?;
                while let Some(frame) = self.post.pop() {
                    ready.push(frame);
                }
            }
        }
        Ok(ready)
    }

    /// Update live tone/filters against captured headroom, protection and physical I/O.
    /// Clock, speaker and limiter changes take effect on reopen. Filters valid only at a
    /// requested future clock are deferred, as in catalogue playback, without stopping audio.
    pub fn update(&mut self, profile: PlaybackProfile) -> Result<(), String> {
        let next = media_profile(profile);
        let filters = self.profile.live_filter_profile(&next, self.output_rate)?;
        let mut controls_profile = self.profile.clone();
        controls_profile.bass = next.bass;
        controls_profile.treble = next.treble;
        controls_profile.preamp = next.preamp;
        let controls = controls_profile.prepare(
            self.output_rate,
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
        self.source
            .update_controls(0, controls.tone, controls.gain_db)?;
        self.post.observe_source_controls(Some(controls))?;
        // The final live pipeline already reserves the new filter bound relative to this
        // captured source reference; preparing source gain from the new FIR would do it twice.
        self.profile = controls_profile;
        Ok(())
    }

    /// Digital processing evidence; no source loudness, original-bit or hardware claim is inferred.
    pub fn diagnostics(&self) -> crate::dsp::effects::DspDiagnostics {
        self.post.diagnostics()
    }

    /// Controls admitted by this open pipeline, excluding settings deferred until reopen.
    pub fn active_profile(&self) -> PlaybackProfile {
        let mut profile = self.profile.clone();
        profile.effects = self.post.active_profile().clone();
        profile
    }

    /// Actual configured output clock, independent of the decoder's input clock.
    pub fn output_rate(&self) -> u32 {
        self.output_rate
    }
}

#[cfg(test)]
#[path = "media_tests.rs"]
mod tests;
