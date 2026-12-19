//! Track-occurrence attribution on the acknowledged socket output timeline.

use super::*;

struct Occurrence {
    index: usize,
    track: String,
    start: u64,
    end: Option<u64>,
    programme_end: Option<u64>,
    source_end: Option<SourcePosition>,
    sample_rate: u32,
    started_at: u64,
    position: SourcePosition,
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
            source_end: None,
            sample_rate,
            started_at: clock::now_seconds(),
            position: original
                .map(|source| SourcePosition {
                    frames: source.position_samples,
                    sample_rate: source.source_rate,
                })
                .or(frame.source_position)
                .unwrap_or(SourcePosition {
                    frames: frame.position_ms.unwrap_or(0),
                    sample_rate: 1_000,
                }),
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
        occurrence.source_end = frame.source_end;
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
        let position = Self::position_at(occurrence, frames, 1_000);
        Some((occurrence.index, position, at_end))
    }

    pub(super) fn pcm_seek_source_index(&self, consumed: u64) -> Option<usize> {
        // A successor's marker may already be buffered at this boundary. A
        // seek still targets the source of the last acknowledged programme frame.
        self.occurrences
            .iter()
            .rev()
            .find(|entry| {
                entry.start < consumed && entry.programme_end.or(entry.end) != Some(entry.start)
            })
            .map(|entry| entry.index)
    }

    fn position_at(occurrence: &Occurrence, frames: u64, units_per_second: u64) -> u64 {
        let start = occurrence.position;
        let (played, rate) = Self::played(occurrence, frames);
        let source_rate = u128::from(start.sample_rate.max(1));
        let rate = u128::from(rate.max(1));
        let units = u128::from(units_per_second);
        // The seek is in source frames, while acknowledgements can be at a
        // different output rate. Round only after combining the two clocks.
        let estimated = (u128::from(start.frames) * rate + u128::from(played) * source_rate)
            * units
            / (source_rate * rate);
        let position = occurrence.source_end.map_or(estimated, |end| {
            let actual = u128::from(end.frames) * units / u128::from(end.sample_rate.max(1));
            // Conversion rounds the output length to a whole output frame.
            // Once the programme is consumed, the decoder supplies its exact end.
            if occurrence
                .programme_end
                .or(occurrence.end)
                .is_some_and(|end| frames >= end - occurrence.start)
            {
                actual
            } else {
                estimated.min(actual)
            }
        });
        u64::try_from(position).unwrap_or(u64::MAX)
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
                    let completed = occurrence.end == Some(consumed);
                    let start_us = Self::position_at(occurrence, 0, 1_000_000);
                    let end_us = Self::position_at(occurrence, frames, 1_000_000);
                    (
                        Listened {
                            index: occurrence.index,
                            source: source.clone(),
                            started_at: occurrence.started_at,
                            ms_played,
                            position_ms: Self::position_at(occurrence, frames, 1_000),
                            completed,
                            started_stamp: occurrence.started_stamp,
                            heard: vec![[start_us, end_us]],
                            end_us: completed.then_some(end_us),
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
