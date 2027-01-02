//! Sample-accurate reading of one interval of a programme.
use super::{Clip, Programme, invalid, lpcm, transport::Packets};
use std::io;

/// Streams may start late or stop early, but only by this many milliseconds.
const LONGEST_SILENCE_MS: u64 = 1_000;

/// An open clip and where its last decoded packet ended, once there is one.
struct Visit {
    clip: usize,
    packets: Packets,
    decoded_to: Option<i128>,
}

/// Progressive PCM of a programme interval, on an interval-relative clock.
pub struct Reader {
    programme: Programme,
    start: u64,
    end: u64,
    position: u64,
    current: Option<Visit>,
    /// A failure is final: later reads must not resume past damaged audio.
    failed: bool,
}

impl Reader {
    /// Prepare the frames `start..end` of the programme without decoding them.
    pub fn new(programme: Programme, start: u64, end: u64) -> io::Result<Self> {
        if start >= end || end > programme.frames() {
            return Err(invalid("interval outside the Blu-ray programme"));
        }
        Ok(Self {
            programme,
            start,
            end,
            position: start,
            current: None,
            failed: false,
        })
    }

    /// Move to a frame of the interval, clamped to its end.
    pub fn seek(&mut self, relative: u64) -> u64 {
        self.position = self.start + relative.min(self.end - self.start);
        self.current = None;
        self.position - self.start
    }

    /// Next interleaved samples, or `None` exactly at the interval's end.
    pub fn next_chunk(&mut self) -> io::Result<Option<Vec<f64>>> {
        if self.failed {
            return Err(invalid("Blu-ray reader already failed"));
        }
        let result = self.read();
        self.failed = result.is_err();
        result
    }

    fn read(&mut self) -> io::Result<Option<Vec<f64>>> {
        if self.position == self.end {
            return Ok(None);
        }
        let format = self.programme.format;
        let channels = usize::from(format.channels);
        let rate = u64::from(format.sample_rate);
        let index = self
            .programme
            .clips
            .partition_point(|clip| self.programme.frame(clip.offset) <= self.position)
            .saturating_sub(1);
        let clip = &self.programme.clips[index];
        let first = self.programme.frame(clip.offset);
        let last = self.programme.frame(clip.offset + clip.end - clip.start);
        // Everything returned below stays inside both the clip and the interval.
        let room = last.min(self.end) - self.position;
        let mut visit = match self.current.take() {
            Some(visit) if visit.clip == index => visit,
            _ => Visit {
                clip: index,
                packets: self.enter(clip, self.position - first)?,
                decoded_to: None,
            },
        };
        let longest = rate * LONGEST_SILENCE_MS / 1_000;
        let origin = i128::from(clip.start) * 2;
        loop {
            let Some(packet) = visit.packets.next()? else {
                if last - self.position > longest {
                    return Err(invalid("Blu-ray audio ends before its programme"));
                }
                self.current = Some(visit);
                return Ok(Some(
                    self.advance(room, vec![0.0; room as usize * channels]),
                ));
            };
            let mut samples = lpcm::decode(&packet.data, format)?;
            let count = (samples.len() / channels) as i128;
            // Signed: the first packet may begin before the clip's entry point.
            let ticks = (i128::from(packet.time) - origin) * i128::from(rate);
            let mut at = i128::from(first) + (ticks + 45_000).div_euclid(90_000);
            let position = i128::from(self.position);
            // Timestamps are rounded to 90 kHz; contiguous packets stay contiguous.
            // After a seek there is no previous packet to be contiguous with.
            if let Some(previous) = visit.decoded_to
                && (at - previous).abs() <= i128::from(rate / 1_000)
            {
                at = previous;
            }
            visit.decoded_to = Some(at + count);
            if at + count <= position {
                continue;
            }
            if at > position {
                let gap = (at - position) as u64;
                if gap > longest {
                    return Err(invalid("Blu-ray audio has a gap inside its programme"));
                }
                samples.splice(0..0, std::iter::repeat_n(0.0, gap as usize * channels));
            } else {
                samples.drain(..(position - at) as usize * channels);
            }
            let frames = room.min((samples.len() / channels) as u64);
            samples.truncate(frames as usize * channels);
            self.current = Some(visit);
            return Ok(Some(self.advance(frames, samples)));
        }
    }

    fn advance(&mut self, frames: u64, samples: Vec<f64>) -> Vec<f64> {
        self.position += frames;
        samples
    }

    fn enter(&self, clip: &Clip, frame: u64) -> io::Result<Packets> {
        if std::fs::metadata(&clip.path)?.len() != clip.size {
            return Err(invalid("Blu-ray clip changed; scan again"));
        }
        let mut packets = Packets::open(&clip.path, self.programme.pid)?;
        let rate = u64::from(self.programme.format.sample_rate);
        packets.seek(clip.start * 2 + frame * 90_000 / rate)?;
        Ok(packets)
    }
}
