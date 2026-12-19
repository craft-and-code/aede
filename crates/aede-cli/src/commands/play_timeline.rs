//! Bounded occurrence positions shared by terminal progress and lyric cues.

use std::collections::VecDeque;
use std::io;
use std::sync::Arc;

use aede_dsp::PcmFormat;

use super::order::PlaybackCheckpoint;
use crate::ui;

pub(super) const MAX_PENDING: usize = 64;

#[derive(Default)]
pub(super) struct EstimatedPcmClock {
    anchor: Option<(u64, u64)>,
}

impl EstimatedPcmClock {
    pub(super) fn submitted(
        &mut self,
        previous_frames: u64,
        next_frames: u64,
        active_ms: u64,
        sample_rate: u32,
    ) {
        if next_frames > previous_frames
            && (self.anchor.is_none() || self.frames_at(active_ms, sample_rate) > previous_frames)
        {
            // Time after the estimate reached the end of submitted PCM
            // cannot count toward frames that only arrive now.
            self.anchor = Some((active_ms, previous_frames));
        }
    }

    pub(super) fn progress_at(&self, active_ms: u64) -> (u64, u64) {
        self.anchor.map_or((0, 0), |(anchor_ms, frames)| {
            (frames, active_ms.saturating_sub(anchor_ms))
        })
    }

    fn frames_at(&self, active_ms: u64, sample_rate: u32) -> u64 {
        let (frames, elapsed_ms) = self.progress_at(active_ms);
        frames.saturating_add(elapsed_ms.saturating_mul(u64::from(sample_rate)) / 1_000)
    }
}

#[derive(Clone, Copy)]
pub(super) struct SourceOffset {
    frames: u64,
    rate: u32,
}

impl SourceOffset {
    pub(super) const ZERO: Self = Self {
        frames: 0,
        rate: 1_000,
    };

    pub(super) fn from_frames(frames: u64, format: PcmFormat) -> Self {
        Self {
            frames,
            rate: format.sample_rate(),
        }
    }

    #[cfg(test)]
    pub(super) fn from_milliseconds(milliseconds: u64) -> Self {
        Self {
            frames: milliseconds,
            rate: 1_000,
        }
    }

    pub(super) fn is_zero(self) -> bool {
        self.frames == 0
    }

    pub(super) fn position_ms(self, played_frames: u64, output_rate: u32) -> u64 {
        // A seek uses the source clock and playback uses the output clock.
        // Their fractional milliseconds can add up to a whole millisecond.
        let source_rate = u128::from(self.rate);
        let output_rate = u128::from(output_rate);
        let position = (u128::from(self.frames) * output_rate
            + u128::from(played_frames) * source_rate)
            * 1_000
            / (source_rate * output_rate);
        u64::try_from(position).unwrap_or(u64::MAX)
    }
}

struct Visit {
    token: usize,
    label: String,
    offset: SourceOffset,
    estimated_duration_ms: Option<u64>,
    source_duration_ms: Option<u64>,
    start_byte: Option<u64>,
    end_byte: u64,
    complete: bool,
    playback: Option<(usize, Arc<PlaybackCheckpoint>)>,
}

impl Visit {
    fn first_frame(&self, frame_bytes: u64) -> Option<u64> {
        let frame = self.start_byte?.div_ceil(frame_bytes);
        (frame < self.end_byte / frame_bytes).then_some(frame)
    }
}

pub(super) struct CommandTarget {
    pub(super) token: usize,
    pub(super) index: usize,
    pub(super) position_ms: u64,
    pub(super) checkpoint: Arc<PlaybackCheckpoint>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Position<'a> {
    pub(super) token: usize,
    pub(super) output_frames: u64,
    pub(super) position_ms: u64,
    pub(super) duration_ms: Option<u64>,
    pub(super) label: &'a str,
    pub(super) estimated: bool,
    pub(super) completed: bool,
}

