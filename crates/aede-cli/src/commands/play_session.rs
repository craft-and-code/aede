//! Local transport around the shared, continuous PCM processing session.

use std::collections::{BTreeMap, BTreeSet};

use aede_core::playback::exact_output::ExactOutputFormat;
use aede_core::playback::format::IntegerPcmFormat;
use aede_core::playback::session::TrackSpan;
#[cfg(test)]
use aede_core::playback::session::{PcmSession, SessionBlock};

#[path = "play_pcm_path.rs"]
mod pcm_path;
use aede_dsp::PcmFormat;
use pcm_path::{DriverBlock, Processing, SourceTrack};

use super::*;

pub(super) trait SessionOutput: PlaybackOutput {
    fn exact_needs_reopen(&mut self, _format: IntegerPcmFormat) -> Result<bool, Box<dyn Error>> {
        Err("exact native output is unavailable".into())
    }
    fn prepare_exact(
        &mut self,
        _format: IntegerPcmFormat,
    ) -> Result<ExactOutputFormat, Box<dyn Error>> {
        Err("exact native output is unavailable".into())
    }
    fn ensure_started(&mut self) -> Res {
        Ok(())
    }
    fn stopped_early(&mut self) -> Result<bool, Box<dyn Error>> {
        Ok(false)
    }
    fn abort(&mut self) -> Res {
        Ok(())
    }
    fn stage_description(&self) -> &'static str {
        "test output"
    }
    fn integer_description(&self) -> Option<&'static str> {
        None
    }
    fn needs_reopen(&mut self, format: PcmFormat) -> Result<bool, Box<dyn Error>>;
    fn prepare(&mut self, format: PcmFormat) -> Result<PcmFormat, Box<dyn Error>>;
    fn begin_drain(&mut self) -> Res;
    fn drain_progress(&mut self) -> Result<output::DrainProgress, Box<dyn Error>>;
    fn host_tail(&self) -> Duration;
    fn finish(&mut self) -> Res;
}

impl SessionOutput for LocalOutput {
    fn exact_needs_reopen(&mut self, format: IntegerPcmFormat) -> Result<bool, Box<dyn Error>> {
        self.exact_needs_reopen(format)
    }
    fn prepare_exact(
        &mut self,
        format: IntegerPcmFormat,
    ) -> Result<ExactOutputFormat, Box<dyn Error>> {
        self.prepare_exact(format)
    }
    fn ensure_started(&mut self) -> Res {
        self.ensure_started()
    }
    fn stopped_early(&mut self) -> Result<bool, Box<dyn Error>> {
        self.stopped_early()
    }
    fn abort(&mut self) -> Res {
        self.abort()
    }
    fn stage_description(&self) -> &'static str {
        self.stage_description()
    }
    fn integer_description(&self) -> Option<&'static str> {
        self.integer_description()
    }
    fn needs_reopen(&mut self, format: PcmFormat) -> Result<bool, Box<dyn Error>> {
        self.needs_reopen(format)
    }
    fn prepare(&mut self, format: PcmFormat) -> Result<PcmFormat, Box<dyn Error>> {
        self.prepare(format)
    }
    fn begin_drain(&mut self) -> Res {
        self.begin_drain()
    }
    fn drain_progress(&mut self) -> Result<output::DrainProgress, Box<dyn Error>> {
        self.drain_progress()
    }
    fn host_tail(&self) -> Duration {
        self.host_tail()
    }
    fn finish(&mut self) -> Res {
        self.finish()
    }
}

enum PreparedOutput {
    Ready(PcmFormat),
    Interrupted(PlaybackEnd),
}

struct PendingTrack {
    index: usize,
    path: PathBuf,
    selection: Option<aede_core::sacd::Selection>,
    started: u64,
    estimated_clock: timeline::EstimatedPcmClock,
    format: PcmFormat,
    frames: u64,
    submitted_bytes: u64,
    complete: bool,
    source_duration_ms: Option<u64>,
    meter: OutputMeter,
    loudness: Option<gain_plan::LoudnessUpdate>,
    offset: timeline::SourceOffset,
    played_before: Duration,
    had_seek: bool,
    start_frame: u64,
}

impl PendingTrack {
    fn submitted_duration(&self) -> Duration {
        self.duration_of_frames(self.frames)
    }

    fn duration_of_frames(&self, frames: u64) -> Duration {
        let rate = u64::from(self.format.sample_rate());
        Duration::from_secs(frames / rate)
            + Duration::from_nanos((frames % rate) * 1_000_000_000 / rate)
    }

    fn interrupted_duration(&self, active_ms: u64) -> Duration {
        let (frames, elapsed_ms) = self.estimated_clock.progress_at(active_ms);
        self.duration_of_frames(frames)
            .saturating_add(Duration::from_millis(elapsed_ms))
            .min(self.submitted_duration())
    }
}

struct ResumeListen {
    index: usize,
    path: PathBuf,
    selection: Option<aede_core::sacd::Selection>,
    started: u64,
    played: Duration,
}

fn milliseconds(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn source_duration_ms(skipped_frames: u64, decoded_frames: u64, sample_rate: u32) -> u64 {
    let frames = u128::from(skipped_frames) + u128::from(decoded_frames);
    u64::try_from(frames * 1_000 / u128::from(sample_rate)).unwrap_or(u64::MAX)
}

struct PlaybackRecords<'a> {
    pending: BTreeMap<usize, PendingTrack>,
    sender: &'a mpsc::SyncSender<PlaybackRecord>,
    next_offset: timeline::SourceOffset,
    resume: Option<ResumeListen>,
    last_position: Option<(usize, u64)>,
    strict: bool,
    native_clock: bool,
    stream_submitted_bytes: u64,
    consumed_frames: u64,
}

impl<'a> PlaybackRecords<'a> {
    fn new(sender: &'a mpsc::SyncSender<PlaybackRecord>) -> Self {
        Self {
            pending: BTreeMap::new(),
            sender,
            next_offset: timeline::SourceOffset::ZERO,
            resume: None,
            last_position: None,
            strict: false,
            native_clock: false,
            stream_submitted_bytes: 0,
            consumed_frames: 0,
        }
    }

    fn begin(&mut self, token: usize, index: usize, path: &Path, format: PcmFormat) -> Res {
        if self
            .resume
            .as_ref()
            .is_some_and(|listen| listen.index != index)
        {
            return Err("seek listening identity does not match the next source".into());
        }
        let meter = match OutputMeter::new(format) {
            Ok(meter) => meter,
            Err(error) => {
                eprintln!("True-peak meter unavailable: {error}");
                OutputMeter::sample_peak_only(format)
            }
        };
        let resumed = self.resume.take();
        let offset = std::mem::replace(&mut self.next_offset, timeline::SourceOffset::ZERO);
        self.pending.insert(
            token,
            PendingTrack {
                index,
                path: path.to_path_buf(),
                selection: None,
                started: resumed
                    .as_ref()
                    .map_or_else(clock::now_seconds, |listen| listen.started),
                estimated_clock: timeline::EstimatedPcmClock::default(),
                format,
                frames: 0,
                submitted_bytes: 0,
                complete: false,
                source_duration_ms: None,
                meter,
                loudness: None,
                offset,
                played_before: resumed
                    .as_ref()
                    .map_or(Duration::ZERO, |listen| listen.played),
                had_seek: resumed.is_some() || !offset.is_zero(),
                start_frame: self.stream_submitted_bytes / (u64::from(format.channels()) * 8),
            },
        );
        Ok(())
    }

