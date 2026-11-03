//! Track-occurrence attribution on the acknowledged socket output timeline.

use super::*;

struct Occurrence {
    index: usize,
    track: String,
    start: u64,
    end: Option<u64>,
    programme_end: Option<u64>,
    sample_rate: u32,
    started_at: u64,
    position_ms: u64,
    original: Option<DsdFacts>,
    started_stamp: u64,
}

#[derive(Default)]
pub(super) struct ListeningTimeline {
    occurrences: Vec<Occurrence>,
}

#[derive(Clone)]
pub(super) struct Listened {
    pub(super) index: usize,
    pub(super) source: TrackSource,
    pub(super) started_at: u64,
    pub(super) ms_played: u64,
    pub(super) position_ms: u64,
    pub(super) completed: bool,
    pub(super) started_stamp: u64,
    pub(super) heard: Vec<[u64; 2]>,
    pub(super) end_us: Option<u64>,
}

impl ListeningTimeline {
    pub(super) fn begin(
        &mut self,
        frame: &TrackFrame,
        sent: u64,
        sample_rate: u32,
        original: Option<DsdFacts>,
        sources: &[TrackSource],
    ) -> Result<(), StreamFailure> {
        if frame.index != self.occurrences.len()
            || frame.index >= MAX_QUEUE_TRACKS
            || frame.start_frame != sent
            || sources
                .get(frame.index)
                .is_none_or(|source| source.reference.to_token() != frame.track)
            || self
                .occurrences
                .last()
                .is_some_and(|previous| previous.end != Some(sent))
        {
            return Err(StreamFailure::STREAM_FAILED);
        }
        self.occurrences.push(Occurrence {
            index: frame.index,
            track: frame.track.clone(),
            start: sent,
            end: None,
            programme_end: None,
            sample_rate,
            started_at: clock::now_seconds(),
            position_ms: frame.position_ms.unwrap_or(0),
            original,
            started_stamp: aede_core::clock::now_nanoseconds(),
        });
        Ok(())
    }

    pub(super) fn end(&mut self, frame: &TrackEndFrame, sent: u64) -> Result<(), StreamFailure> {
        let occurrence = self
            .occurrences
            .last_mut()
            .ok_or(StreamFailure::STREAM_FAILED)?;
        if occurrence.index != frame.index
            || occurrence.track != frame.track
            || occurrence.end.is_some()
            || frame.end_frame != sent
            || frame
                .programme_end_frame
                .is_some_and(|end| end < occurrence.start || end > sent)
            || sent < occurrence.start
        {
            return Err(StreamFailure::STREAM_FAILED);
        }
        occurrence.end = Some(sent);
        occurrence.programme_end = frame.programme_end_frame;
        Ok(())
    }

    fn played(occurrence: &Occurrence, frames: u64) -> (u64, u32) {
        match occurrence.original {
            Some(original) => (
                frames.saturating_mul(16).min(
                    original
                        .source_samples
                        .saturating_sub(original.position_samples),
                ),
                original.source_rate,
            ),
            None => (frames, occurrence.sample_rate),
        }
    }

    pub(super) fn output_rate(&self) -> Option<u32> {
        self.occurrences.first().map(|entry| entry.sample_rate)
    }

    pub(super) fn original_cursor(&self, consumed: u64, seek_index: Option<usize>) -> Option<u64> {
        let occurrence = self
            .occurrences
            .iter()
            .rev()
            .find(|entry| entry.start <= consumed)?;
        let original = occurrence.original?;
        if seek_index.is_some_and(|index| index != occurrence.index)
            || (seek_index.is_none() && occurrence.end.is_some_and(|end| end <= consumed))
        {
            return Some(0);
        }
        let frames = consumed.saturating_sub(occurrence.start);
        let (played, _) = Self::played(occurrence, frames);
        Some(original.position_samples.saturating_add(played))
    }

    pub(super) fn cursor(&self, consumed: u64) -> Option<(usize, u64, bool)> {
        let occurrence = self
            .occurrences
            .iter()
            .rev()
            .find(|entry| entry.start <= consumed)?;
        let at_end = occurrence.end.is_some_and(|end| end <= consumed);
        let frames = consumed
            .min(
                occurrence
                    .programme_end
                    .or(occurrence.end)
                    .unwrap_or(consumed),
            )
            .saturating_sub(occurrence.start);
        let (played, rate) = Self::played(occurrence, frames);
        let position = Self::position(occurrence, played, rate);
        Some((occurrence.index, position, at_end))
    }

    fn position(occurrence: &Occurrence, played: u64, rate: u32) -> u64 {
        occurrence.original.map_or_else(
            || {
                occurrence
                    .position_ms
                    .saturating_add(frames_to_milliseconds(played, rate))
            },
            |original| {
                frames_to_milliseconds(original.position_samples.saturating_add(played), rate)
            },
        )
    }

    #[cfg(test)]
    pub(super) fn listens(&self, consumed: u64, sources: &[TrackSource]) -> Vec<Listened> {
        self.coverage(consumed, sources)
            .into_iter()
            .filter(|listen| listen.ms_played > 0)
            .collect()
    }

    pub(super) fn coverage(&self, consumed: u64, sources: &[TrackSource]) -> Vec<Listened> {
        self.acknowledged(consumed, sources)
            .into_iter()
            .map(|(listen, _, _)| listen)
            .collect()
    }

    pub(super) fn acknowledged(
        &self,
        consumed: u64,
        sources: &[TrackSource],
    ) -> Vec<(Listened, u64, u32)> {
        self.occurrences
            .iter()
            .filter_map(|occurrence| {
                let consumed = consumed.min(occurrence.end.unwrap_or(consumed));
                let frames = consumed
                    .min(occurrence.programme_end.unwrap_or(consumed))
                    .saturating_sub(occurrence.start);
                let (played, rate) = Self::played(occurrence, frames);
                let ms_played = frames_to_milliseconds(played, rate);
                let source = sources.get(occurrence.index)?;
                (frames > 0).then(|| {
                    (
                        Listened {
                            index: occurrence.index,
                            source: source.clone(),
                            started_at: occurrence.started_at,
                            ms_played,
                            position_ms: Self::position(occurrence, played, rate),
                            completed: occurrence.end.is_some_and(|end| consumed == end),
                            started_stamp: occurrence.started_stamp,
                            heard: vec![[
                                occurrence.original.map_or(
                                    occurrence.position_ms.saturating_mul(1000),
                                    |original| micros(original.position_samples, rate),
                                ),
                                occurrence
                                    .original
                                    .map_or(
                                        occurrence.position_ms.saturating_mul(1000),
                                        |original| micros(original.position_samples, rate),
                                    )
                                    .saturating_add(micros(played, rate)),
                            ]],
                            end_us: occurrence.end.filter(|end| consumed == *end).map(|_| {
                                occurrence
                                    .original
                                    .map_or(
                                        occurrence.position_ms.saturating_mul(1000),
                                        |original| micros(original.position_samples, rate),
                                    )
                                    .saturating_add(micros(played, rate))
                            }),
                        },
                        played,
                        rate,
                    )
                })
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "playback_api_history_tests.rs"]
mod tests;

fn micros(frames: u64, rate: u32) -> u64 {
    u64::try_from(u128::from(frames) * 1_000_000 / u128::from(rate.max(1))).unwrap_or(u64::MAX)
}