pub(super) struct PlaybackTimeline {
    visits: VecDeque<Visit>,
    last_completed: Option<Visit>,
    submitted_bytes: u64,
    format: Option<PcmFormat>,
    estimated_clock: EstimatedPcmClock,
}

impl PlaybackTimeline {
    pub(super) fn new() -> Self {
        Self {
            visits: VecDeque::new(),
            last_completed: None,
            submitted_bytes: 0,
            format: None,
            estimated_clock: EstimatedPcmClock::default(),
        }
    }

    pub(super) fn has_capacity(&self) -> bool {
        self.visits.len() < MAX_PENDING
    }

    pub(super) fn reset_output(&mut self) {
        self.visits.clear();
        self.last_completed = None;
        self.submitted_bytes = 0;
        self.format = None;
        self.estimated_clock = EstimatedPcmClock::default();
    }

    pub(super) fn begin(
        &mut self,
        token: usize,
        format: PcmFormat,
        offset: SourceOffset,
        duration_ms: Option<u64>,
        label: &str,
    ) -> io::Result<()> {
        if !self.has_capacity() {
            return Err(io::Error::other("playback lookahead is full"));
        }
        if self.format.is_some_and(|held| held != format) {
            return Err(io::Error::other(
                "playback output format changed without a reset",
            ));
        }
        self.format = Some(format);
        self.visits.push_back(Visit {
            token,
            label: ui::truncate(&ui::literal(label).replace(['\n', '\t'], " "), 80),
            offset,
            estimated_duration_ms: duration_ms,
            source_duration_ms: None,
            start_byte: None,
            end_byte: self.submitted_bytes,
            complete: false,
            playback: None,
        });
        Ok(())
    }

    pub(super) fn bind_playback(
        &mut self,
        token: usize,
        index: usize,
        checkpoint: Arc<PlaybackCheckpoint>,
    ) -> io::Result<()> {
        let visit = self
            .visits
            .iter_mut()
            .find(|visit| visit.token == token)
            .ok_or_else(|| io::Error::other("playback order refers to an unknown occurrence"))?;
        visit.playback = Some((index, checkpoint));
        Ok(())
    }

    pub(super) fn submitted(
        &mut self,
        token: usize,
        count: usize,
        active_ms: u64,
    ) -> io::Result<()> {
        let index = self
            .visits
            .iter()
            .position(|visit| visit.token == token)
            .ok_or_else(|| io::Error::other("playback output refers to an unknown occurrence"))?;
        if count > 0 {
            let start = self.submitted_bytes;
            self.append_pcm(count, active_ms)?;
            let visit = &mut self.visits[index];
            visit.start_byte.get_or_insert(start);
            visit.end_byte = self.submitted_bytes;
        }
        Ok(())
    }

    pub(super) fn padding(&mut self, count: usize, active_ms: u64) -> io::Result<()> {
        // The device consumes filter tails without adding source time to a visit.
        self.append_pcm(count, active_ms)
    }

    fn append_pcm(&mut self, count: usize, active_ms: u64) -> io::Result<()> {
        let next = self
            .submitted_bytes
            .checked_add(count as u64)
            .ok_or_else(|| io::Error::other("playback output counter exhausted"))?;
        if let Some(format) = self.format {
            let frame_bytes = u64::from(format.channels()) * 8;
            self.estimated_clock.submitted(
                self.submitted_bytes / frame_bytes,
                next / frame_bytes,
                active_ms,
                format.sample_rate(),
            );
        }
        self.submitted_bytes = next;
        Ok(())
    }

    pub(super) fn submitted_frames(&self) -> u64 {
        self.format.map_or(0, |format| {
            self.submitted_bytes / (u64::from(format.channels()) * 8)
        })
    }