    fn source_finished(
        &mut self,
        token: usize,
        duration_ms: u64,
        update: Option<gain_plan::LoudnessUpdate>,
    ) -> Res {
        let record = self
            .pending
            .get_mut(&token)
            .ok_or("playback track record is missing")?;
        record.source_duration_ms = Some(duration_ms);
        record.loudness = update;
        Ok(())
    }

    fn submitted(&mut self, event: Submitted<'_>) -> Res {
        match event {
            Submitted::Bytes {
                token,
                count,
                active_ms,
            } => {
                let record = self
                    .pending
                    .get_mut(&token)
                    .ok_or("output refers to an unknown playback track")?;
                if record.submitted_bytes == 0 && count > 0 {
                    // A predecessor may still leave the shared converter after this visit began.
                    record.start_frame =
                        self.stream_submitted_bytes / (u64::from(record.format.channels()) * 8);
                }
                self.stream_submitted_bytes = self
                    .stream_submitted_bytes
                    .checked_add(count as u64)
                    .ok_or("playback output counter exhausted")?;
                record.submitted_bytes = record.submitted_bytes.saturating_add(count as u64);
                let frames = record.submitted_bytes / (u64::from(record.format.channels()) * 8);
                record.estimated_clock.submitted(
                    record.frames,
                    frames,
                    active_ms,
                    record.format.sample_rate(),
                );
                record.frames = frames;
                Ok(())
            }
            Submitted::Padding { count } => {
                self.stream_submitted_bytes = self
                    .stream_submitted_bytes
                    .checked_add(count as u64)
                    .ok_or("playback output counter exhausted")?;
                Ok(())
            }
            Submitted::Complete { span, samples } => self.accepted(span, samples),
        }
    }

    fn accepted(&mut self, span: &TrackSpan, samples: &[f64]) -> Res {
        let record = self
            .pending
            .get_mut(&span.token)
            .ok_or("output refers to an unknown playback track")?;
        if !samples.is_empty() {
            match record.meter.observe(samples, span.stats) {
                Ok(()) => {}
                Err(OutputMeterError::Meter(error)) => {
                    eprintln!("True-peak meter stopped: {error}")
                }
                Err(error) => return Err(error.into()),
            }
        }
        record.complete |= span.complete;
        // The last listen stays pending until the output has actually drained,
        // preserving Stop/Next's incomplete-history behavior at the final tail.
        if !self.strict
            && !self.native_clock
            && record.complete
            && self.pending.keys().next_back().copied() != Some(span.token)
        {
            self.publish(span.token, true, None)?;
        }
        Ok(())
    }

    fn estimated_position_ms(&self, index: usize, active_ms: u64) -> u64 {
        self.pending
            .values()
            .rev()
            .find(|record| record.index == index)
            .map(|record| self.segment_position_ms(record, Some(active_ms)))
            .or_else(|| {
                self.last_position
                    .filter(|(last, _)| *last == index)
                    .map(|(_, ms)| ms)
            })
            .unwrap_or(0)
    }

    fn fully_consumed(&self, record: &PendingTrack) -> bool {
        (!self.native_clock && !self.strict)
            || self.consumed_frames.saturating_sub(record.start_frame) >= record.frames
    }

    fn segment_started(&self, record: &PendingTrack) -> bool {
        record.frames > 0 && (!self.native_clock || self.consumed_frames > record.start_frame)
    }

    fn started(&self, record: &PendingTrack) -> bool {
        self.segment_started(record) || !record.played_before.is_zero()
    }

    fn publish(&mut self, token: usize, completed: bool, active_ms: Option<u64>) -> Res {
        let mut record = self
            .pending
            .remove(&token)
            .ok_or("playback track record is missing")?;
        if !self.started(&record) {
            return Ok(());
        }
        let played = self.listen_duration(&record, active_ms);
        if self.segment_started(&record) {
            self.last_position = Some((record.index, self.segment_position_ms(&record, active_ms)));
        }
        let played_ms = milliseconds(played.saturating_add(record.played_before));
        let completed = completed && !record.had_seek && self.fully_consumed(&record);
        let measured_frames = record.meter.sample_peak_snapshot().frames;
        report_meter(&mut record.meter);
        if measured_frames < record.frames {
            eprintln!(
                "Signal diagnostics: {} frames in a partially submitted output block have no complete peak/guard statistics",
                record.frames - measured_frames,
            );
        }
        if played_ms > 0 {
            self.sender
                .send(PlaybackRecord::History(HistoryItem {
                    path: record.path,
                    selection: record.selection,
                    started: record.started,
                    played_ms,
                    completed,
                }))
                .map_err(|_| "listening history worker stopped")?;
        }
        if completed && let Some(update) = record.loudness {
            self.sender
                .send(PlaybackRecord::Loudness(update))
                .map_err(|_| "playback record worker stopped")?;
        }
        Ok(())
    }

    fn publish_completed(&mut self) -> Res {
        let tokens = self
            .pending
            .iter()
            .filter_map(|(&token, record)| {
                let consumed = self.fully_consumed(record);
                let final_pending = (self.strict || self.native_clock)
                    && self.pending.keys().next_back().copied() == Some(token);
                (record.complete && consumed && !final_pending).then_some(token)
            })
            .collect::<Vec<_>>();
        for token in tokens {
            self.publish(token, true, None)?;
        }
        Ok(())
    }

    fn carry_seek(&mut self, current: Option<usize>, index: usize, active_ms: u64) -> Res {
        let current = current.or_else(|| {
            self.pending
                .iter()
                .rev()
                .find_map(|(&token, record)| (record.index == index).then_some(token))
        });
        // The audible visit may already have been published while its output
        // tail drains. A seek then starts a new listen, never a later prefetch.
        if let Some(token) = current
            && let Some(mut record) = self.pending.remove(&token)
            && self.started(&record)
        {
            report_meter(&mut record.meter);
            let segment = self.listen_duration(&record, Some(active_ms));
            if self.segment_started(&record) {
                self.last_position =
                    Some((index, self.segment_position_ms(&record, Some(active_ms))));
            }
            self.resume = Some(ResumeListen {
                index,
                path: record.path,
                selection: record.selection,
                started: record.started,
                played: record.played_before.saturating_add(segment),
            });
        }
        let tokens = self.pending.keys().copied().collect::<Vec<_>>();
        for token in tokens {
            let complete = self
                .pending
                .get(&token)
                .is_some_and(|record| record.complete && self.fully_consumed(record));
            self.publish(token, complete, (!complete).then_some(active_ms))?;
        }
        Ok(())
    }

    fn finish(&mut self, completed: bool, active_ms: u64) -> Res {
        let tokens = self.pending.keys().copied().collect::<Vec<_>>();
        for token in tokens {
            let earlier_native = (self.strict || self.native_clock)
                && self.pending.keys().next_back().copied() != Some(token);
            let natural = (completed || earlier_native)
                && self
                    .pending
                    .get(&token)
                    .is_some_and(|record| record.complete && self.fully_consumed(record));
            self.publish(token, natural, (!natural).then_some(active_ms))?;
        }
        self.finish_resume()
    }

