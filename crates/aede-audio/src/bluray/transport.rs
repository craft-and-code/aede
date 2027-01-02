//! Elementary packets of one stream in a 192-byte-packet transport file.
use super::{Format, invalid, lpcm, open_regular};
use std::{
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::Path,
};

const PACKET: u64 = 192;
const MAX_ELEMENTARY: usize = 256 * 1024;
/// How far to look for a stream before treating it as absent.
const MAX_GAP: u64 = 64 * 1024 * 1024 / PACKET;
/// Below this many packets, reading on is cheaper than another seek.
const NEAR: u64 = 1024 * 1024 / PACKET;

/// One timestamped elementary packet.
pub(super) struct Elementary {
    /// Presentation time at 90 kHz.
    pub time: u64,
    pub data: Vec<u8>,
}

pub(super) struct Packets {
    input: BufReader<File>,
    pid: u16,
    packets: u64,
    position: u64,
    counter: Option<u8>,
    pending: Option<(Elementary, usize)>,
}

impl Packets {
    pub(super) fn open(path: &Path, pid: u16) -> io::Result<Self> {
        let file = open_regular(path)?;
        let packets = file.metadata()?.len() / PACKET;
        Ok(Self {
            input: BufReader::with_capacity(1024 * PACKET as usize, file),
            pid,
            packets,
            position: 0,
            counter: None,
            pending: None,
        })
    }

    pub(super) fn format(&mut self) -> io::Result<Format> {
        let packet = self
            .next()?
            .ok_or_else(|| invalid("Blu-ray clip does not contain its audio stream"))?;
        lpcm::format(&packet.data)
    }

    fn restart(&mut self, position: u64) -> io::Result<()> {
        self.input.seek(SeekFrom::Start(position * PACKET))?;
        self.position = position;
        self.counter = None;
        self.pending = None;
        Ok(())
    }

    /// Move to a packet at or before `time`, bisecting on its own timestamps.
    pub(super) fn seek(&mut self, time: u64) -> io::Result<()> {
        let (mut low, mut high) = (0, self.packets);
        while high - low > NEAR {
            let middle = low + (high - low) / 2;
            self.restart(middle)?;
            match self.next()? {
                Some(packet) if packet.time <= time => low = middle,
                _ => high = middle,
            }
        }
        self.restart(low)
    }

    /// Next complete elementary packet, or `None` once the file ends.
    pub(super) fn next(&mut self) -> io::Result<Option<Elementary>> {
        let mut searched = 0;
        while self.position < self.packets {
            let mut packet = [0; PACKET as usize];
            self.input.read_exact(&mut packet)?;
            self.position += 1;
            // Four bytes of arrival time precede the ordinary packet.
            let packet = &packet[4..];
            if packet[0] != 0x47 {
                return Err(invalid("damaged or encrypted Blu-ray transport stream"));
            }
            if u16::from_be_bytes([packet[1] & 0x1f, packet[2]]) != self.pid {
                searched += 1;
                if searched > MAX_GAP {
                    return Err(invalid("Blu-ray audio stream stops inside the clip"));
                }
                continue;
            }
            searched = 0;
            if packet[1] & 0x80 != 0 || packet[3] & 0xc0 != 0 {
                return Err(invalid("damaged or encrypted Blu-ray audio packet"));
            }
            if packet[3] & 0x10 == 0 {
                continue;
            }
            let counter = packet[3] & 0xf;
            if self.counter == Some(counter) {
                continue; // A repeated packet is permitted once.
            }
            if self.counter.is_some_and(|last| (last + 1) & 0xf != counter) {
                return Err(invalid("missing Blu-ray audio packets"));
            }
            self.counter = Some(counter);
            let start = if packet[3] & 0x20 != 0 {
                5 + usize::from(packet[4])
            } else {
                4
            };
            let payload = packet
                .get(start..)
                .ok_or_else(|| invalid("invalid transport adaptation field"))?;
            if packet[1] & 0x40 != 0 {
                if self.pending.is_some() {
                    return Err(invalid("truncated Blu-ray audio packet"));
                }
                self.pending = Some(begin(payload)?);
            } else if let Some((elementary, _)) = &mut self.pending {
                elementary.data.extend_from_slice(payload);
            }
            if let Some((mut elementary, length)) = self
                .pending
                .take_if(|(elementary, length)| elementary.data.len() >= *length)
            {
                elementary.data.truncate(length);
                return Ok(Some(elementary));
            }
        }
        if self.pending.take().is_some() {
            return Err(invalid("truncated Blu-ray audio packet"));
        }
        Ok(None)
    }
}

/// Parse a packetized-elementary header; returns its payload and full length.
fn begin(payload: &[u8]) -> io::Result<(Elementary, usize)> {
    let malformed = || invalid("malformed Blu-ray audio packet header");
    let head = payload.get(..14).ok_or_else(malformed)?;
    let body = 9 + usize::from(head[8]);
    let length = (6 + usize::from(u16::from_be_bytes([head[4], head[5]])))
        .checked_sub(body)
        .filter(|length| (1..=MAX_ELEMENTARY).contains(length))
        .ok_or_else(malformed)?;
    if head[..3] != [0, 0, 1] || head[7] & 0x80 == 0 {
        return Err(malformed());
    }
    let time = u64::from(head[9] >> 1 & 7) << 30
        | u64::from(head[10]) << 22
        | u64::from(head[11] >> 1) << 15
        | u64::from(head[12]) << 7
        | u64::from(head[13] >> 1);
    let data = payload.get(body..).ok_or_else(malformed)?.to_vec();
    Ok((Elementary { time, data }, length))
}