    /// Marks a visit complete and reports whether it submitted audio.
    pub(super) fn completed(&mut self, token: usize) -> io::Result<bool> {
        let frame_bytes = self.format.map(|format| u64::from(format.channels()) * 8);
        let visit = self
            .visits
            .iter_mut()
            .find(|visit| visit.token == token)
            .ok_or_else(|| io::Error::other("playback end refers to an unknown occurrence"))?;
        visit.complete = true;
        Ok(frame_bytes
            .and_then(|bytes| visit.first_frame(bytes))
            .is_some())
    }

    pub(super) fn set_duration(&mut self, token: usize, duration_ms: u64) -> io::Result<()> {
        let visit = self
            .visits
            .iter_mut()
            .find(|visit| visit.token == token)
            .ok_or_else(|| io::Error::other("playback duration refers to an unknown occurrence"))?;
        visit.source_duration_ms = Some(duration_ms);
        Ok(())
    }

    pub(super) fn position(
        &mut self,
        consumed_frames: Option<u64>,
        active_ms: u64,
    ) -> Option<Position<'_>> {
        self.position_at(consumed_frames, active_ms, false)
    }

    fn position_at(
        &mut self,
        consumed_frames: Option<u64>,
        active_ms: u64,
        hold_at_boundary: bool,
    ) -> Option<Position<'_>> {
        let format = self.format?;
        let frame_bytes = u64::from(format.channels()) * 8;
        let submitted_frames = self.submitted_bytes / frame_bytes;
        let played_frames = consumed_frames
            .unwrap_or_else(|| {
                self.estimated_clock
                    .frames_at(active_ms, format.sample_rate())
            })
            .min(submitted_frames);
        while self
            .visits
            .front()
            .is_some_and(|visit| visit.complete && played_frames >= visit.end_byte / frame_bytes)
        {
            if let Some(visit) = self.visits.pop_front()
                && visit.first_frame(frame_bytes).is_some()
            {
                self.last_completed = Some(visit);
            }
        }
        // At a shared boundary the display can show the new track at 0:00,
        // but a command still targets the track that supplied the last frame.
        let hold_previous = hold_at_boundary && self.last_completed.is_some();
        let (visit, completed) = match self.visits.front() {
            Some(visit)
                if visit.first_frame(frame_bytes).is_some_and(|first_frame| {
                    played_frames > first_frame || (played_frames == first_frame && !hold_previous)
                }) =>
            {
                (visit, false)
            }
            _ => (self.last_completed.as_ref()?, true),
        };
        let start_frame = visit.first_frame(frame_bytes)?;
        if played_frames < start_frame {
            return None;
        }
        let heard_frames = played_frames.min(visit.end_byte / frame_bytes) - start_frame;
        // The converter's final output frame can extend past decoded source EOF.
        let position_ms = visit
            .offset
            .position_ms(heard_frames, format.sample_rate())
            .min(visit.source_duration_ms.unwrap_or(u64::MAX));
        Some(Position {
            token: visit.token,
            output_frames: played_frames,
            position_ms,
            duration_ms: visit.source_duration_ms.or(visit.estimated_duration_ms),
            label: &visit.label,
            estimated: consumed_frames.is_none(),
            completed,
        })
    }

    pub(super) fn command_target(
        &mut self,
        consumed_frames: Option<u64>,
        active_ms: u64,
    ) -> Option<CommandTarget> {
        let position = self
            .position_at(consumed_frames, active_ms, true)
            .map(|position| (position.token, position.position_ms));
        let (token, position_ms) = position.or_else(|| {
            self.visits
                .front()
                .map(|visit| (visit.token, visit.offset.position_ms(0, 1_000)))
        })?;
        let visit = self
            .visits
            .front()
            .filter(|visit| visit.token == token)
            .or_else(|| {
                self.last_completed
                    .as_ref()
                    .filter(|visit| visit.token == token)
            })?;
        let (index, checkpoint) = visit.playback.as_ref()?;
        Some(CommandTarget {
            token,
            index: *index,
            position_ms,
            checkpoint: checkpoint.clone(),
        })
    }
}

#[cfg(test)]
#[path = "play_timeline_tests.rs"]
mod tests;