    fn consumed_duration(&self, record: &PendingTrack) -> Duration {
        record.duration_of_frames(self.consumed_for(record))
    }

    fn consumed_for(&self, record: &PendingTrack) -> u64 {
        self.consumed_frames
            .saturating_sub(record.start_frame)
            .min(record.frames)
    }

    fn segment_position_ms(&self, record: &PendingTrack, active_ms: Option<u64>) -> u64 {
        let rate = record.format.sample_rate();
        let position_ms = if self.native_clock || self.strict {
            record.offset.position_ms(self.consumed_for(record), rate)
        } else {
            let submitted = record.offset.position_ms(record.frames, rate);
            active_ms.map_or(submitted, |active_ms| {
                let (frames, elapsed_ms) = record.estimated_clock.progress_at(active_ms);
                record
                    .offset
                    .position_ms(frames, rate)
                    .saturating_add(elapsed_ms)
                    .min(submitted)
            })
        };
        position_ms.min(record.source_duration_ms.unwrap_or(u64::MAX))
    }

    fn listen_duration(&self, record: &PendingTrack, active_ms: Option<u64>) -> Duration {
        if self.native_clock || self.strict {
            self.consumed_duration(record)
        } else {
            active_ms.map_or_else(
                || record.submitted_duration(),
                |active_ms| record.interrupted_duration(active_ms),
            )
        }
    }

    fn observe_consumption(&mut self, output: &impl PlaybackOutput) -> Res {
        let consumed = output.consumed_frames();
        if self.strict && !self.pending.is_empty() && consumed.is_none() {
            return Err("exact output cannot report consumed frames".into());
        }
        if let Some(consumed) = consumed {
            self.native_clock = true;
            self.consumed_frames = consumed;
        }
        Ok(())
    }

    fn lookahead_full(&self, clock: &PlaybackClock) -> bool {
        ((self.strict || self.native_clock) && self.pending.len() >= timeline::MAX_PENDING)
            || clock
                .timeline
                .as_ref()
                .is_some_and(|timeline| !timeline.has_capacity())
    }

    fn reset_output(&mut self) {
        self.stream_submitted_bytes = 0;
        self.consumed_frames = 0;
        self.native_clock = false;
    }

    fn finish_resume(&mut self) -> Res {
        if let Some(listen) = self.resume.take()
            && milliseconds(listen.played) > 0
        {
            self.sender
                .send(PlaybackRecord::History(HistoryItem {
                    path: listen.path,
                    selection: listen.selection,
                    started: listen.started,
                    played_ms: milliseconds(listen.played),
                    completed: false,
                }))
                .map_err(|_| "listening history worker stopped")?;
        }
        Ok(())
    }
}

pub(super) enum Submitted<'a> {
    // Byte progress preserves complete-frame history even if a later write
    // fails halfway through a span. Peak/guard stats require the entire span.
    Padding {
        count: usize,
    },
    Bytes {
        token: usize,
        count: usize,
        active_ms: u64,
    },
    Complete {
        span: &'a TrackSpan,
        samples: &'a [f64],
    },
}

/// Submit attributed portions, reporting byte progress immediately and only
/// publishing a span's aggregate meter statistics once it is fully accepted.
pub(super) fn submit_block<'a>(
    block: impl Into<DriverBlock<'a>>,
    output: &mut impl PlaybackOutput,
    controls: Option<&Controls>,
    clock: &mut PlaybackClock,
    submitted: impl FnMut(Submitted<'_>) -> Res,
) -> Result<PlaybackEnd, Box<dyn Error>> {
    submit_block_with_wait(
        block,
        output,
        controls,
        clock,
        submitted,
        PlaybackClock::active_ms,
        || std::thread::sleep(Duration::from_millis(5)),
    )
}

fn submit_block_with_wait<'a>(
    block: impl Into<DriverBlock<'a>>,
    output: &mut impl PlaybackOutput,
    controls: Option<&Controls>,
    clock: &mut PlaybackClock,
    mut submitted: impl FnMut(Submitted<'_>) -> Res,
    mut active_ms: impl FnMut(&PlaybackClock) -> u64,
    mut wait: impl FnMut(),
) -> Result<PlaybackEnd, Box<dyn Error>> {
    let block = block.into();
    let mut backpressure = None;
    for span in block.spans {
        let samples = &block.samples[span.samples.clone()];
        let sample_bytes = if block.integers.is_some() { 4 } else { 8 };
        let bytes =
            &block.bytes[span.samples.start * sample_bytes..span.samples.end * sample_bytes];
        let integers = block.integers.map(|values| &values[span.samples.clone()]);
        let mut byte_offset = 0;
        while byte_offset < bytes.len() {
            if let Some(action) = control_action(controls, output, clock)? {
                return Ok(action);
            }
            let write = match integers {
                Some(values) => output.write_exact(values, bytes, byte_offset),
                None => output.write_pcm(samples, bytes, byte_offset),
            };
            match write {
                Ok(0) => return Err("audio output closed before accepting PCM".into()),
                Ok(count) if count <= bytes.len() - byte_offset => {
                    backpressure = None;
                    if block
                        .exact_frame_bytes
                        .is_some_and(|frame_bytes| !count.is_multiple_of(frame_bytes))
                    {
                        return Err("exact output accepted an incomplete frame".into());
                    }
                    let active_ms = active_ms(clock);
                    if !block.tail_samples.is_empty()
                        && span.samples.start >= block.tail_samples.start
                    {
                        if let Some(timeline) = &mut clock.timeline {
                            timeline.padding(count * 8 / sample_bytes, active_ms)?;
                        }
                        submitted(Submitted::Padding {
                            count: count * 8 / sample_bytes,
                        })?;
                    } else {
                        if let Some(timeline) = &mut clock.timeline {
                            timeline.submitted(span.token, count * 8 / sample_bytes, active_ms)?;
                        }
                        submitted(Submitted::Bytes {
                            token: span.token,
                            count: count * 8 / sample_bytes,
                            active_ms,
                        })?;
                    }
                    clock.observe_visualizer(
                        samples,
                        byte_offset * 8 / sample_bytes,
                        (byte_offset + count) * 8 / sample_bytes,
                    );
                    byte_offset += count;
                }
                Ok(_) => return Err("audio output reported an invalid write length".into()),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    let active_ms = active_ms(clock);
                    if backpressure
                        .get_or_insert_with(|| ConsumptionWatch::new(active_ms))
                        .stalled(active_ms, output.consumed_frames())
                    {
                        return Err("native PCM submission stalled: no consumed-frame progress for 5 seconds".into());
                    }
                    wait();
                }
                Err(error) => return Err(format!("audio output closed: {error}").into()),
            }
        }
        // Completed occurrence callbacks can publish signal diagnostics. Clear
        // the temporary drawing first so its next redraw cannot erase them.
        if span.complete {
            clock.clear_visualizer();
        }
        submitted(Submitted::Complete { span, samples })?;
        if span.complete
            && let Some(timeline) = &mut clock.timeline
            && !timeline.completed(span.token)?
            && let Some(lyrics) = &mut clock.lyrics
        {
            // A visit without PCM never becomes the displayed lyric occurrence.
            lyrics.discard(span.token);
        }
    }
    Ok(PlaybackEnd::Natural)
}

