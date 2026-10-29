//! A retained image, one sector and one elementary frame at a time.
use super::{Area, DsdError, FRAME_SAMPLES, RATE, error, sector, time};
use std::fs::File;

struct Packet {
    start: Option<u32>,
    data: Vec<u8>,
}
struct Frame {
    time: u32,
    data: Vec<u8>,
}
pub(in crate::dsd) struct Reader {
    area: Area,
    length: u64,
    first: u32,
    end: u32,
    initial_sector: u32,
    end_sector: u32,
    sector: u32,
    packets: std::collections::VecDeque<Packet>,
    active: Option<Frame>,
    previous: Option<u32>,
    next: u32,
    decoder: Option<dst_decoder::decoder::DstDecoder>,
}
impl Reader {
    pub fn new(area: Area, track: Option<usize>, length: u64) -> Result<Self, DsdError> {
        let first_track = area
            .tracks
            .first()
            .ok_or_else(|| error("empty SACD area"))?;
        let last_track = area.tracks.last().ok_or_else(|| error("empty SACD area"))?;
        let (first, end, initial_sector, end_sector) = if let Some(index) = track {
            let selected = area
                .tracks
                .get(index)
                .ok_or_else(|| error("SACD track index outside area"))?;
            (
                selected.start_frame,
                selected.start_frame + selected.frames,
                selected.sector,
                selected
                    .sector
                    .checked_add(selected.sectors)
                    .ok_or_else(|| error("SACD track sector overflow"))?,
            )
        } else {
            (
                first_track.start_frame,
                last_track.start_frame + last_track.frames,
                area.first_sector,
                area.last_sector
                    .checked_add(1)
                    .ok_or_else(|| error("SACD area sector overflow"))?,
            )
        };
        let decoder = if area.dst {
            Some(
                dst_decoder::decoder::DstDecoder::new(area.channels, RATE as usize)
                    .map_err(|e| error(&format!("SACD DST profile: {e}")))?,
            )
        } else {
            None
        };
        Ok(Self {
            area,
            length,
            first,
            end,
            initial_sector,
            end_sector,
            sector: initial_sector,
            packets: Default::default(),
            active: None,
            previous: None,
            next: first,
            decoder,
        })
    }
    pub fn info(&self) -> super::super::Info {
        super::super::Info {
            container: "SACD",
            sample_rate: RATE,
            channels: self.area.channels,
            channel_mask: self.area.channel_mask,
            compressed: self.area.dst,
            samples: u64::from(self.end - self.first) * FRAME_SAMPLES,
            metadata_offset: None,
            metadata_bytes: 0,
        }
    }
    pub fn frame_bytes(&self) -> usize {
        FRAME_SAMPLES as usize / 8 * self.area.channels
    }
    pub fn read(&mut self, file: &mut File, index: u64, output: &mut [u8]) -> Result<(), DsdError> {
        let target = u32::try_from(index)
            .ok()
            .and_then(|i| self.first.checked_add(i))
            .filter(|t| *t < self.end)
            .ok_or_else(|| error("SACD frame outside selection"))?;
        if target != self.next {
            self.sector = self
                .area
                .tracks
                .iter()
                .rev()
                .find(|t| t.start_frame <= target && t.sector >= self.initial_sector)
                .map_or(self.initial_sector, |t| t.sector);
            self.packets.clear();
            self.active = None;
            self.previous = None;
        }
        loop {
            let frame = self
                .next_frame(file)?
                .ok_or_else(|| error("incomplete SACD audio programme"))?;
            if frame.time < target {
                continue;
            }
            if frame.time != target {
                return Err(error("missing SACD selected audio frame"));
            }
            if let Some(decoder) = &mut self.decoder {
                let count = super::super::dst::decode(decoder, &frame.data, output)?;
                if count != output.len() {
                    return Err(error("incomplete SACD DST output"));
                }
            } else {
                if frame.data.len() != output.len() {
                    return Err(error("incomplete SACD raw DSD frame"));
                }
                output.copy_from_slice(&frame.data);
            }
            self.next = target + 1;
            return Ok(());
        }
    }
    fn next_frame(&mut self, file: &mut File) -> Result<Option<Frame>, DsdError> {
        loop {
            if let Some(packet) = self.packets.pop_front() {
                let ready = if let Some(time) = packet.start {
                    if self.previous.is_some_and(|previous| time != previous + 1) {
                        return Err(error("nonconsecutive SACD frame timecode"));
                    }
                    self.previous = Some(time);
                    self.active.replace(Frame {
                        time,
                        data: Vec::new(),
                    })
                } else {
                    None
                };
                if let Some(frame) = self.active.as_mut() {
                    if frame.data.len() + packet.data.len() > 1024 * 1024 {
                        return Err(error("SACD elementary frame exceeds budget"));
                    }
                    frame.data.extend(packet.data);
                }
                if ready.is_some() {
                    return Ok(ready);
                }
            } else if self.sector < self.end_sector {
                let data = sector(file, self.sector, self.length)?;
                self.sector += 1;
                self.parse_sector(&data)?;
            } else {
                return Ok(self.active.take());
            }
        }
    }
    fn parse_sector(&mut self, data: &[u8; 2048]) -> Result<(), DsdError> {
        let count = usize::from(data[0] >> 5);
        let starts = usize::from((data[0] >> 2) & 7);
        let dst = data[0] & 1 != 0;
        if data[0] & 2 != 0 || (count != 0 && dst != self.area.dst) {
            return Err(error("SACD sector compression/header mismatch"));
        }
        let width = if dst { 4 } else { 3 };
        let info_at = 1 + count * 2;
        let mut payload = info_at + starts * width;
        let mut frame_index = 0;
        for i in 0..count {
            let at = 1 + i * 2;
            let first = data[at];
            let size = (usize::from(first & 7) << 8) | usize::from(data[at + 1]);
            let end = payload
                .checked_add(size)
                .filter(|end| *end <= data.len())
                .ok_or_else(|| error("SACD packet exceeds sector"))?;
            let kind = (first >> 3) & 7;
            if first & 0x40 != 0 {
                return Err(error("reserved SACD packet flag"));
            }
            if kind == 2 {
                let start = if first & 0x80 != 0 {
                    if frame_index >= starts {
                        return Err(error("SACD audio start without timecode"));
                    }
                    let at = info_at + frame_index * width;
                    frame_index += 1;
                    if dst {
                        let flags = data[at + 3];
                        let channels = if flags & 2 != 0 {
                            6
                        } else if flags & 1 != 0 {
                            5
                        } else {
                            2
                        };
                        if channels != self.area.channels || flags & 0x80 != 0 {
                            return Err(error("SACD DST frame speaker mismatch"));
                        }
                    }
                    Some(time(&data[at..at + 3])?)
                } else {
                    None
                };
                self.packets.push_back(Packet {
                    start,
                    data: data[payload..end].to_vec(),
                });
            } else if kind != 3 && kind != 7 {
                return Err(error("unsupported SACD packet type"));
            }
            payload = end;
        }
        if frame_index != starts {
            return Err(error("SACD frame-info count mismatch"));
        }
        Ok(())
    }
}