fn flush_group(
    processing: &mut Option<Processing>,
    records: &mut PlaybackRecords<'_>,
    output: &mut impl PlaybackOutput,
    controls: Option<&Controls>,
    clock: &mut PlaybackClock,
) -> Result<PlaybackEnd, Box<dyn Error>> {
    let Some(session) = processing.as_mut() else {
        return Ok(PlaybackEnd::Natural);
    };
    let result = submit_block(session.finish()?, output, controls, clock, |event| {
        records.submitted(event)
    })?;
    *processing = None;
    Ok(result)
}

fn command_target(
    output: &impl PlaybackOutput,
    clock: &mut PlaybackClock,
) -> Option<timeline::CommandTarget> {
    let consumed = output.consumed_frames();
    let active_ms = clock.active_ms();
    clock.timeline.as_mut()?.command_target(consumed, active_ms)
}

fn drain_output(
    output: &mut impl SessionOutput,
    controls: Option<&Controls>,
    clock: &mut PlaybackClock,
) -> Result<PlaybackEnd, Box<dyn Error>> {
    drain_output_with(
        output,
        clock,
        |output, clock| control_action(controls, output, clock),
        PlaybackClock::active_ms,
        || std::thread::sleep(Duration::from_millis(25)),
    )
}

fn drain_output_with<O: SessionOutput>(
    output: &mut O,
    clock: &mut PlaybackClock,
    mut control: impl FnMut(&mut O, &mut PlaybackClock) -> Result<Option<PlaybackEnd>, Box<dyn Error>>,
    mut active_ms: impl FnMut(&PlaybackClock) -> u64,
    mut wait: impl FnMut(),
) -> Result<PlaybackEnd, Box<dyn Error>> {
    output.begin_drain()?;
    let mut drain = DrainWait::new(active_ms(clock));
    loop {
        if let Some(action) = control(output, clock)? {
            return Ok(action);
        }
        if drain.advance(
            active_ms(clock),
            output.drain_progress()?,
            output.host_tail(),
        )? {
            output.finish()?;
            return Ok(PlaybackEnd::Natural);
        }
        wait();
    }
}

// A stalled native callback must not trap noninteractive playback forever.
// This is a progress timeout, independent of the 500 ms queue capacity and
// deliberately tolerant of coarse host callbacks. Pauses use no active time.
const OUTPUT_STALL_MILLISECONDS: u64 = 5_000;

struct ConsumptionWatch {
    last_consumed: Option<u64>,
    last_progress_ms: u64,
}

impl ConsumptionWatch {
    fn new(active_ms: u64) -> Self {
        Self {
            last_consumed: None,
            last_progress_ms: active_ms,
        }
    }

    fn stalled(&mut self, active_ms: u64, consumed: Option<u64>) -> bool {
        // ffplay cannot report consumption, so only native output has enough
        // evidence for a consumed-frame timeout.
        let Some(consumed) = consumed else {
            return false;
        };
        if self.last_consumed != Some(consumed) {
            self.last_consumed = Some(consumed);
            self.last_progress_ms = active_ms;
        }
        active_ms.saturating_sub(self.last_progress_ms) >= OUTPUT_STALL_MILLISECONDS
    }
}

struct DrainWait {
    consumption: ConsumptionWatch,
    tail_started_ms: Option<u64>,
}

impl DrainWait {
    fn new(active_ms: u64) -> Self {
        Self {
            consumption: ConsumptionWatch::new(active_ms),
            tail_started_ms: None,
        }
    }

    fn advance(
        &mut self,
        active_ms: u64,
        progress: output::DrainProgress,
        host_tail: Duration,
    ) -> Result<bool, Box<dyn Error>> {
        if progress.drained {
            let tail_started = *self.tail_started_ms.get_or_insert(active_ms);
            return Ok(u128::from(active_ms.saturating_sub(tail_started)) >= host_tail.as_millis());
        }
        self.tail_started_ms = None;
        if self
            .consumption
            .stalled(active_ms, progress.consumed_frames)
        {
            return Err(
                "native output drain stalled: no consumed-frame progress for 5 seconds".into(),
            );
        }
        Ok(false)
    }
}

fn prepare_output_with<O: SessionOutput>(
    output: &mut O,
    format: PcmFormat,
    clock: &mut PlaybackClock,
    mut retire: impl FnMut(&O, &PlaybackClock) -> Res,
    control: impl FnMut(&mut O, &mut PlaybackClock) -> Result<Option<PlaybackEnd>, Box<dyn Error>>,
    active_ms: impl FnMut(&PlaybackClock) -> u64,
    wait: impl FnMut(),
) -> Result<PreparedOutput, Box<dyn Error>> {
    if output.needs_reopen(format)? {
        let end = drain_output_with(output, clock, control, active_ms, wait)?;
        if end != PlaybackEnd::Natural {
            return Ok(PreparedOutput::Interrupted(end));
        }
        retire(output, clock)?;
        if let Some(lyrics) = &mut clock.lyrics {
            lyrics.reset_output();
        }
        if let Some(timeline) = &mut clock.timeline {
            timeline.reset_output();
        }
        clock.visualizer = None;
    }
    output.prepare(format).map(PreparedOutput::Ready)
}

pub(super) struct SelectionSettings<'a> {
    pub(super) album_dsp:
        std::collections::BTreeMap<String, std::sync::Arc<aede_audio::playback::AlbumProfile>>,
    pub(super) profile: Option<aede_audio::playback::PlaybackProfile>,
    pub(super) normalization_mode: NormalizationMode,
    pub(super) tone: ToneControls,
    pub(super) order: &'a mut PlaybackOrder,
    pub(super) options: crate::args::PlaybackOptions,
}

fn playback_member_label(title: Option<&str>, path: &str) -> String {
    let title = title
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| aede_core::text::file_name(path));
    crate::ui::literal(title).replace(['\n', '\t'], " ")
}

fn current_lyrics_source<'a>(
    index: usize,
    path: &'a Path,
    normalization: &ReadyNormalization<'_>,
    catalog: Option<&'a Catalog>,
    lyric_files: Option<&std::collections::HashMap<&Path, &'a aede_core::model::AudioFile>>,
) -> lyrics::SourceChoice<'a> {
    // Missing catalogue evidence must not turn a selected programme into its container.
    let allow_local = normalization.source_selection(index).is_none()
        && normalization.source_member(index).is_none();
    let current = (|| {
        let catalog = catalog.filter(|_| normalization.source_selection(index).is_none())?;
        let file = *lyric_files?.get(path)?;
        let &mtime_subseconds = catalog.file_mtime_subseconds.get(&file.path)?;
        let (tag, sidecar) = if let Some(member) = normalization.source_member(index) {
            // Playback entries omit bulky tags. Borrow the selected member's full
            // catalogue tags; container lyrics/sidecars belong to another programme.
            let entry = file.data_image.as_ref()?.entry(&member.path)?;
            (entry.tags.first("lyrics"), None)
        } else {
            (
                file.first_tag("lyrics"),
                file.lyrics_path.as_deref().map(Path::new),
            )
        };
        Some(aede_core::lyrics::CurrentTrack {
            path,
            size: file.size,
            mtime: file.mtime,
            mtime_subseconds,
            tag,
            sidecar,
        })
    })();
    lyrics::SourceChoice {
        current,
        allow_local,
    }
}

pub(super) fn play_selection(
    paths: &[PathBuf],
    catalog: Option<&Catalog>,
    normalization: &mut ReadyNormalization<'_>,
    controls: Option<&Controls>,
    output: &mut LocalOutput,
    sender: &mpsc::SyncSender<PlaybackRecord>,
    settings: SelectionSettings<'_>,
) -> Res {
    play_selection_with(
        paths,
        catalog,
        normalization,
        controls,
        output,
        sender,
        settings,
    )
}

fn play_selection_with<O: SessionOutput>(
    paths: &[PathBuf],
    catalog: Option<&Catalog>,
    normalization: &mut ReadyNormalization<'_>,
    controls: Option<&Controls>,
    output: &mut O,
    sender: &mpsc::SyncSender<PlaybackRecord>,
    settings: SelectionSettings<'_>,
) -> Res {
    let SelectionSettings {
        album_dsp,
        profile,
        normalization_mode,
        tone,
        order,
        options,
    } = settings;
    let exact = output.requires_exact();
    if exact
        && (profile.is_some() || normalization_mode != NormalizationMode::Off || !tone.is_flat())
    {
        return Err("exact playback requires normalization off and flat tone controls".into());
    }
    let mut records = PlaybackRecords::new(sender);
    records.strict = exact;
    let mut processing: Option<Processing> = None;
    let mut playback_clock = PlaybackClock::new();
    playback_clock.repeat = options.repeat;
    playback_clock.shuffle = options.shuffle;
    playback_clock.smart_available = catalog.is_some();
    playback_clock.lyrics = options.lyrics.then(lyrics::PlaybackLyrics::new);
    playback_clock.timeline =
        (crate::ui::is_interactive() || controls.is_some()).then(timeline::PlaybackTimeline::new);
    // Repeats reuse display metadata within this invocation; successful EOF
    // replaces the estimate with the source's decoded duration.
    let mut durations = std::collections::HashMap::new();
    // Labels are stable within this invocation; one scan avoids catalog-sized
    // searches during every repeat and speculative source preparation.
    let mut labels = playing_labels_selected(
        paths,
        &(0..paths.len())
            .map(|index| normalization.source_selection(index))
            .collect::<Vec<_>>(),
        catalog,
    );
    for (index, label) in labels.iter_mut().enumerate() {
        if let Some(member) = normalization.source_member(index) {
            *label = playback_member_label(member.display_title().as_deref(), &member.path);
        }
    }
    // Index catalog evidence once, restricted to this selection. Repeated
    // occurrences must not rescan the whole catalog to read their lyrics.
    let lyric_files = if options.lyrics {
        let selected: std::collections::HashSet<_> = paths.iter().map(PathBuf::as_path).collect();
        catalog.map(|catalog| {
            catalog
                .files
                .iter()
                .filter(|file| selected.contains(Path::new(&file.path)))
                .map(|file| (Path::new(&file.path), file))
                .collect::<std::collections::HashMap<_, _>>()
        })
    } else {
        None
    };
    let mut cursor = order.current().unwrap_or(0);
    let mut seek_ms = options.seek_ms;
    let mut initial_seek_pending = true;
    let mut empty_occurrences = BTreeSet::new();
    let mut token = 0usize;
    let mut interrupted_at_ms = None;
    let result = (|| -> Res {
        while let Some(index) = order.current() {
            records.observe_consumption(output)?;
            records.publish_completed()?;
            playback_clock.clear_visualizer();
            order.sync(&playback_clock, catalog, paths)?;
            let path = &paths[index];
            let mut seeking = false;
            let mut seek_reached_eof = false;
            let end = (|| -> Result<PlaybackEnd, Box<dyn Error>> {
                if let Some(action) = control_action(controls, output, &mut playback_clock)? {
                    return Ok(action);
                }
                // Extremely short sources can fill the display lookahead before
                // the SRC emits its delayed frames. Flush that processing tail
                // so waiting for consumption cannot starve the converter.
                if records.lookahead_full(&playback_clock) {
                    let end = flush_group(
                        &mut processing,
                        &mut records,
                        output,
                        controls,
                        &mut playback_clock,
                    )?;
                    if end != PlaybackEnd::Natural {
                        return Ok(end);
                    }
                }
                if (exact || records.native_clock) && records.lookahead_full(&playback_clock) {
                    output.ensure_started()?;
                }
                let mut progress = ConsumptionWatch::new(playback_clock.active_ms());
                while records.lookahead_full(&playback_clock) {
                    records.observe_consumption(output)?;
                    records.publish_completed()?;
                    if let Some(action) = control_action(controls, output, &mut playback_clock)? {
                        return Ok(action);
                    }
                    output.check_device()?;
                    if progress.stalled(playback_clock.active_ms(), output.consumed_frames()) {
                        return Err("native output lookahead stalled: no consumed-frame progress for 5 seconds".into());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                let prepared = (|| -> Result<_, Box<dyn Error>> {
                    let source_key = aede_core::model::Track {
                        sacd: normalization.source_selection(index),
                        image_member: normalization
                            .source_member(index)
                            .map(|entry| entry.path.clone()),
                        ..Default::default()
                    }
                    .source_key(path.to_str().ok_or("invalid source path")?);
                    let album = if exact {
                        None
                    } else {
                        album_dsp.get(&source_key)
                    };
                    let gain = if exact {
                        None
                    } else {
                        normalization.prepare(index)?
                    };
                    let normalization_available = gain.is_some();
                    let gain = aede_core::playback::gain_plan::with_album_profile(
                        gain,
                        album.map(AsRef::as_ref),
                    );
                    let mut track = SourceTrack::open_catalogue(
                        path,
                        exact,
                        normalization.source_selection(index),
                        normalization.source_member(index),
                        normalization.decode_options(),
                        normalization.dsd_rate(),
                    )?;
                    if let Some(album) = album {
                        album.validate_source(track.source_format())?;
                    }
                    if !exact
                        && profile.as_ref().is_some_and(|p| {
                            track.source_format().channels() > 2
                                || p.pre_downmix.as_ref().is_some_and(|p| p.enabled)
                        })
                    {
                        track.retain_source_channels()?;
                    }
                    Ok((gain, track, normalization_available))
                })();
                let (selected_gain, mut track, normalization_available) = match prepared {
                    Ok(prepared) => prepared,
                    Err(error) => {
                        // Preserve a preceding natural source's filter tail even
                        // when preparing the following file fails.
                        let end = flush_group(
                            &mut processing,
                            &mut records,
                            output,
                            controls,
                            &mut playback_clock,
                        )?;
                        let end = if end == PlaybackEnd::Natural {
                            drain_output(output, controls, &mut playback_clock)?
                        } else {
                            end
                        };
                        if end == PlaybackEnd::Natural {
                            playback_clock.clear_visualizer();
                            let history = records
                                .observe_consumption(output)
                                .and_then(|()| records.finish(true, playback_clock.active_ms()));
                            return finish_playback(Err(error), history);
                        }
                        playback_clock.clear_visualizer();
                        eprintln!("Warning: could not prepare the next track: {error}");
                        return Ok(end);
                    }
                };
                let mut skipped_source_frames = 0;
                let mut source_offset = timeline::SourceOffset::ZERO;
                if seek_ms > 0 {
                    seeking = true;
                    if !exact {
                        normalization.finish_track(index, false)?;
                    }
                    let mut interrupted = None;
                    let seek = track.seek_from_start(Duration::from_millis(seek_ms), || {
                        match control_action(controls, output, &mut playback_clock) {
                            Ok(None) => false,
                            result => {
                                interrupted = Some(result);
                                true
                            }
                        }
                    });
                    if let Some(interrupted) = interrupted {
                        return interrupted?
                            .ok_or_else(|| "seek interruption has no action".into());
                    }
                    let seek = seek?;
                    skipped_source_frames = seek.frames;
                    source_offset =
                        timeline::SourceOffset::from_frames(seek.frames, track.source_format());
                    seek_ms = source_offset.position_ms(0, 1_000);
                    println!("Position: {}.{:03} s", seek_ms / 1000, seek_ms % 1000);
                    if seek.reached_eof {
                        cursor = index;
                        initial_seek_pending = false;
                        seek_reached_eof = true;
                        order.activated();
                        records.finish_resume()?;
                        return Ok(PlaybackEnd::Natural);
                    }
                }
                seeking = false;
                // Whole-source eligibility follows actual frames, even when
                // the displayed millisecond position rounds to zero.
                let skipped_source = skipped_source_frames > 0;
                let input_format = track.format();
                if let Some(integer) = track.integer_format()
                    && processing
                        .as_ref()
                        .is_some_and(|session| session.compatible(&track))
                    && output.exact_needs_reopen(integer)?
                {
                    return Err("strict native route changed during compatible playback".into());
                }
                if processing
                    .as_ref()
                    .is_some_and(|session| !session.compatible(&track))
                {
                    let end = flush_group(
                        &mut processing,
                        &mut records,
                        output,
                        controls,
                        &mut playback_clock,
                    )?;
                    if end != PlaybackEnd::Natural {
                        return Ok(end);
                    }
                }
                let format = if let Some(session) = &processing {
                    session.output_format()
                } else if let Some(integer) = track.integer_format() {
                    let reopen = match output.exact_needs_reopen(integer) {
                        Ok(reopen) => reopen,
                        Err(error) => {
                            let end = drain_output(output, controls, &mut playback_clock)?;
                            records.observe_consumption(output)?;
                            if end != PlaybackEnd::Natural {
                                return Ok(end);
                            }
                            records.finish(true, playback_clock.active_ms())?;
                            return Err(error);
                        }
                    };
                    if reopen {
                        let end = drain_output(output, controls, &mut playback_clock)?;
                        records.observe_consumption(output)?;
                        if end != PlaybackEnd::Natural {
                            return Ok(end);
                        }
                        records.finish(true, playback_clock.active_ms())?;
                        records.reset_output();
                        reset_display(&mut playback_clock);
                    }
                    let route = match output.prepare_exact(integer) {
                        Ok(route) => route,
                        Err(error) => {
                            let end = drain_output(output, controls, &mut playback_clock)?;
                            records.observe_consumption(output)?;
                            if end != PlaybackEnd::Natural {
                                return Ok(end);
                            }
                            records.finish(true, playback_clock.active_ms())?;
                            return Err(error);
                        }
                    };
                    processing = Some(Processing::exact(integer, route)?);
                    input_format
                } else {
                    let format = match prepare_output_with(
                        output,
                        match profile.as_ref().and_then(|p| p.render.output_rate) {
                            Some(rate) => PcmFormat::with_layout(
                                rate,
                                if input_format.channels() == 1 && profile.is_some() {
                                    aede_dsp::ChannelLayout::STEREO
                                } else {
                                    input_format.layout()
                                },
                            )?,
                            None if input_format.channels() == 1 && profile.is_some() => {
                                PcmFormat::with_layout(
                                    input_format.sample_rate(),
                                    aede_dsp::ChannelLayout::STEREO,
                                )?
                            }
                            None => input_format,
                        },
                        &mut playback_clock,
                        |output, clock| {
                            records.observe_consumption(output)?;
                            records.finish(true, clock.active_ms())?;
                            records.reset_output();
                            Ok(())
                        },
                        |output, clock| control_action(controls, output, clock),
                        PlaybackClock::active_ms,
                        || std::thread::sleep(Duration::from_millis(25)),
                    )? {
                        PreparedOutput::Ready(format) => format,
                        PreparedOutput::Interrupted(end) => return Ok(end),
                    };
                    processing = Some(if let Some(profile) = &profile {
                        Processing::profiled_for_output(input_format, format, profile.clone())?
                    } else {
                        Processing::processed(input_format, format.sample_rate(), tone)?
                    });
                    format
                };
                playback_clock.clear_visualizer();
                if playback_clock.visualizer.is_none() {
                    playback_clock.visualizer = TerminalVisualizer::new(format, !options.lyrics);
                }
                let settings = PlaybackSettings {
                    normalization_mode,
                    selected_gain,
                    tone,
                };
                let gain_db = describe_track(
                    &track,
                    format,
                    output,
                    &settings,
                    normalization.is_measuring(),
                    TrackDisplay {
                        label: &labels[index],
                        spectrum: !options.lyrics && playback_clock.visualizer.is_some(),
                        profile: profile.as_ref(),
                    },
                )?;
                token = token
                    .checked_add(1)
                    .ok_or("playback track token exhausted")?;
                cursor = index;
                records.publish_completed()?;
                records.next_offset = source_offset;
                records.begin(token, index, path, format)?;
                if let Some(record) = records.pending.get_mut(&token) {
                    record.selection = normalization.source_selection(index);
                    if let Some(member) = normalization.source_member(index) {
                        record.path = PathBuf::from(aede_core::data_image::key(
                            path.to_str().ok_or("image path is not UTF-8")?,
                            &member.path,
                        ));
                    }
                }
                if let Some(timeline) = &mut playback_clock.timeline {
                    let duration_ms = normalization
                        .source_selection(index)
                        .map(|s| s.duration_ms())
                        .or_else(|| {
                            normalization
                                .source_member(index)
                                .and_then(|m| m.tags.properties.duration_ms)
                        })
                        .or_else(|| {
                            *durations
                                .entry(index)
                                .or_insert_with(|| match tags::read(path) {
                                    Ok(tags) => tags.properties.duration_ms,
                                    Err(error) => {
                                        eprintln!("Playback duration unavailable: {error}");
                                        None
                                    }
                                })
                        });
                    timeline.begin(token, format, source_offset, duration_ms, &labels[index])?;
                    timeline.bind_playback(token, index, order.checkpoint())?;
                }
                if let Some(lyrics) = &mut playback_clock.lyrics {
                    let source = current_lyrics_source(
                        index,
                        path,
                        normalization,
                        catalog,
                        lyric_files.as_ref(),
                    );
                    lyrics.begin(token, path, source)?;
                }
                initial_seek_pending = false;
                order.activated();
                order.describe_transition(&labels);
                let source_key = aede_core::model::Track {
                    sacd: normalization.source_selection(index),
                    image_member: normalization
                        .source_member(index)
                        .map(|entry| entry.path.clone()),
                    ..Default::default()
                }
                .source_key(path.to_str().ok_or("invalid source path")?);
                let album_filter = album_dsp
                    .get(&source_key)
                    .map(|album| album.for_bus(track.source_format().layout(), format.layout()))
                    .transpose()?
                    .flatten();
                let session = processing
                    .as_mut()
                    .ok_or("PCM processing session is missing")?;
                if let Some(profile) = &profile {
                    let controls = session.begin_profile_filtered(
                        token,
                        selected_gain.map(|gain| gain.gain_db),
                        selected_gain.and_then(|gain| gain.source_peak),
                        album_filter,
                        if normalization_available {
                            aede_audio::playback::TARGET_LUFS
                        } else {
                            profile.render.target_lufs
                        },
                    )?;
                    println!(
                        "Applied source gain {:+.2} dB (preventive headroom {:+.2} dB)",
                        controls.gain_db,
                        controls.headroom.map_or(0., |headroom| headroom.gain_db)
                    );
                } else {
                    session.source_filter(album_filter)?;
                    session.begin_track(token, gain_db)?;
                }
                let mut source_frames = 0u64;
                loop {
                    records.observe_consumption(output)?;
                    records.publish_completed()?;
                    if let Some(action) = control_action(controls, output, &mut playback_clock)? {
                        return Ok(action);
                    }
                    let raw = track.read_block_observed(|format, samples| {
                        if let Err(error) = normalization.observe_source(format, samples) {
                            playback_clock.clear_visualizer();
                            eprintln!("Source loudness meter stopped: {error}");
                        }
                    })?;
                    let end = if let Some(raw) = raw {
                        source_frames = source_frames.saturating_add(raw.frames() as u64);
                        submit_block(
                            session.push_source(raw)?,
                            output,
                            controls,
                            &mut playback_clock,
                            |event| records.submitted(event),
                        )?
                    } else {
                        order.sync(&playback_clock, catalog, paths)?;
                        let empty_source = source_frames == 0 && !skipped_source;
                        match playback_clock.repeat {
                            Repeat::One if empty_source => {
                                return Err("cannot repeat an empty audio track".into());
                            }
                            Repeat::All if empty_source => {
                                // Two shuffled cycles can pass the same empty entry
                                // before reaching another source with audio.
                                empty_occurrences.insert(index);
                                if empty_occurrences.len() == paths.len() {
                                    return Err(
                                        "cannot repeat a selection of empty audio tracks".into()
                                    );
                                }
                            }
                            _ => empty_occurrences.clear(),
                        }
                        let update = if exact {
                            None
                        } else {
                            match normalization.finish_track(index, !skipped_source) {
                                Ok(update) => update,
                                Err(error) => {
                                    playback_clock.clear_visualizer();
                                    eprintln!("Warning: source loudness was not cached: {error}");
                                    None
                                }
                            }
                        };
                        let duration_ms = source_duration_ms(
                            skipped_source_frames,
                            source_frames,
                            track.source_format().sample_rate(),
                        );
                        records.source_finished(token, duration_ms, update)?;
                        if let Some(timeline) = &mut playback_clock.timeline {
                            timeline.set_duration(token, duration_ms)?;
                            durations.insert(index, Some(duration_ms));
                        }
                        return submit_block(
                            session.end_track()?,
                            output,
                            controls,
                            &mut playback_clock,
                            |event| records.submitted(event),
                        );
                    };
                    if end != PlaybackEnd::Natural {
                        return Ok(end);
                    }
                }
            })()?;
            let end = if end == PlaybackEnd::Natural {
                order.sync(&playback_clock, catalog, paths)?;
                if !seek_reached_eof && output.stopped_early()? {
                    return Err("audio output stopped before the selection ended".into());
                }
                if order.continues() {
                    // Natural repeat/advance keeps compatible PCM state; manual
                    // transport and seeking below discard it explicitly.
                    order.advance(PlaybackEnd::Natural, 0)?;
                    seek_ms = 0;
                    continue;
                }
                let end = flush_group(
                    &mut processing,
                    &mut records,
                    output,
                    controls,
                    &mut playback_clock,
                )?;
                let end = if end == PlaybackEnd::Natural {
                    drain_output(output, controls, &mut playback_clock)?
                } else {
                    end
                };
                if end == PlaybackEnd::Natural {
                    order.sync(&playback_clock, catalog, paths)?;
                    playback_clock.clear_visualizer();
                    if order.continues() {
                        records.observe_consumption(output)?;
                        records.finish(true, playback_clock.active_ms())?;
                        order.advance(end, 0)?;
                        seek_ms = 0;
                        if let Some(lyrics) = &mut playback_clock.lyrics {
                            lyrics.reset_output();
                        }
                        if let Some(timeline) = &mut playback_clock.timeline {
                            timeline.reset_output();
                        }
                        playback_clock.visualizer = None;
                        records.reset_output();
                        playback_clock.reset_elapsed();
                        continue;
                    }
                    records.observe_consumption(output)?;
                    records.finish(true, playback_clock.active_ms())?;
                    order.advance(end, 0)?;
                    return Ok(());
                }
                end
            } else {
                end
            };
            // ffplay has no consumption counter. Close the estimate before
            // killing/waiting for its process or cleaning up the old track.
            let active_ms = playback_clock.active_ms();
            interrupted_at_ms = Some(active_ms);
            records.observe_consumption(output)?;
            let target = (!seeking)
                .then(|| command_target(output, &mut playback_clock))
                .flatten();
            let position_ms = if seeking {
                seek_ms
            } else {
                target.as_ref().map_or_else(
                    || records.estimated_position_ms(cursor, active_ms),
                    |target| target.position_ms,
                )
            };
            if end != PlaybackEnd::Stop {
                order.sync_for_command(&playback_clock, catalog, paths, cursor, target.as_ref())?;
                if let Some(target) = &target {
                    cursor = target.index;
                }
            }
            playback_clock.clear_visualizer();
            output.abort()?;
            if let Some(lyrics) = &mut playback_clock.lyrics {
                lyrics.reset_output();
            }
            if let Some(timeline) = &mut playback_clock.timeline {
                timeline.reset_output();
            }
            processing = None;
            playback_clock.visualizer = None;
            if !exact {
                normalization.finish_track(index, false)?;
            }
            if let PlaybackEnd::SeekRelative(delta) = end {
                initial_seek_pending = false;
                records.carry_seek(
                    target.as_ref().map(|target| target.token),
                    cursor,
                    active_ms,
                )?;
                seek_ms = position_ms.saturating_add_signed(delta);
                records.last_position = Some((cursor, seek_ms));
                println!("Seeking: {}.{:03} s", seek_ms / 1000, seek_ms % 1000);
            } else {
                records.finish(false, active_ms)?;
                let Some(next) = order.advance(end, position_ms)? else {
                    return Ok(());
                };
                // Manual transport has discarded the old output already. A
                // second key during preparation belongs to this new selection,
                // unlike a speculative advance after a natural source end.
                cursor = next;
                seek_ms = if initial_seek_pending {
                    options.seek_ms
                } else {
                    0
                };
            }
            records.reset_output();
            playback_clock.reset_elapsed();
            interrupted_at_ms = None;
        }
        Ok(())
    })();
    if result.is_err() {
        let active_ms = interrupted_at_ms.unwrap_or_else(|| playback_clock.active_ms());
        playback_clock.clear_visualizer();
        if let Err(error) = records.observe_consumption(output) {
            eprintln!("Warning: could not refresh consumed output frames: {error}");
        }
        if let Err(error) = output.abort() {
            eprintln!("Warning: could not stop output: {error}");
        }
        if !exact
            && let Some(index) = order.current()
            && let Err(error) = normalization.finish_track(index, false)
        {
            eprintln!("Warning: could not discard loudness capture: {error}");
        }
        return finish_playback(result, records.finish(false, active_ms));
    }
    result
}

fn reset_display(clock: &mut PlaybackClock) {
    if let Some(lyrics) = &mut clock.lyrics {
        lyrics.reset_output();
    }
    if let Some(timeline) = &mut clock.timeline {
        timeline.reset_output();
    }
    clock.visualizer = None;
}

fn report_meter(meter: &mut OutputMeter) {
    let measured = match meter.snapshot() {
        Ok(snapshot) => snapshot,
        Err(error) => {
            eprintln!("True-peak meter unavailable: {error}");
            meter.sample_peak_snapshot()
        }
    };
    if measured.frames > 0 {
        let true_peak = measured
            .output_true_peak
            .map(|peak| format!("{} dBTP", peak_db(peak)))
            .unwrap_or_else(|| "unavailable".to_string());
        println!(
            "Submitted signal (before dither/device): sample peak {} dBFS; estimated true peak {true_peak}; pre-guard peak {} dBFS; guarded samples {}",
            peak_db(measured.output_sample_peak),
            peak_db(measured.pre_guard_sample_peak),
            measured.guarded_samples
        );
    }
    if measured.guarded_samples > 0 {
        eprintln!(
            "Warning: {} PCM samples were hard-clamped at full scale before output; peak metadata or filter transients may explain this",
            measured.guarded_samples
        );
    }
}

struct TrackDisplay<'a> {
    label: &'a str,
    spectrum: bool,
    profile: Option<&'a aede_audio::playback::PlaybackProfile>,
}
fn describe_track(
    track: &SourceTrack,
    format: PcmFormat,
    output: &impl SessionOutput,
    settings: &PlaybackSettings,
    measuring: bool,
    display: TrackDisplay<'_>,
) -> Result<f64, Box<dyn Error>> {
    let TrackDisplay {
        label,
        spectrum,
        profile,
    } = display;
    if let Some(integer) = track.integer_format() {
        println!("Playing: {label}");
        println!(
            "Exact source: {}-bit {} Hz {}; modifying DSP bypassed; native route {}",
            integer.bits_per_sample(),
            integer.sample_rate(),
            integer.layout().name(),
            output.stage_description()
        );
        return Ok(0.0);
    }
    if track.source_format().channels() > 2 && format.channels() <= 2 {
        println!(
            "Channels: {} → stereo (LFE omitted, peak-safe downmix)",
            track.source_format().layout().name()
        );
    }
    if let Some(description) = output.integer_description() {
        println!("Output: {description} ({})", output.stage_description());
    }
    let resample = format.sample_rate() != track.format().sample_rate();
    if resample {
        println!(
            "Sample rate: {} → {} Hz (device conversion)",
            track.format().sample_rate(),
            format.sample_rate()
        );
    }
    if measuring {
        println!(
            "Loudness: measuring source during playback for a future listen; current gain stays fixed"
        );
    }
    if let Some(profile) = profile {
        if let Some(selection) = settings.selected_gain {
            println!(
                "Normalization source: {} ({:+.2} dB at source reference)",
                selection.label, selection.gain_db
            );
        } else if settings.normalization_mode != NormalizationMode::Off {
            println!("Normalization: no stored loudness or matching gain; decoded level retained");
        }
        println!("Playing: {label}");
        println!(
            "DSP profile: bass {:+.1} dB, treble {:+.1} dB, preamp {:+.2} dB, crossfeed {:.2}, equalizer {}, convolution {}, true-peak limiter {}",
            profile.bass,
            profile.treble,
            profile.preamp,
            profile.effects.crossfeed,
            profile.effects.equalizer.enabled,
            profile.effects.impulse.is_some(),
            profile.effects.ceiling_db.is_some()
        );
        // The shared session admits and reports the actual gain when the occurrence begins.
        return Ok(0.);
    }
    let mut normalization_gain_db = 0.0;
    let mut normalization_headroom_db = 0.0;
    if let Some(selection) = settings.selected_gain {
        normalization_gain_db = gain_with_headroom_db(selection.gain_db, selection.source_peak)?;
        normalization_headroom_db = (selection.gain_db - normalization_gain_db).max(0.0);
        println!(
            "Normalization: {normalization_gain_db:+.2} dB ({})",
            selection.label
        );
        if normalization_headroom_db > 0.0 {
            println!(
                "Headroom: requested {:+.2} dB reduced to {normalization_gain_db:+.2} dB ({})",
                selection.gain_db, selection.peak_label
            );
        }
    } else if settings.normalization_mode != NormalizationMode::Off {
        println!("Normalization: no stored loudness or matching gain; decoded level retained");
    }
    let preamp_db = settings.tone.safe_preamp_db();
    if !settings.tone.is_flat() {
        println!(
            "Tone: bass {:+.1} dB, treble {:+.1} dB; headroom preamp {preamp_db:+.1} dB",
            settings.tone.bass_db(),
            settings.tone.treble_db()
        );
    }
    println!("Playing: {label}");
    let normalization_stage = match settings.selected_gain {
        Some(selection) => format!("{} {normalization_gain_db:+.2} dB", selection.label),
        None if settings.normalization_mode == NormalizationMode::Off => "off".to_string(),
        None => "no gain available".to_string(),
    };
    println!(
        "DSP stages: downmix {}; resample {}; normalization {}; tone {}; output guard on; limiter off; output {}; spectrum {}",
        if track.source_format().channels() > 2 {
            "to stereo"
        } else {
            "bypass"
        },
        if resample { "on" } else { "bypass" },
        normalization_stage,
        if settings.tone.is_flat() {
            "bypass"
        } else {
            "on"
        },
        output.stage_description(),
        if spectrum { "display on" } else { "off" }
    );
    println!(
        "Headroom reserve: normalization {:.2} dB; tone {:.2} dB; dynamic gain reduction unavailable (limiter off)",
        normalization_headroom_db, -preamp_db
    );
    Ok(normalization_gain_db + preamp_db)
}

#[cfg(test)]
#[path = "play_session_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "play_drain_tests.rs"]
mod drain_tests;

#[cfg(test)]
#[path = "play_exact_driver_tests.rs"]
mod exact_driver_tests;

#[cfg(test)]
#[path = "play_exact_acceptance_tests.rs"]
mod exact_acceptance_tests;
